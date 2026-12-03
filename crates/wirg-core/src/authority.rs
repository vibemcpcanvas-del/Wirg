//! Fail-Closed Execution Authority State Machine (`STATE_TRANSITION_CONTRACT.md` Section 1).

use wirg_abi::{
    AbiError, AuditEvent, AuditGatePort, AuthorityState, GateVerdict, MonotonicMs, TargetKind,
};

/// Debounce duration (ms) after physical human input before returning to `Disarmed`.
pub const TAKEOVER_DEBOUNCE_MS: u64 = 4_000;

/// Pure Fail-Closed authority controller tracking FSM state, focus hold, and step generation.
#[derive(Debug, Clone)]
pub struct AuthorityFsm {
    state: AuthorityState,
    waiting_for_focus: bool,
    takeover_deadline: Option<MonotonicMs>,
    generation: u64,
}

impl Default for AuthorityFsm {
    fn default() -> Self {
        Self::new()
    }
}

impl AuthorityFsm {
    /// Creates a new FSM initialized in safe [`AuthorityState::Disarmed`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: AuthorityState::Disarmed,
            waiting_for_focus: false,
            takeover_deadline: None,
            generation: 0,
        }
    }

    /// Returns the current FSM state.
    #[must_use]
    pub const fn state(&self) -> AuthorityState {
        self.state
    }

    /// Returns `true` when `Armed` execution is paused because the native target lost focus.
    #[must_use]
    pub const fn is_waiting_for_focus(&self) -> bool {
        self.waiting_for_focus
    }

    /// Returns the monotonic generation counter incremented on each valid arming.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Returns `true` only when armed and not blocked by focus loss.
    #[must_use]
    pub const fn can_dispatch(&self) -> bool {
        matches!(self.state, AuthorityState::Armed) && !self.waiting_for_focus
    }

    /// Attempts to transition `Disarmed -> Armed` after checking confirmation and `AuditGatePort`.
    ///
    /// # Errors
    /// Returns [`AbiError::TargetUnconfirmed`] or [`AbiError::AdapterFailure`] if blocked.
    pub fn try_arm<A: AuditGatePort>(
        &mut self,
        target: &TargetKind,
        native_confirmed: bool,
        now: MonotonicMs,
        reason: &str,
        audit: &mut A,
    ) -> Result<(), AbiError> {
        if self.state != AuthorityState::Disarmed {
            return Err(AbiError::InvalidInput(
                "authority must be Disarmed before arming".to_string(),
            ));
        }

        if matches!(target, TargetKind::NativeWindow { .. }) && !native_confirmed {
            return Err(AbiError::TargetUnconfirmed);
        }

        let verdict = audit.record_and_evaluate(AuditEvent::AuthorityTransition {
            from: self.state,
            to: AuthorityState::Armed,
            reason: reason.to_string(),
            at: now,
        });

        match verdict {
            GateVerdict::Allow => {
                self.state = AuthorityState::Armed;
                self.waiting_for_focus = false;
                self.takeover_deadline = None;
                self.generation = self.generation.saturating_add(1);
                Ok(())
            }
            GateVerdict::Deny { reason } => {
                self.state = AuthorityState::Disarmed;
                self.waiting_for_focus = false;
                Err(AbiError::AdapterFailure(format!(
                    "audit gate denied arm: {reason}"
                )))
            }
        }
    }

    /// Transitions cleanly back to `Disarmed` (e.g., `Pause` button or `CAPS_LOCK` toggle off).
    pub fn disarm<A: AuditGatePort>(&mut self, now: MonotonicMs, reason: &str, audit: &mut A) {
        let prev = self.state;
        self.state = AuthorityState::Disarmed;
        self.waiting_for_focus = false;
        self.takeover_deadline = None;
        let _ = audit.record_and_evaluate(AuditEvent::AuthorityTransition {
            from: prev,
            to: AuthorityState::Disarmed,
            reason: reason.to_string(),
            at: now,
        });
    }

    /// Updates focus hold state when `Armed` on a `NativeWindow`.
    pub fn on_focus_changed(&mut self, target: &TargetKind, focused: bool) {
        if self.state != AuthorityState::Armed {
            self.waiting_for_focus = false;
            return;
        }
        match target {
            TargetKind::VirtualSandbox => {
                self.waiting_for_focus = false;
            }
            TargetKind::NativeWindow { .. } => {
                self.waiting_for_focus = !focused;
            }
        }
    }

    /// Yields control back to the user when physical input occurs while `Armed`.
    pub fn on_human_input<A: AuditGatePort>(
        &mut self,
        auto_pause_on_human: bool,
        now: MonotonicMs,
        audit: &mut A,
    ) -> bool {
        if self.state != AuthorityState::Armed || !auto_pause_on_human {
            return false;
        }
        let prev = self.state;
        self.state = AuthorityState::HumanTakeoverDebounce;
        self.waiting_for_focus = false;
        self.takeover_deadline = Some(now.saturating_add(TAKEOVER_DEBOUNCE_MS));
        let _ = audit.record_and_evaluate(AuditEvent::AuthorityTransition {
            from: prev,
            to: AuthorityState::HumanTakeoverDebounce,
            reason: "human physical input detected".to_string(),
            at: now,
        });
        true
    }

    /// Advances time-driven transitions (completing `HumanTakeoverDebounce -> Disarmed`).
    pub fn advance_clock<A: AuditGatePort>(&mut self, now: MonotonicMs, audit: &mut A) {
        if self.state == AuthorityState::HumanTakeoverDebounce {
            if let Some(deadline) = self.takeover_deadline {
                if now >= deadline {
                    self.disarm(now, "human takeover debounce elapsed", audit);
                }
            }
        }
    }

    /// Trips the Fail-Closed integrity circuit breaker, halting dispatch immediately.
    pub fn trip_circuit_breaker<A: AuditGatePort>(
        &mut self,
        now: MonotonicMs,
        reason: &str,
        audit: &mut A,
    ) {
        let prev = self.state;
        self.state = AuthorityState::CircuitBroken;
        self.waiting_for_focus = false;
        self.takeover_deadline = None;
        let _ = audit.record_and_evaluate(AuditEvent::AuthorityTransition {
            from: prev,
            to: AuthorityState::CircuitBroken,
            reason: reason.to_string(),
            at: now,
        });
    }

    /// Unconditional `PAUSE` kill-switch: forces `Disarmed` from any state.
    pub fn emergency_kill<A: AuditGatePort>(&mut self, now: MonotonicMs, audit: &mut A) {
        self.state = AuthorityState::Disarmed;
        self.waiting_for_focus = false;
        self.takeover_deadline = None;
        let _ = audit.record_and_evaluate(AuditEvent::EmergencyKillSwitch { at: now });
    }
}
