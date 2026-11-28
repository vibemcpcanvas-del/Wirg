//! Mockable OS sensor/controller traits, high-precision timing helper, and gated Win32 boundary.

use crate::authority::{ArmedStep, AuthorityError};
use crate::rules::{normalize_key_name, RuleError};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    Key,
    Pointer,
    Wait,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KinematicAction {
    pub action_id: String,
    pub kind: ActionKind,
    pub key: Option<String>,
    pub dwell_duration: f64,
    pub inter_action_delay: f64,
    pub pointer_delta: (i32, i32),
}

#[derive(Debug, Error)]
pub enum IoError {
    #[error("authorization failed: {0}")]
    Authority(#[from] AuthorityError),
    #[error("invalid key: {0}")]
    Rule(#[from] RuleError),
    #[error("dwell duration must be finite and between 0 and 5 seconds")]
    InvalidDwell,
    #[error("inter-action delay must be finite and between 0 and 30 seconds")]
    InvalidDelay,
    #[error("key action requires a concrete key name")]
    MissingKey,
    #[error("Windows target execution requires explicit confirmation and exact window title")]
    UnconfirmedTarget,
    #[error("foreground focus or screen bounds mismatch: expected {expected:?}, got {actual:?}")]
    FocusMismatch { expected: String, actual: String },
    #[error("live OS input injection is only supported on Windows")]
    UnsupportedPlatform,
}

impl KinematicAction {
    pub fn validate(&self) -> Result<(), IoError> {
        if !self.dwell_duration.is_finite() || !(0.0..=5.0).contains(&self.dwell_duration) {
            return Err(IoError::InvalidDwell);
        }
        if !self.inter_action_delay.is_finite() || !(0.0..=30.0).contains(&self.inter_action_delay)
        {
            return Err(IoError::InvalidDelay);
        }
        if self.kind == ActionKind::Key {
            let key = self.key.as_deref().ok_or(IoError::MissingKey)?;
            normalize_key_name(key)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FocusSnapshot {
    pub foreground_title: String,
    pub focus_valid: bool,
    pub screen_bounds_valid: bool,
}

pub trait SensorAdapter: Send + Sync {
    fn focus_snapshot(&self, authorized_title: &str) -> FocusSnapshot;
    fn enumerate_visible_windows(&self) -> Vec<String>;
}

pub trait ControllerAdapter: Send + Sync {
    fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError>;
}

/// Safe in-memory virtual adapter used by default consumer mode and automated tests.
#[derive(Clone, Default)]
pub struct VirtualSandboxAdapter {
    dispatched: Arc<Mutex<Vec<KinematicAction>>>,
}

impl VirtualSandboxAdapter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn dispatched_actions(&self) -> Vec<KinematicAction> {
        self.dispatched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl SensorAdapter for VirtualSandboxAdapter {
    fn focus_snapshot(&self, authorized_title: &str) -> FocusSnapshot {
        FocusSnapshot {
            foreground_title: authorized_title.to_string(),
            focus_valid: true,
            screen_bounds_valid: true,
        }
    }

    fn enumerate_visible_windows(&self) -> Vec<String> {
        vec![
            "Sandbox (Virtual)".to_string(),
            "I/O Verification Sandbox".to_string(),
        ]
    }
}

impl ControllerAdapter for VirtualSandboxAdapter {
    fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError> {
        action.validate()?;
        step.assert_current()?;
        self.dispatched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(action.clone());
        step.assert_current()?;
        Ok(())
    }
}

/// Explicit safety gate wrapping any Windows target controller.
pub struct AuthorizedWindowController<S: SensorAdapter, C: ControllerAdapter> {
    pub authorized_title: String,
    pub explicitly_confirmed: bool,
    pub sensor: S,
    pub inner: C,
}

impl<S: SensorAdapter, C: ControllerAdapter> ControllerAdapter for AuthorizedWindowController<S, C> {
    fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError> {
        if !self.explicitly_confirmed || self.authorized_title.trim().is_empty() {
            return Err(IoError::UnconfirmedTarget);
        }
        action.validate()?;
        step.assert_current()?;
        let focus = self.sensor.focus_snapshot(&self.authorized_title);
        if !focus.focus_valid
            || !focus.screen_bounds_valid
            || focus.foreground_title != self.authorized_title
        {
            return Err(IoError::FocusMismatch {
                expected: self.authorized_title.clone(),
                actual: focus.foreground_title,
            });
        }
        self.inner.dispatch(action, step)
    }
}

/// Hybrid sleep + short spin-wait tail for sub-millisecond dwell/interval fidelity.
pub fn precise_sleep(duration: Duration) {
    let deadline = Instant::now() + duration;
    let spin_guard = Duration::from_millis(2);
    if duration > spin_guard {
        thread::sleep(duration - spin_guard);
    }
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authority::ControlAuthority;

    struct MismatchedFocusSensor;
    impl SensorAdapter for MismatchedFocusSensor {
        fn focus_snapshot(&self, _authorized_title: &str) -> FocusSnapshot {
            FocusSnapshot {
                foreground_title: "Other Window".into(),
                focus_valid: false,
                screen_bounds_valid: true,
            }
        }
        fn enumerate_visible_windows(&self) -> Vec<String> {
            vec!["Other Window".into()]
        }
    }

    fn sample_action() -> KinematicAction {
        KinematicAction {
            action_id: "BATTERY".into(),
            kind: ActionKind::Key,
            key: Some("d".into()),
            dwell_duration: 0.058,
            inter_action_delay: 0.42,
            pointer_delta: (0, 0),
        }
    }

    #[test]
    fn unconfirmed_target_rejects_dispatch() {
        let auth = ControlAuthority::new();
        auth.arm().unwrap();
        let step = auth.begin_authorized_step().unwrap().unwrap();
        let controller = AuthorizedWindowController {
            authorized_title: "Target App".into(),
            explicitly_confirmed: false,
            sensor: VirtualSandboxAdapter::new(),
            inner: VirtualSandboxAdapter::new(),
        };
        assert!(matches!(
            controller.dispatch(&sample_action(), &step),
            Err(IoError::UnconfirmedTarget)
        ));
    }

    #[test]
    fn focus_mismatch_rejects_dispatch() {
        let auth = ControlAuthority::new();
        auth.arm().unwrap();
        let step = auth.begin_authorized_step().unwrap().unwrap();
        let controller = AuthorizedWindowController {
            authorized_title: "Target App".into(),
            explicitly_confirmed: true,
            sensor: MismatchedFocusSensor,
            inner: VirtualSandboxAdapter::new(),
        };
        assert!(matches!(
            controller.dispatch(&sample_action(), &step),
            Err(IoError::FocusMismatch { .. })
        ));
    }

    #[test]
    fn revoked_step_blocks_virtual_dispatch() {
        let auth = ControlAuthority::new();
        auth.arm().unwrap();
        let step = auth.begin_authorized_step().unwrap().unwrap();
        auth.human_input(1.0);
        let sandbox = VirtualSandboxAdapter::new();
        assert!(matches!(
            sandbox.dispatch(&sample_action(), &step),
            Err(IoError::Authority(AuthorityError::StepRevoked))
        ));
        assert!(sandbox.dispatched_actions().is_empty());
    }
}
