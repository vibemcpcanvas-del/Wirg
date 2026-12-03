//! Pure functional core for Wirg v4.0.
//!
//! All external side effects are isolated behind `wirg-abi` Syscall Ports.
//! Sprint 0 establishes the compile-time boundary; Sprint 1 populates
//! `authority`, `rules`, and `motor` inside this crate.

#![forbid(unsafe_code)]

use wirg_abi::{
    AbiError, AuditEvent, AuditGatePort, AuthorityState, ClockPort, GateVerdict, InputOutputPort,
    LlmMappingPort, SecureStoragePort, TargetKind,
};

/// Pure core engine parameterized strictly over the 5 POSIX-style Kernel ABI ports.
pub struct CoreEngine<C, IO, LLM, S, A> {
    clock: C,
    io: IO,
    llm: LLM,
    storage: S,
    audit: A,
    state: AuthorityState,
    target: TargetKind,
    native_confirmed: bool,
}

impl<C, IO, LLM, S, A> CoreEngine<C, IO, LLM, S, A>
where
    C: ClockPort,
    IO: InputOutputPort,
    LLM: LlmMappingPort,
    S: SecureStoragePort,
    A: AuditGatePort,
{
    /// Creates a new `CoreEngine` in safe `Disarmed` state targeting `VirtualSandbox`.
    #[must_use]
    pub const fn new(clock: C, io: IO, llm: LLM, storage: S, audit: A) -> Self {
        Self {
            clock,
            io,
            llm,
            storage,
            audit,
            state: AuthorityState::Disarmed,
            target: TargetKind::VirtualSandbox,
            native_confirmed: false,
        }
    }

    /// Returns the current authority FSM state.
    #[must_use]
    pub const fn state(&self) -> AuthorityState {
        self.state
    }

    /// Returns the currently selected execution target.
    #[must_use]
    pub const fn target(&self) -> &TargetKind {
        &self.target
    }

    /// Selects a new target while `Disarmed`, resetting `native_confirmed` to `false`.
    ///
    /// # Errors
    /// Returns [`AbiError::InvalidInput`] if called while not `Disarmed`.
    pub fn select_target(&mut self, target: TargetKind) -> Result<(), AbiError> {
        if self.state != AuthorityState::Disarmed {
            return Err(AbiError::InvalidInput(
                "cannot switch target while armed".to_string(),
            ));
        }
        self.target = target;
        self.native_confirmed = false;
        Ok(())
    }

    /// Sets explicit user confirmation for `NativeWindow` execution.
    pub fn set_native_confirmed(&mut self, confirmed: bool) {
        self.native_confirmed = confirmed;
    }

    /// Attempts to arm execution, enforcing both native confirmation and `AuditGatePort`.
    ///
    /// # Errors
    /// Returns [`AbiError::TargetUnconfirmed`] or [`AbiError::AdapterFailure`] if denied.
    pub fn request_arm(&mut self, reason: impl Into<String>) -> Result<(), AbiError> {
        if matches!(self.target, TargetKind::NativeWindow { .. }) && !self.native_confirmed {
            return Err(AbiError::TargetUnconfirmed);
        }

        let verdict = self
            .audit
            .record_and_evaluate(AuditEvent::AuthorityTransition {
                from: self.state,
                to: AuthorityState::Armed,
                reason: reason.into(),
                at: self.clock.now_ms(),
            });

        match verdict {
            GateVerdict::Allow => {
                self.state = AuthorityState::Armed;
                Ok(())
            }
            GateVerdict::Deny { reason } => {
                self.state = AuthorityState::Disarmed;
                Err(AbiError::AdapterFailure(format!(
                    "audit gate denied arm: {reason}"
                )))
            }
        }
    }

    /// Unconditional `PAUSE` kill-switch: releases all keys and returns to `Disarmed`.
    ///
    /// # Errors
    /// Propagates any underlying I/O release failure after forcing `Disarmed`.
    pub fn emergency_kill(&mut self) -> Result<(), AbiError> {
        self.state = AuthorityState::Disarmed;
        let _ = self
            .audit
            .record_and_evaluate(AuditEvent::EmergencyKillSwitch {
                at: self.clock.now_ms(),
            });
        self.io.emergency_release_all()
    }

    /// Read-only access to the injected LLM port (used by Sprint 1 rule workflows).
    #[must_use]
    pub const fn llm_port(&self) -> &LLM {
        &self.llm
    }

    /// Read-only access to the injected secure storage port.
    #[must_use]
    pub const fn storage_port(&self) -> &S {
        &self.storage
    }
}

#[cfg(test)]
mod tests {
    use wirg_abi::testing::{
        InMemorySecureStore, MockIoPort, RecordingAuditGate, StubLlmPort, VirtualClock,
    };
    use wirg_abi::{
        AbiError, AuthorityState, LlmMappingProposal, TargetKind, TargetWindowId,
    };

    use super::CoreEngine;

    fn build_engine(
        audit: RecordingAuditGate,
    ) -> CoreEngine<
        VirtualClock,
        MockIoPort,
        StubLlmPort,
        InMemorySecureStore,
        RecordingAuditGate,
    > {
        CoreEngine::new(
            VirtualClock::new(0),
            MockIoPort::default(),
            StubLlmPort::new(Ok(LlmMappingProposal {
                summary: String::new(),
                rules: Vec::new(),
            })),
            InMemorySecureStore::default(),
            audit,
        )
    }

    #[test]
    fn native_target_fails_closed_without_confirmation_and_arms_with_confirmation() {
        let mut engine = build_engine(RecordingAuditGate::allow_all());
        assert_eq!(engine.state(), AuthorityState::Disarmed);

        let id = TargetWindowId::new("hwnd-1").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            engine.select_target(TargetKind::NativeWindow {
                id,
                title: "Game".to_string(),
            }),
            Ok(())
        );
        assert_eq!(
            engine.request_arm("CAPS_LOCK"),
            Err(AbiError::TargetUnconfirmed)
        );
        assert_eq!(engine.state(), AuthorityState::Disarmed);

        engine.set_native_confirmed(true);
        assert_eq!(engine.request_arm("CAPS_LOCK"), Ok(()));
        assert_eq!(engine.state(), AuthorityState::Armed);

        assert_eq!(engine.emergency_kill(), Ok(()));
        assert_eq!(engine.state(), AuthorityState::Disarmed);
    }

    #[test]
    fn audit_gate_denial_forces_fail_closed_disarmed() {
        let mut engine = build_engine(RecordingAuditGate::deny_all("kernel freeze"));
        assert!(engine.request_arm("CAPS_LOCK").is_err());
        assert_eq!(engine.state(), AuthorityState::Disarmed);
    }
}
