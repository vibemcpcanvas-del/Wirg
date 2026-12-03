//! Pure functional core for Wirg v4.0.
//!
//! All external side effects are isolated behind `wirg-abi` Syscall Ports.
//! No OS, network, or filesystem calls exist inside this crate.

#![forbid(unsafe_code)]

pub mod authority;
pub mod motor;
pub mod rules;

use wirg_abi::{
    AbiError, AuditGatePort, AuthorityState, ClockPort, GlobalInputEvent, InputAction,
    InputOutputPort, LlmError,
    LlmMappingPort, LlmMappingProposal, LlmMappingRequest, MonotonicMs, SecureStoragePort,
    StorageError, StorageKey, TargetKind, MIN_LLM_MAX_TOKENS,
};

use crate::authority::AuthorityFsm;
use crate::motor::{HumanisticMotor, IntegrityVerdict, MonitorSample};
use crate::rules::{RuleValidationError, ValidatedRuleSet};

/// Pure core engine parameterized strictly over the 5 POSIX-style Kernel ABI ports.
pub struct CoreEngine<C, IO, LLM, S, A> {
    clock: C,
    io: IO,
    llm: LLM,
    storage: S,
    audit: A,
    fsm: AuthorityFsm,
    target: TargetKind,
    native_confirmed: bool,
    auto_pause_on_human: bool,
    rule_set: ValidatedRuleSet,
    motor: HumanisticMotor,
    next_dispatch_at: MonotonicMs,
    active_rule_cursor: usize,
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
            fsm: AuthorityFsm::new(),
            target: TargetKind::VirtualSandbox,
            native_confirmed: false,
            auto_pause_on_human: true,
            rule_set: ValidatedRuleSet::empty(),
            motor: HumanisticMotor::new(0x9E37_79B9_7F4A_7C15),
            next_dispatch_at: MonotonicMs(0),
            active_rule_cursor: 0,
        }
    }

    /// Returns the current authority FSM state.
    #[must_use]
    pub const fn state(&self) -> AuthorityState {
        self.fsm.state()
    }

    /// Returns `true` when execution is paused due to native target focus loss.
    #[must_use]
    pub const fn is_waiting_for_focus(&self) -> bool {
        self.fsm.is_waiting_for_focus()
    }

    /// Returns the currently selected execution target.
    #[must_use]
    pub const fn target(&self) -> &TargetKind {
        &self.target
    }

    /// Returns whether the user has explicitly confirmed `NativeWindow` execution.
    #[must_use]
    pub const fn is_native_confirmed(&self) -> bool {
        self.native_confirmed
    }

    /// Configures automatic pause on physical human input.
    pub fn set_auto_pause_on_human(&mut self, enabled: bool) {
        self.auto_pause_on_human = enabled;
    }

    /// Requests an AI rule mapping proposal (enforces `max_tokens >= 4096`).
    ///
    /// # Errors
    /// Propagates [`LlmError`] (including `TruncatedOutput`).
    pub fn request_ai_mapping(&self, prompt: &str) -> Result<LlmMappingProposal, LlmError> {
        let req = LlmMappingRequest::new(prompt, MIN_LLM_MAX_TOKENS)?;
        self.llm.propose_rules(&req)
    }

    /// Validates and applies an AI proposal (blocked unless `Disarmed`).
    ///
    /// # Errors
    /// Returns [`RuleValidationError`] if armed or if rules fail validation.
    pub fn apply_mapping_proposal(
        &mut self,
        proposal: &LlmMappingProposal,
    ) -> Result<(), RuleValidationError> {
        let validated = ValidatedRuleSet::from_proposal_guarded(self.fsm.state(), proposal)?;
        self.rule_set = validated;
        self.active_rule_cursor = 0;
        Ok(())
    }

    /// Returns the currently active validated rules.
    #[must_use]
    pub fn active_rules(&self) -> &[wirg_abi::RuleMapping] {
        self.rule_set.rules()
    }

    /// Selects a new target while `Disarmed`, resetting `native_confirmed` to `false`.
    ///
    /// # Errors
    /// Returns [`AbiError::InvalidInput`] if called while not `Disarmed`.
    pub fn select_target(&mut self, target: TargetKind) -> Result<(), AbiError> {
        if self.fsm.state() != AuthorityState::Disarmed {
            return Err(AbiError::InvalidInput("먼저 Pause해 주세요".to_string()));
        }
        self.target = target;
        self.native_confirmed = false;
        Ok(())
    }

    /// Sets explicit user confirmation for `NativeWindow` execution.
    pub fn set_native_confirmed(&mut self, confirmed: bool) {
        self.native_confirmed = confirmed;
    }

    /// Switches project payload atomically via `SecureStoragePort` (only while `Disarmed`),
    /// resetting `native_confirmed` to `false`.
    ///
    /// # Errors
    /// Returns [`StorageError::PermissionDenied`] if armed, or underlying [`StorageError`].
    pub fn switch_project(&mut self, project_key: &StorageKey) -> Result<Vec<u8>, StorageError> {
        if self.fsm.state() != AuthorityState::Disarmed {
            return Err(StorageError::PermissionDenied(
                "먼저 Pause해 주세요".to_string(),
            ));
        }
        self.native_confirmed = false;
        self.storage.read_bytes(project_key)
    }

    /// Saves opaque project bytes atomically via `SecureStoragePort` (only while `Disarmed`).
    ///
    /// # Errors
    /// Returns [`StorageError::PermissionDenied`] if armed, or underlying [`StorageError`].
    pub fn save_project(
        &mut self,
        project_key: &StorageKey,
        payload: &[u8],
    ) -> Result<(), StorageError> {
        if self.fsm.state() != AuthorityState::Disarmed {
            return Err(StorageError::PermissionDenied(
                "먼저 Pause해 주세요".to_string(),
            ));
        }
        self.storage.write_bytes_atomic(project_key, payload)
    }

    /// Attempts to arm execution, enforcing native confirmation and `AuditGatePort`.
    ///
    /// # Errors
    /// Returns [`AbiError::TargetUnconfirmed`] or [`AbiError::AdapterFailure`] if denied.
    pub fn request_arm(&mut self, reason: &str) -> Result<(), AbiError> {
        let now = self.clock.now_ms();
        self.fsm.try_arm(
            &self.target,
            self.native_confirmed,
            now,
            reason,
            &mut self.audit,
        )
    }

    /// Toggles execution via `CAPS_LOCK` (`Disarmed -> Armed`, `Armed -> Disarmed` + release).
    ///
    /// # Errors
    /// Returns [`AbiError`] if arming is blocked or key release fails.
    pub fn toggle_caps_lock(&mut self) -> Result<(), AbiError> {
        match self.fsm.state() {
            AuthorityState::Disarmed => self.request_arm("CAPS_LOCK"),
            AuthorityState::Armed => {
                let now = self.clock.now_ms();
                self.fsm
                    .disarm(now, "CAPS_LOCK toggle off", &mut self.audit);
                self.io.emergency_release_all()
            }
            AuthorityState::HumanTakeoverDebounce | AuthorityState::CircuitBroken => Err(
                AbiError::InvalidInput("cannot toggle CAPS_LOCK from non-ready state".to_string()),
            ),
        }
    }

    /// Handles physical human input detection while armed.
    pub fn on_human_input(&mut self) -> Result<(), AbiError> {
        let now = self.clock.now_ms();
        if self
            .fsm
            .on_human_input(self.auto_pause_on_human, now, &mut self.audit)
        {
            self.io.emergency_release_all()?;
        }
        Ok(())
    }

    /// Executes one scheduler tick: checks focus, advances debounce, and dispatches one step.
    ///
    /// # Errors
    /// Returns [`AbiError`] if OS focus/dispatch fails.
    pub fn tick(&mut self) -> Result<bool, AbiError> {
        let global_events = self.io.drain_global_events()?;
        for event in global_events {
            match event {
                GlobalInputEvent::PauseKillSwitchPressed => {
                    self.emergency_kill()?;
                    return Ok(false);
                }
                GlobalInputEvent::CapsLockPressed => {
                    let _ = self.toggle_caps_lock();
                }
                GlobalInputEvent::HumanPhysicalInput { .. } => {
                    self.on_human_input()?;
                }
            }
        }

        let now = self.clock.now_ms();
        self.fsm.advance_clock(now, &mut self.audit);

        if self.fsm.state() != AuthorityState::Armed {
            return Ok(false);
        }

        let focused = self.io.is_target_focused(&self.target)?;
        self.fsm.on_focus_changed(&self.target, focused);
        if !self.fsm.can_dispatch() || self.rule_set.rules().is_empty() {
            return Ok(false);
        }

        if now < self.next_dispatch_at {
            return Ok(false);
        }

        let rules = self.rule_set.rules();
        let idx = self.active_rule_cursor % rules.len();
        let rule = rules[idx].clone();
        self.active_rule_cursor = self.active_rule_cursor.wrapping_add(1);

        let (interval_ms, hold_ms, integrity) = self.motor.next_step(&rule, now);
        if integrity == IntegrityVerdict::Anomaly {
            self.fsm
                .trip_circuit_breaker(now, "integrity monitor anomaly", &mut self.audit);
            self.io.emergency_release_all()?;
            return Ok(false);
        }

        self.io
            .dispatch(&self.target, InputAction::KeyDown(rule.output.clone()))?;
        self.clock.sleep_ms(hold_ms);
        self.io
            .dispatch(&self.target, InputAction::KeyUp(rule.output))?;

        self.next_dispatch_at = self.clock.now_ms().saturating_add(interval_ms);
        Ok(true)
    }

    /// Unconditional `PAUSE` kill-switch: releases all keys, resets motor history, and disarms.
    ///
    /// # Errors
    /// Propagates any underlying I/O release failure after forcing `Disarmed`.
    pub fn emergency_kill(&mut self) -> Result<(), AbiError> {
        let now = self.clock.now_ms();
        self.fsm.emergency_kill(now, &mut self.audit);
        self.motor.reset_history();
        self.io.emergency_release_all()
    }

    /// Returns in-memory `Monitor Graph` samples (zero `.arlog` file writes).
    #[must_use]
    pub fn monitor_samples(&self) -> &std::collections::VecDeque<MonitorSample> {
        self.motor.monitor_samples()
    }

    /// Read-only access to the injected clock port.
    #[must_use]
    pub const fn clock(&self) -> &C {
        &self.clock
    }

    /// Mutable access to the injected clock port (for deterministic simulations/tests).
    pub fn clock_mut(&mut self) -> &mut C {
        &mut self.clock
    }

    /// Read-only access to the injected I/O port.
    #[must_use]
    pub const fn io(&self) -> &IO {
        &self.io
    }

    /// Mutable access to the injected I/O port (for test assertions/focus simulation).
    pub fn io_mut(&mut self) -> &mut IO {
        &mut self.io
    }
}
