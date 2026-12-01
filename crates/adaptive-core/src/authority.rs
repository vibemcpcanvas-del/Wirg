//! Synchronized 5-state control authority and scoped RAII authorization tokens.
//! Direct Rust port of `adaptive_runner/authority.py` with drop-guaranteed token invalidation.

use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use thiserror::Error;

pub const TAKEOVER_DEBOUNCE_SECONDS: f64 = 4.0;
pub const HANDOFF_COOLDOWN_SECONDS: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorityState {
    Disarmed,
    Armed,
    HumanTakeoverDebounce,
    HandoffCooldown,
    ShutdownCheckpoint,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AuthorityError {
    #[error("shutdown is terminal")]
    ShutdownTerminal,
    #[error("only Disarmed authority can be armed")]
    CannotArmFromState,
    #[error("only Armed authority can be manually disarmed")]
    CannotDisarmFromState,
    #[error("nested or concurrent authorized steps are not allowed")]
    ConcurrentStepNotAllowed,
    #[error("armed-step authorization is no longer current")]
    StepRevoked,
}

#[derive(Debug)]
struct Inner {
    state: AuthorityState,
    deadline: Option<f64>,
    step_owner: Option<ThreadId>,
    generation: u64,
}

/// Short-lived permission usable only by its creating thread and generation.
/// Automatically releases step ownership on drop.
pub struct ArmedStep {
    inner: Arc<Mutex<Inner>>,
    owner: ThreadId,
    generation: u64,
    active: bool,
}

impl ArmedStep {
    pub fn assert_current(&self) -> Result<(), AuthorityError> {
        if !self.active || self.owner != thread::current().id() {
            return Err(AuthorityError::StepRevoked);
        }
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.state == AuthorityState::Armed
            && guard.step_owner == Some(self.owner)
            && guard.generation == self.generation
        {
            Ok(())
        } else {
            Err(AuthorityError::StepRevoked)
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }
}

impl Drop for ArmedStep {
    fn drop(&mut self) {
        self.active = false;
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.step_owner == Some(self.owner) && guard.generation == self.generation {
            guard.step_owner = None;
        }
    }
}

#[derive(Clone, Debug)]
pub struct ControlAuthority {
    inner: Arc<Mutex<Inner>>,
}

impl Default for ControlAuthority {
    fn default() -> Self {
        Self::new()
    }
}

impl ControlAuthority {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                state: AuthorityState::Disarmed,
                deadline: None,
                step_owner: None,
                generation: 0,
            })),
        }
    }

    pub fn state(&self) -> AuthorityState {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).state
    }

    pub fn is_active(&self) -> bool {
        self.state() == AuthorityState::Armed
    }

    pub fn generation(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation
    }

    pub fn deadline(&self) -> Option<f64> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .deadline
    }

    pub fn arm(&self) -> Result<(), AuthorityError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.state == AuthorityState::ShutdownCheckpoint {
            return Err(AuthorityError::ShutdownTerminal);
        }
        if guard.state != AuthorityState::Disarmed {
            guard.state = AuthorityState::Disarmed;
            guard.deadline = None;
            guard.generation += 1;
            return Err(AuthorityError::CannotArmFromState);
        }
        guard.state = AuthorityState::Armed;
        guard.step_owner = None;
        guard.generation += 1;
        Ok(())
    }

    pub fn disarm(&self) -> Result<(), AuthorityError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.state == AuthorityState::ShutdownCheckpoint {
            return Err(AuthorityError::ShutdownTerminal);
        }
        if guard.state != AuthorityState::Armed {
            guard.state = AuthorityState::Disarmed;
            guard.deadline = None;
            guard.generation += 1;
            return Err(AuthorityError::CannotDisarmFromState);
        }
        guard.state = AuthorityState::Disarmed;
        guard.deadline = None;
        guard.generation += 1;
        Ok(())
    }

    pub fn toggle_arm(&self) -> AuthorityState {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match guard.state {
            AuthorityState::Disarmed => {
                guard.state = AuthorityState::Armed;
                guard.generation += 1;
            }
            AuthorityState::Armed => {
                guard.state = AuthorityState::Disarmed;
                guard.deadline = None;
                guard.generation += 1;
            }
            _ => {}
        }
        guard.state
    }

    /// Returns `true` when active `Armed` authority was immediately revoked.
    pub fn human_input(&self, now: f64) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match guard.state {
            AuthorityState::Armed => {
                guard.state = AuthorityState::HumanTakeoverDebounce;
                guard.deadline = Some(now + TAKEOVER_DEBOUNCE_SECONDS);
                guard.generation += 1;
                true
            }
            AuthorityState::HumanTakeoverDebounce => {
                guard.deadline = Some(now + TAKEOVER_DEBOUNCE_SECONDS);
                false
            }
            AuthorityState::HandoffCooldown => {
                guard.state = AuthorityState::HumanTakeoverDebounce;
                guard.deadline = Some(now + TAKEOVER_DEBOUNCE_SECONDS);
                guard.generation += 1;
                false
            }
            _ => false,
        }
    }

    pub fn advance(&self, now: f64) -> AuthorityState {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(deadline) = guard.deadline {
            if now >= deadline {
                match guard.state {
                    AuthorityState::HumanTakeoverDebounce => {
                        guard.state = AuthorityState::HandoffCooldown;
                        guard.deadline = Some(now + HANDOFF_COOLDOWN_SECONDS);
                        guard.generation += 1;
                    }
                    AuthorityState::HandoffCooldown => {
                        guard.state = AuthorityState::Armed;
                        guard.deadline = None;
                        guard.generation += 1;
                    }
                    _ => {
                        guard.deadline = None;
                    }
                }
            }
        }
        guard.state
    }

    pub fn fail_closed(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.state != AuthorityState::ShutdownCheckpoint {
            guard.state = AuthorityState::Disarmed;
            guard.deadline = None;
            guard.step_owner = None;
            guard.generation += 1;
        }
    }

    pub fn shutdown<F>(&self, save_checkpoint: F) -> bool
    where
        F: FnOnce(),
    {
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard.state == AuthorityState::ShutdownCheckpoint {
                return false;
            }
            guard.state = AuthorityState::ShutdownCheckpoint;
            guard.deadline = None;
            guard.generation += 1;
        }
        save_checkpoint();
        true
    }

    pub fn begin_authorized_step(&self) -> Result<Option<ArmedStep>, AuthorityError> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.state != AuthorityState::Armed {
            return Ok(None);
        }
        if guard.step_owner.is_some() {
            return Err(AuthorityError::ConcurrentStepNotAllowed);
        }
        let owner = thread::current().id();
        guard.step_owner = Some(owner);
        Ok(Some(ArmedStep {
            inner: Arc::clone(&self.inner),
            owner,
            generation: guard.generation,
            active: true,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_input_revokes_in_flight_step_immediately() {
        let auth = ControlAuthority::new();
        auth.arm().unwrap();
        let step = auth.begin_authorized_step().unwrap().unwrap();
        assert!(step.assert_current().is_ok());

        assert!(auth.human_input(10.0));
        assert_eq!(auth.state(), AuthorityState::HumanTakeoverDebounce);
        assert_eq!(step.assert_current(), Err(AuthorityError::StepRevoked));
    }

    #[test]
    fn debounce_and_cooldown_return_to_armed_only_after_deadlines() {
        let auth = ControlAuthority::new();
        auth.arm().unwrap();
        auth.human_input(10.0);

        assert_eq!(auth.advance(13.9), AuthorityState::HumanTakeoverDebounce);
        assert_eq!(auth.advance(14.0), AuthorityState::HandoffCooldown);
        assert!(auth.begin_authorized_step().unwrap().is_none());

        assert_eq!(auth.advance(14.4), AuthorityState::HandoffCooldown);
        assert_eq!(auth.advance(14.5), AuthorityState::Armed);
        assert!(auth.begin_authorized_step().unwrap().is_some());
    }

    #[test]
    fn shutdown_is_terminal_and_saves_once() {
        let auth = ControlAuthority::new();
        auth.arm().unwrap();
        let mut saves = 0;
        assert!(auth.shutdown(|| saves += 1));
        assert!(!auth.shutdown(|| saves += 1));
        assert_eq!(saves, 1);
        assert_eq!(auth.arm(), Err(AuthorityError::ShutdownTerminal));
    }

    #[test]
    fn stale_armed_step_drop_does_not_clear_new_generation_owner() {
        let auth = ControlAuthority::new();
        auth.arm().unwrap();
        let stale_step = auth.begin_authorized_step().unwrap().unwrap();
        auth.fail_closed();
        auth.arm().unwrap();
        let active_step = auth.begin_authorized_step().unwrap().unwrap();
        drop(stale_step);
        assert!(active_step.assert_current().is_ok());
        assert!(matches!(auth.begin_authorized_step(), Err(AuthorityError::ConcurrentStepNotAllowed)));
        drop(active_step);
        assert!(auth.begin_authorized_step().unwrap().is_some());
    }
}
