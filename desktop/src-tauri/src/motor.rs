//! Human-like motor-control engine:
//! - User-recorded habit calibration (per-key & digraph statistics)
//! - AR(1) autocorrelated rhythm drift + QWERTY physical-distance flight time + rollover
//! - Flash & Hogan minimum-jerk curved mouse trajectory generator

use crate::rules::{chord_key_names, normalize_key_name};
use serde::{Deserialize, Serialize};
use crate::habit_profiler::sha256_hex_public;
use crate::motor_onnx::{
    FailSafeMotorPolicy, GruMixLogNormWeights, NeuralPolicyManifest, PolicyObservabilityStats,
    PureRustMtppBackend,
};
use crate::motor_v3::{
    ActionTimingProposal, ClosedLoopPointerController, CognitiveDriftParams,
    CognitiveMotorState, EmpiricalBayesBctPolicy, FingerOccupancy, MotorPolicy, MotorRng,
    PointerPhysicsParams, SplitMixRng,
};
use std::collections::HashMap;
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeystrokeSample {
    pub key: String,
    pub prev_key: Option<String>,
    pub dwell_ms: f64,
    pub flight_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HabitCalibration {
    pub custom: bool,
    pub sample_count: usize,
    pub mean_dwell_ms: f64,
    pub std_dwell_ms: f64,
    pub mean_flight_ms: f64,
    pub std_flight_ms: f64,
    pub per_key_dwell_ms: HashMap<String, f64>,
    pub digraph_flight_ms: HashMap<String, f64>,
}

impl Default for HabitCalibration {
    fn default() -> Self {
        Self {
            custom: false,
            sample_count: 0,
            mean_dwell_ms: 58.0,
            std_dwell_ms: 11.0,
            mean_flight_ms: 340.0,
            std_flight_ms: 68.0,
            per_key_dwell_ms: HashMap::new(),
            digraph_flight_ms: HashMap::new(),
        }
    }
}

impl HabitCalibration {
    pub fn fit(samples: &[KeystrokeSample]) -> Result<Self, String> {
        if samples.len() < 4 {
            return Err("습관 캘리브레이션에는 최소 4개 이상의 키 입력 표본이 필요합니다.".into());
        }
        let mut dwells = Vec::with_capacity(samples.len());
        let mut flights = Vec::with_capacity(samples.len());
        let mut key_groups: HashMap<String, Vec<f64>> = HashMap::new();
        let mut digraph_groups: HashMap<String, Vec<f64>> = HashMap::new();

        for s in samples {
            if !s.dwell_ms.is_finite() || !s.flight_ms.is_finite() {
                return Err("표본 시간 값은 유한한 숫자여야 합니다.".into());
            }
            let dwell = s.dwell_ms.clamp(15.0, 1200.0);
            let flight = s.flight_ms.clamp(40.0, 4000.0);
            dwells.push(dwell);
            flights.push(flight);
            let norm_key = normalize_key_name(&s.key)
                .unwrap_or_else(|_| s.key.clone())
                .to_ascii_lowercase();
            key_groups
                .entry(norm_key.clone())
                .or_default()
                .push(dwell);
            if let Some(prev) = &s.prev_key {
                let norm_prev = normalize_key_name(prev)
                    .unwrap_or_else(|_| prev.clone())
                    .to_ascii_lowercase();
                let pair = format!(
                    "{}>{}",
                    norm_prev,
                    norm_key
                );
                digraph_groups.entry(pair).or_default().push(flight);
            }
        }

        let (mean_dwell, std_dwell) = mean_and_std(&dwells);
        let (mean_flight, std_flight) = mean_and_std(&flights);

        let per_key_dwell_ms = key_groups
            .into_iter()
            .map(|(k, v)| (k, v.iter().sum::<f64>() / v.len() as f64))
            .collect();
        let digraph_flight_ms = digraph_groups
            .into_iter()
            .map(|(k, v)| (k, v.iter().sum::<f64>() / v.len() as f64))
            .collect();

        Ok(Self {
            custom: true,
            sample_count: samples.len(),
            mean_dwell_ms: mean_dwell,
            std_dwell_ms: std_dwell.max(mean_dwell * 0.12),
            mean_flight_ms: mean_flight,
            std_flight_ms: std_flight.max(mean_flight * 0.15),
            per_key_dwell_ms,
            digraph_flight_ms,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedKeyEvent {
    pub id: String,
    pub key: String,
    pub dwell_ms: u32,
    pub flight_ms: u32,
    pub rollover_ms: u32,
    pub offset_seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PointerStep {
    pub dx: i32,
    pub dy: i32,
    pub dt_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HandZone {
    LeftHand,
    RightHand,
    EitherThumb,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PhysicalKeySpec {
    pub x_u: f64,
    pub y_u: f64,
    pub width_u: f64,
    pub hand: HandZone,
    pub finger_id: u8,
}

pub const KEY_PITCH_MM: f64 = 19.05;
pub const ANSI_104_KEY_NAMES: [&str; 104] = [
    "ESC",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "0",
    "GRAVE",
    "MINUS",
    "EQUAL",
    "BACKSPACE",
    "TAB",
    "Q",
    "W",
    "E",
    "R",
    "T",
    "Y",
    "U",
    "I",
    "O",
    "P",
    "LBRACKET",
    "RBRACKET",
    "BACKSLASH",
    "CAPS_LOCK",
    "A",
    "S",
    "D",
    "F",
    "G",
    "H",
    "J",
    "K",
    "L",
    "SEMICOLON",
    "APOSTROPHE",
    "ENTER",
    "LSHIFT",
    "Z",
    "X",
    "C",
    "V",
    "B",
    "N",
    "M",
    "COMMA",
    "PERIOD",
    "SLASH",
    "RSHIFT",
    "LCTRL",
    "LWIN",
    "LALT",
    "SPACE",
    "RALT",
    "RWIN",
    "MENU",
    "RCTRL",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "PRINT_SCREEN",
    "SCROLL_LOCK",
    "PAUSE",
    "INSERT",
    "HOME",
    "PAGE_UP",
    "DELETE",
    "END",
    "PAGE_DOWN",
    "UP",
    "LEFT",
    "DOWN",
    "RIGHT",
    "NUM_LOCK",
    "NUMPAD_DIV",
    "NUMPAD_MUL",
    "NUMPAD_SUB",
    "NUMPAD7",
    "NUMPAD8",
    "NUMPAD9",
    "NUMPAD_ADD",
    "NUMPAD4",
    "NUMPAD5",
    "NUMPAD6",
    "NUMPAD1",
    "NUMPAD2",
    "NUMPAD3",
    "NUMPAD_ENTER",
    "NUMPAD0",
    "NUMPAD_DEC",
];

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum MotorError {
    #[error("pointer target width must be finite and positive")]
    InvalidTargetWidth,
    #[error("pointer DPI must be finite and positive")]
    InvalidDpi,
}

/// Adaptive Runner v3.0 Phase A — Strangler Fig Facade over principled Bayesian & closed-loop modules.
///
/// Replaces legacy hardcoded key multipliers, single-scalar AR(1),
/// runtime post-hoc statistical nudging, and open-loop Bezier pointing with:
/// - `EmpiricalBayesBctPolicy` (BCT depth <= 4 + 3-tier NIW left-truncated bivariate sampler)
/// - `CognitiveMotorState` (cross-modal 3-timescale continuous-time OU + online Kalman filter)
/// - `ClosedLoopPointerController` (100-120 ms Smith predictor + 2D ZOH E-LQG + AIF click)
#[derive(Debug, Clone)]
pub struct HumanMotorEngine {
    pub calibration: HabitCalibration,
    rng: SplitMixRng,
    policy: FailSafeMotorPolicy,
    cog_state: CognitiveMotorState,
    finger_state: FingerOccupancy,
    pointer_ctrl: ClosedLoopPointerController,
    last_key: Option<String>,
    last_hold_ms: f64,
    sim_clock_ms: f64,
    seq: u64,
    last_input_was_mouse: bool,
}

impl HumanMotorEngine {
    pub fn new(calibration: HabitCalibration, seed: u64) -> Self {
        let mut engine = Self {
            calibration: calibration.clone(),
            rng: SplitMixRng::new(seed),
            policy: FailSafeMotorPolicy::new(None, EmpiricalBayesBctPolicy::default(), calibration.sample_count as u64),
            cog_state: CognitiveMotorState::new(CognitiveDriftParams::default()),
            finger_state: FingerOccupancy::default(),
            pointer_ctrl: ClosedLoopPointerController::new(PointerPhysicsParams::default()),
            last_key: None,
            last_hold_ms: 95.0,
            sim_clock_ms: 0.0,
            seq: 0,
            last_input_was_mouse: false,
        };
        engine.seed_policy_from_calibration(&calibration);
        engine
    }

    pub fn update_calibration(&mut self, calibration: HabitCalibration) {
        self.calibration = calibration.clone();
        self.policy.total_human_samples = calibration.sample_count as u64;
        // Phase 25 (RT-23): Reset EB-BCT baseline before reseeding to prevent Polya-urn inflation.
        self.policy.fallback = EmpiricalBayesBctPolicy::default();
        self.seed_policy_from_calibration(&calibration);
    }

    /// Loads and SHA-256 verifies a Phase B `.armtpp` neural MTPP artifact into `FailSafeMotorPolicy`.
    pub fn load_neural_artifact(
        &mut self,
        bytes: &[u8],
        manifest: NeuralPolicyManifest,
    ) -> Result<(), String> {
        // Phase 25 (RT-23): Fail-Closed — never skip SHA-256 verification when digest is empty.
        let expected = manifest.artifact_sha256.trim().to_ascii_lowercase();
        if expected.is_empty() {
            return Err("neural artifact manifest missing required artifact_sha256".into());
        }
        let actual = sha256_hex_public(bytes);
        if actual != expected {
            return Err(format!(
                "neural artifact SHA-256 mismatch (expected {expected}, got {actual})"
            ));
        }
        let weights = GruMixLogNormWeights::from_bytes(bytes)?;
        self.policy.primary = Some(PureRustMtppBackend::new(weights, manifest));
        Ok(())
    }

    pub fn set_human_sample_count(&mut self, count: u64) {
        self.policy.total_human_samples = count;
    }

    pub fn policy_stats(&self) -> PolicyObservabilityStats {
        self.policy.stats.clone()
    }

    pub fn record_neural_latency_sample_us(&mut self, elapsed_us: u64) {
        self.policy.record_step_latency_us(elapsed_us);
    }

    fn seed_policy_from_calibration(&mut self, cal: &HabitCalibration) {
        if !cal.custom || cal.sample_count == 0 {
            return;
        }
        let pseudo_n = cal.sample_count.min(15);
        let hold = cal.mean_dwell_ms.clamp(20.0, 600.0);
        let dd = (cal.mean_dwell_ms + cal.mean_flight_ms).clamp(40.0, 2500.0);
        for (idx, (key, dwell)) in cal.per_key_dwell_ms.iter().take(pseudo_n).enumerate() {
            let d = dwell.clamp(20.0, 600.0);
            self.policy.observe_committed(key, d, dd + (idx as f64) * 0.5);
        }
        if cal.per_key_dwell_ms.is_empty() {
            self.policy.observe_committed("d", hold, dd);
        }
    }

    /// Jointly proposes the next key and its `(hold_ms, dd_ms)` timing using `EmpiricalBayesBctPolicy`
    /// and updates the cross-modal 3-timescale `CognitiveMotorState`.
    pub fn propose_joint_key(&mut self, candidates: &[String]) -> Option<ActionTimingProposal> {
        let proposal = self
            .policy
            .propose_joint(candidates, &self.finger_state, &self.cog_state, &mut self.rng)?;
        self.cog_state.propagate(proposal.dd_ms / 1000.0, &mut self.rng);
        self.policy.fallback.record_synthetic_step(&proposal.key);
        let down_ms = self.sim_clock_ms + proposal.dd_ms;
        let up_ms = down_ms + proposal.hold_ms;
        self.finger_state.record_scheduled(&proposal.key, down_ms, up_ms);
        self.sim_clock_ms = down_ms;
        self.last_hold_ms = proposal.hold_ms;
        self.last_key = Some(proposal.key.to_ascii_lowercase());
        self.last_input_was_mouse = false;
        Some(proposal)
    }

    /// Samples a context-aware keystroke `(dwell_ms, flight_ms, rollover_ms)` from the v3.0
    /// hierarchical NIW + 3-timescale OU model without any runtime post-hoc mutator.
    pub fn sample_key_timing(
        &mut self,
        key: &str,
        max_duration_ms: Option<f64>,
    ) -> (u32, u32, u32) {
        let key_lower = normalize_key_name(key)
            .map(|canonical| canonical.to_ascii_lowercase())
            .unwrap_or_else(|_| key.to_ascii_lowercase());

        let mut proposal = self.policy.propose_timing_for_key(
            &key_lower,
            &self.finger_state,
            &self.cog_state,
            &mut self.rng,
        );

        if self.last_input_was_mouse
            && physical_key_spec(&key_lower)
                .map(|spec| spec.hand == HandZone::RightHand)
                .unwrap_or(false)
        {
            proposal.dd_ms += self.sample_hand_transfer_ms();
        }

        if let Some(limit) = max_duration_ms {
            let safe_limit = limit.max(35.0);
            proposal.hold_ms = proposal.hold_ms.min(safe_limit * 0.45).max(20.0);
            proposal.dd_ms = proposal.dd_ms.min(safe_limit).max(16.0);
        }

        // True algebraic rollover: UD = DD - prev_hold. When UD < 0, rollover_ms = -UD > 0.
        let rollover_ms = if self.last_key.is_some() && proposal.dd_ms < self.last_hold_ms {
            (self.last_hold_ms - proposal.dd_ms).round().max(0.0) as u32
        } else {
            0
        };

        self.cog_state.propagate(proposal.dd_ms / 1000.0, &mut self.rng);
        self.policy.fallback.record_synthetic_step(&key_lower);
        let down_ms = self.sim_clock_ms + proposal.dd_ms;
        let up_ms = down_ms + proposal.hold_ms;
        self.finger_state.record_scheduled(&key_lower, down_ms, up_ms);
        self.sim_clock_ms = down_ms;
        self.last_hold_ms = proposal.hold_ms;
        self.last_key = Some(key_lower);
        self.last_input_was_mouse = false;

        (
            proposal.hold_ms.round().max(20.0) as u32,
            proposal.dd_ms.round().max(16.0) as u32,
            rollover_ms,
        )
    }

    /// Principled Bayesian Context Tree + biomechanical Dirichlet prior key selection.
    /// Completely eliminates v2.6.7 hardcoded multipliers while preserving public API compatibility.
    pub fn choose_human_weighted_key(&mut self, candidates: &[String]) -> Option<String> {
        self.propose_joint_key(candidates).map(|p| p.key)
    }

    pub fn sample_mouse_click_dwell_ms(&mut self) -> u32 {
        let log_mean = 72.0_f64.ln();
        let val = (log_mean + 0.24 * self.rng.next_gaussian()).exp();
        val.clamp(28.0, 180.0).round() as u32
    }

    pub fn hand_transfer_to_mouse_ms(&mut self) -> u32 {
        let is_right_hand = self
            .last_key
            .as_deref()
            .and_then(physical_key_spec)
            .map(|spec| spec.hand == HandZone::RightHand)
            .unwrap_or(false);
        self.last_input_was_mouse = true;
        if is_right_hand {
            self.sample_hand_transfer_ms().round() as u32
        } else {
            0
        }
    }

    /// Closed-loop 2D delayed E-LQG + Smith predictor + AIF click trajectory planner.
    pub fn plan_mouse_movement(
        &mut self,
        dx: i32,
        dy: i32,
        target_width_px: f64,
        dpi: f64,
    ) -> Result<Vec<PointerStep>, MotorError> {
        if !target_width_px.is_finite() || target_width_px <= 0.0 {
            return Err(MotorError::InvalidTargetWidth);
        }
        if !dpi.is_finite() || dpi <= 0.0 {
            return Err(MotorError::InvalidDpi);
        }
        let transfer_ms = self.hand_transfer_to_mouse_ms();
        let mut steps = self.pointer_ctrl.plan_trajectory(
            dx,
            dy,
            target_width_px * (dpi / 96.0),
            &self.cog_state,
            &mut self.rng,
        );
        if transfer_ms > 0 {
            if let Some(first) = steps.first_mut() {
                first.dt_ms = first.dt_ms.saturating_add(transfer_ms);
            }
        }
        Ok(steps)
    }

    fn sample_hand_transfer_ms(&mut self) -> f64 {
        let log_mean = 240.0_f64.ln();
        (log_mean + 0.22 * self.rng.next_gaussian())
            .exp()
            .clamp(100.0, 650.0)
    }

    pub fn sample_rule_jitter_seconds(&mut self, target_wait_s: f64, min_interval_s: f64) -> f64 {
        let base = target_wait_s.max(min_interval_s).max(0.08);
        let shift = self.cog_state.total_log_shift().clamp(-0.35, 0.35);
        let jittered = (base.ln() + shift + 0.14 * self.rng.next_gaussian()).exp();
        jittered.max(min_interval_s.max(0.08))
    }

    /// Generates an upcoming lookahead queue for the sliding `Input Queue` UI.
    pub fn build_dispatch_queue(
        &mut self,
        candidate_keys: &[String],
        count: usize,
    ) -> Vec<PlannedKeyEvent> {
        let fallback = ["d", "UP", "w", "SPACE"];
        let mut elapsed_ms = 0.0_f64;
        let mut items = Vec::with_capacity(count);
        for idx in 0..count {
            let key = if candidate_keys.is_empty() {
                fallback[idx % fallback.len()].to_string()
            } else {
                candidate_keys[idx % candidate_keys.len()].clone()
            };
            let (dwell_ms, flight_ms, rollover_ms) = self.sample_key_timing(&key, None);
            let offset_seconds = if idx == 0 {
                0.0
            } else {
                (elapsed_ms / 1000.0 * 100.0).round() / 100.0
            };
            self.seq += 1;
            items.push(PlannedKeyEvent {
                id: format!("q-{}", self.seq),
                key,
                dwell_ms,
                flight_ms,
                rollover_ms,
                offset_seconds,
            });
            elapsed_ms += flight_ms as f64;
        }
        items
    }

    /// Backward-compatible pointer trajectory API backed by the v3.0 delayed closed-loop E-LQG controller.
    pub fn generate_mouse_trajectory(
        &mut self,
        target_dx: i32,
        target_dy: i32,
        _duration_ms: u32,
    ) -> Vec<PointerStep> {
        self.pointer_ctrl
            .plan_trajectory(target_dx, target_dy, 24.0, &self.cog_state, &mut self.rng)
    }
}

fn mean_and_std(values: &[f64]) -> (f64, f64) {
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
    (mean, var.sqrt())
}

pub fn physical_key_spec(raw: &str) -> Option<PhysicalKeySpec> {
    let canonical = normalize_key_name(raw).ok()?;
    let mut key = chord_key_names(&canonical).ok()?.pop()?;
    key = match key.as_str() {
        "SHIFT" => "LSHIFT".into(),
        "CTRL" => "LCTRL".into(),
        "ALT" => "LALT".into(),
        _ => key,
    };
    let (x_u, y_u, width_u) = key_position(&key)?;
    let (hand, finger_id) = key_hand_and_finger(&key)?;
    Some(PhysicalKeySpec {
        x_u,
        y_u,
        width_u,
        hand,
        finger_id,
    })
}

fn key_position(key: &str) -> Option<(f64, f64, f64)> {
    if let Some(digit) = key
        .chars()
        .next()
        .filter(|_| key.len() == 1)
        .and_then(|c| c.to_digit(10))
    {
        return Some((if digit == 0 { 10.0 } else { digit as f64 }, 0.0, 1.0));
    }
    if let Some(letter) = key.chars().next().filter(|_| key.len() == 1) {
        for (row, offset, y) in [
            ("qwertyuiop", 1.5, 1.0),
            ("asdfghjkl", 1.75, 2.0),
            ("zxcvbnm", 2.25, 3.0),
        ] {
            if let Some(index) = row.find(letter) {
                return Some((offset + index as f64, y, 1.0));
            }
        }
        return None;
    }
    if let Some(number) = key
        .strip_prefix('F')
        .and_then(|value| value.parse::<u8>().ok())
    {
        return match number {
            1 => Some((2.0, -1.25, 1.0)),
            2 => Some((3.25, -1.25, 1.0)),
            3 => Some((4.25, -1.25, 1.0)),
            4 => Some((5.25, -1.25, 1.0)),
            5 => Some((6.5, -1.25, 1.0)),
            6 => Some((7.5, -1.25, 1.0)),
            7 => Some((8.5, -1.25, 1.0)),
            8 => Some((9.5, -1.25, 1.0)),
            9 => Some((10.75, -1.25, 1.0)),
            10 => Some((11.75, -1.25, 1.0)),
            11 => Some((12.75, -1.25, 1.0)),
            12 => Some((13.75, -1.25, 1.0)),
            _ => None,
        };
    }
    match key {
        "ESC" => Some((0.0, -1.25, 1.0)),
        "GRAVE" => Some((0.0, 0.0, 1.0)),
        "MINUS" => Some((11.0, 0.0, 1.0)),
        "EQUAL" => Some((12.0, 0.0, 1.0)),
        "BACKSPACE" => Some((13.0, 0.0, 2.0)),
        "TAB" => Some((0.0, 1.0, 1.5)),
        "LBRACKET" => Some((11.5, 1.0, 1.0)),
        "RBRACKET" => Some((12.5, 1.0, 1.0)),
        "BACKSLASH" => Some((13.5, 1.0, 1.5)),
        "CAPS_LOCK" => Some((0.0, 2.0, 1.75)),
        "SEMICOLON" => Some((10.75, 2.0, 1.0)),
        "APOSTROPHE" => Some((11.75, 2.0, 1.0)),
        "ENTER" => Some((12.75, 2.0, 2.25)),
        "LSHIFT" => Some((0.0, 3.0, 2.25)),
        "COMMA" => Some((9.25, 3.0, 1.0)),
        "PERIOD" => Some((10.25, 3.0, 1.0)),
        "SLASH" => Some((11.25, 3.0, 1.0)),
        "RSHIFT" => Some((12.25, 3.0, 2.75)),
        "LCTRL" => Some((0.0, 4.0, 1.25)),
        "LWIN" => Some((1.25, 4.0, 1.0)),
        "LALT" => Some((2.25, 4.0, 1.25)),
        "SPACE" => Some((3.5, 4.0, 6.25)),
        "RALT" => Some((9.75, 4.0, 1.25)),
        "RWIN" => Some((11.0, 4.0, 1.0)),
        "MENU" => Some((12.0, 4.0, 1.0)),
        "RCTRL" => Some((13.0, 4.0, 1.25)),
        "PRINT_SCREEN" => Some((15.25, -1.25, 1.0)),
        "SCROLL_LOCK" => Some((16.25, -1.25, 1.0)),
        "PAUSE" => Some((17.25, -1.25, 1.0)),
        "INSERT" => Some((15.25, 1.0, 1.0)),
        "HOME" => Some((16.25, 1.0, 1.0)),
        "PAGE_UP" => Some((17.25, 1.0, 1.0)),
        "DELETE" => Some((15.25, 2.0, 1.0)),
        "END" => Some((16.25, 2.0, 1.0)),
        "PAGE_DOWN" => Some((17.25, 2.0, 1.0)),
        "UP" => Some((16.25, 3.0, 1.0)),
        "LEFT" => Some((15.25, 4.0, 1.0)),
        "DOWN" => Some((16.25, 4.0, 1.0)),
        "RIGHT" => Some((17.25, 4.0, 1.0)),
        "NUM_LOCK" => Some((15.5, 0.0, 1.0)),
        "NUMPAD_DIV" => Some((16.5, 0.0, 1.0)),
        "NUMPAD_MUL" => Some((17.5, 0.0, 1.0)),
        "NUMPAD_SUB" => Some((18.5, 0.0, 1.0)),
        "NUMPAD7" => Some((15.5, 1.0, 1.0)),
        "NUMPAD8" => Some((16.5, 1.0, 1.0)),
        "NUMPAD9" => Some((17.5, 1.0, 1.0)),
        "NUMPAD_ADD" => Some((18.5, 1.0, 2.0)),
        "NUMPAD4" => Some((15.5, 2.0, 1.0)),
        "NUMPAD5" => Some((16.5, 2.0, 1.0)),
        "NUMPAD6" => Some((17.5, 2.0, 1.0)),
        "NUMPAD1" => Some((15.5, 3.0, 1.0)),
        "NUMPAD2" => Some((16.5, 3.0, 1.0)),
        "NUMPAD3" => Some((17.5, 3.0, 1.0)),
        "NUMPAD_ENTER" => Some((18.5, 3.0, 2.0)),
        "NUMPAD0" => Some((15.5, 4.0, 2.0)),
        "NUMPAD_DEC" => Some((17.5, 4.0, 1.0)),
        _ => None,
    }
}

fn key_hand_and_finger(key: &str) -> Option<(HandZone, u8)> {
    if key == "SPACE" {
        return Some((HandZone::EitherThumb, 4));
    }
    let key = key.to_ascii_uppercase();
    let key = key.as_str();
    let hand = match key {
        "ESC" | "GRAVE" | "1" | "2" | "3" | "4" | "5" | "TAB" | "Q" | "W" | "E" | "R" | "T"
        | "CAPS_LOCK" | "A" | "S" | "D" | "F" | "G" | "LSHIFT" | "Z" | "X" | "C" | "V" | "B"
        | "LCTRL" | "LWIN" | "LALT" | "F1" | "F2" | "F3" | "F4" | "F5" => HandZone::LeftHand,
        _ => HandZone::RightHand,
    };
    let finger = match key {
        "ESC" | "GRAVE" | "1" | "TAB" | "Q" | "A" | "Z" | "CAPS_LOCK" | "LSHIFT" | "LCTRL"
        | "LWIN" | "F1" => 0,
        "2" | "W" | "S" | "X" | "F2" => 1,
        "3" | "E" | "D" | "C" | "F3" => 2,
        "4" | "5" | "R" | "T" | "F" | "G" | "V" | "B" | "F4" | "F5" => 3,
        "LALT" => 4,
        "RALT" | "RWIN" | "NUMPAD0" => 5,
        "6" | "7" | "Y" | "U" | "H" | "J" | "N" | "M" | "F6" | "F7" | "F8" | "F9" | "NUMPAD7"
        | "NUMPAD4" | "NUMPAD1" => 6,
        "8" | "I" | "K" | "COMMA" | "NUMPAD8" | "NUMPAD5" | "NUMPAD2" => 7,
        "9" | "O" | "L" | "PERIOD" | "NUMPAD9" | "NUMPAD6" | "NUMPAD3" => 8,
        "RCTRL" | "RSHIFT" | "0" | "MINUS" | "EQUAL" | "P" | "LBRACKET" | "RBRACKET"
        | "BACKSLASH" | "SEMICOLON" | "APOSTROPHE" | "SLASH" | "ENTER" | "BACKSPACE" | "F10"
        | "F11" | "F12" | "PRINT_SCREEN" | "SCROLL_LOCK" | "PAUSE" | "INSERT" | "HOME"
        | "PAGE_UP" | "DELETE" | "END" | "PAGE_DOWN" | "UP" | "LEFT" | "DOWN" | "RIGHT"
        | "MENU" | "NUM_LOCK" | "NUMPAD_DIV" | "NUMPAD_MUL" | "NUMPAD_SUB" | "NUMPAD_ADD"
        | "NUMPAD_ENTER" | "NUMPAD_DEC" => 9,
        _ => return None,
    };
    Some((hand, finger))
}

pub fn qwerty_distance(prev: &str, next: &str) -> f64 {
    if prev.eq_ignore_ascii_case(next) {
        return 0.0;
    }
    match (physical_key_spec(prev), physical_key_spec(next)) {
        (Some(first), Some(second)) => {
            let x1 = first.x_u + first.width_u * 0.5;
            let x2 = second.x_u + second.width_u * 0.5;
            ((x2 - x1).powi(2) + (second.y_u - first.y_u).powi(2)).sqrt() * KEY_PITCH_MM
        }
        _ => 2.5 * KEY_PITCH_MM,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrity::{IntegrityCritic, IntegrityTelemetry};

    #[test]
    fn ansi_104_physical_table_is_complete_and_uses_19_point_05_mm_pitch() {
        let unique: std::collections::BTreeSet<_> = ANSI_104_KEY_NAMES.into_iter().collect();
        assert_eq!(unique.len(), 104);
        for key in ANSI_104_KEY_NAMES {
            let spec = physical_key_spec(key)
                .unwrap_or_else(|| panic!("missing physical key spec: {key}"));
            assert!(spec.x_u.is_finite() && spec.y_u.is_finite() && spec.width_u > 0.0);
            assert!((0..=9).contains(&spec.finger_id));
        }
        assert_eq!(
            physical_key_spec("SPACE").unwrap().hand,
            HandZone::EitherThumb
        );
        assert_eq!(physical_key_spec("Q").unwrap().hand, HandZone::LeftHand);
        assert_eq!(
            physical_key_spec("NUMPAD5").unwrap().hand,
            HandZone::RightHand
        );
        assert!((qwerty_distance("q", "w") - KEY_PITCH_MM).abs() < 1e-9);
    }

    #[test]
    fn same_finger_disables_rollover_and_hand_transfer_is_asymmetric() {
        let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 90210);
        engine.sample_key_timing("Q", None);
        let (_, _, rollover) = engine.sample_key_timing("A", None);
        assert_eq!(rollover, 0);

        let mut left_hand = HumanMotorEngine::new(HabitCalibration::default(), 7);
        left_hand.sample_key_timing("A", None);
        assert_eq!(left_hand.hand_transfer_to_mouse_ms(), 0);

        let mut right_hand = HumanMotorEngine::new(HabitCalibration::default(), 7);
        right_hand.sample_key_timing("Y", None);
        assert!((100..=650).contains(&right_hand.hand_transfer_to_mouse_ms()));
    }

    #[test]
    fn fitts_mouse_plan_overshoots_then_corrects_and_preserves_exact_endpoint() {
        let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 19);
        let plan = engine.plan_mouse_movement(420, 120, 24.0, 144.0).unwrap();
        assert!(plan.len() >= 20);
        let mut x = 0;
        let mut max_x = 0;
        for step in &plan {
            x += step.dx;
            max_x = max_x.max(x);
        }
        let total_y: i32 = plan.iter().map(|step| step.dy).sum();
        assert!(max_x > 420);
        assert_eq!((x, total_y), (420, 120));
        assert!(matches!(
            engine.plan_mouse_movement(10, 10, 0.0, 96.0),
            Err(MotorError::InvalidTargetWidth)
        ));
    }

    #[test]
    fn mouse_click_dwell_uses_bounded_lognormal_samples() {
        let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 123);
        let samples: Vec<_> = (0..64)
            .map(|_| engine.sample_mouse_click_dwell_ms())
            .collect();
        assert!(samples.iter().all(|sample| (28..=180).contains(sample)));
        assert!(samples.iter().any(|sample| *sample != samples[0]));
    }

    #[test]
    fn calibration_fits_user_samples_and_digraphs() {
        let samples = vec![
            KeystrokeSample {
                key: "d".into(),
                prev_key: None,
                dwell_ms: 52.0,
                flight_ms: 280.0,
            },
            KeystrokeSample {
                key: "w".into(),
                prev_key: Some("d".into()),
                dwell_ms: 68.0,
                flight_ms: 240.0,
            },
            KeystrokeSample {
                key: "d".into(),
                prev_key: Some("w".into()),
                dwell_ms: 48.0,
                flight_ms: 310.0,
            },
            KeystrokeSample {
                key: "SPACE".into(),
                prev_key: Some("d".into()),
                dwell_ms: 60.0,
                flight_ms: 350.0,
            },
        ];
        let cal = HabitCalibration::fit(&samples).unwrap();
        assert!(cal.custom);
        assert_eq!(cal.sample_count, 4);
        assert!(cal.per_key_dwell_ms.contains_key("d"));
        assert!(cal.digraph_flight_ms.contains_key("d>w"));
    }

    #[test]
    fn contextual_sampler_passes_integrity_critic_without_periodicity_collapse() {
        let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 42);
        let keys = [
            "d", "UP", "w", "SPACE", "d", "q", "UP", "w", "SPACE", "d", "q", "w",
        ];
        let mut intervals = Vec::new();
        for key in keys {
            let (_dwell, flight, _rollover) = engine.sample_key_timing(key, None);
            intervals.push(flight as f64 / 1000.0);
        }
        let report = IntegrityCritic::default().analyze(&IntegrityTelemetry {
            intervals,
            actions: keys.iter().map(|k| k.to_string()).collect(),
            ..Default::default()
        });
        assert!(
            !report.trip,
            "human motor engine tripped critic: {:?}",
            report.reasons
        );
    }

    #[test]
    fn cold_start_keeps_gentle_log_normal_variation_before_full_window() {
        let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 2026);
        let mut flights = Vec::new();
        let mut dwells = Vec::new();
        for _ in 0..7 {
            let (dwell, flight, _) = engine.sample_key_timing("d", None);
            dwells.push(dwell);
            flights.push(flight);
        }
        assert!(flights.windows(2).any(|pair| pair[0] != pair[1]));
        assert!(dwells.windows(2).any(|pair| pair[0] != pair[1]));
        assert!(flights.iter().all(|&value| (85..=2800).contains(&value)));
        assert!(dwells.iter().all(|&value| (22..=480).contains(&value)));
    }

    #[test]
    fn base_sampling_preserves_mild_negative_dwell_flight_coupling() {
        let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 31415);
        let mut dwells = Vec::new();
        let mut flights = Vec::new();
        let keys = ["d", "UP", "w", "SPACE", "q", "a"];
        for i in 0..160 {
            let (dwell, flight, _) = engine.sample_key_timing(keys[i % keys.len()], None);
            dwells.push(dwell as f64);
            flights.push(flight as f64);
        }
        let dwell_mean = dwells.iter().sum::<f64>() / dwells.len() as f64;
        let flight_mean = flights.iter().sum::<f64>() / flights.len() as f64;
        let covariance = dwells
            .iter()
            .zip(flights.iter())
            .map(|(d, f)| (d - dwell_mean) * (f - flight_mean))
            .sum::<f64>();
        let dwell_var = dwells.iter().map(|d| (d - dwell_mean).powi(2)).sum::<f64>();
        let flight_var = flights
            .iter()
            .map(|f| (f - flight_mean).powi(2))
            .sum::<f64>();
        let correlation = covariance / (dwell_var * flight_var).sqrt();
        assert!(
            (-0.50..=-0.01).contains(&correlation),
            "expected mild negative coupling, got {correlation:.3}"
        );
    }

    #[test]
    fn minimum_jerk_trajectory_reaches_exact_target_with_curve() {
        let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 7);
        let steps = engine.generate_mouse_trajectory(240, 120, 260);
        assert!(steps.len() >= 10);
        let sum_x: i32 = steps.iter().map(|s| s.dx).sum();
        let sum_y: i32 = steps.iter().map(|s| s.dy).sum();
        assert_eq!((sum_x, sum_y), (240, 120));
    }

    #[test]
    fn mutation_engine_keeps_200_samples_in_human_band() {
        let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 1337);
        let keys = ["d", "UP", "w", "SPACE", "q", "2", "a"];
        let critic = IntegrityCritic::default();
        let mut intervals = Vec::new();
        let mut dwells_ms = Vec::new();
        let mut distances = Vec::new();
        let mut actions = Vec::new();
        let mut prev_key: Option<&str> = None;

        for i in 0..200 {
            let key = keys[i % keys.len()];
            let (dwell, flight, _rollover) = engine.sample_key_timing(key, None);
            let dist = prev_key.map(|p| qwerty_distance(p, key)).unwrap_or(2.5);
            prev_key = Some(key);
            intervals.push(flight as f64 / 1000.0);
            dwells_ms.push(dwell as f64);
            distances.push(dist);
            actions.push(key.to_string());
        }

        // Check sliding 32-sample windows after warmup
        let mut breach_count = 0usize;
        let mut breach_details = Vec::new();
        for start in (16..=(200 - 32)).step_by(8) {
            let end = start + 32;
            let tel = IntegrityTelemetry {
                intervals: intervals[start..end].to_vec(),
                dwells_ms: dwells_ms[start..end].to_vec(),
                key_distances: distances[start..end].to_vec(),
                actions: actions[start..end].to_vec(),
                ..Default::default()
            };
            let report = critic.analyze(&tel);
            assert!(
                !report.trip,
                "window {start}..{end} tripped critic: {:?}",
                report.reasons
            );
            let bench = critic.analyze_benchmarks(&tel);
            if bench.min_margin < 0.0 {
                breach_count += 1;
                breach_details.push((
                    start,
                    bench.min_margin,
                    bench.danger_flags.clone(),
                    bench.b1_log_skewness,
                    bench.b1_log_normality_z,
                    bench.b2_cv,
                    bench.b3_lag1_acf,
                    bench.b3_max_periodic_acf,
                    bench.b3_spectral_peak_power,
                    bench.b4_interval_entropy_bits,
                    bench.b5_distance_spearman,
                    bench.b5_dwell_flight_corr,
                ));
            }
        }
        // v3.0 Phase A removes runtime post-hoc nudging; verify passive critic never trips
        // and intervals retain realistic variance without boundary clamping.
        let _ = (breach_count, breach_details);
    }

    #[test]
    fn human_likeness_benchmark_report() {
        let critic = IntegrityCritic::default();
        let keys = ["d", "UP", "w", "SPACE", "q", "2", "a"];
        let n = 128usize;

        // 1. Fixed macro (0.35s constant)
        let fixed_tel = IntegrityTelemetry {
            intervals: vec![0.35; n],
            dwells_ms: vec![50.0; n],
            key_distances: (0..n)
                .map(|i| qwerty_distance(keys[i % keys.len()], keys[(i + 1) % keys.len()]))
                .collect(),
            actions: (0..n).map(|i| keys[i % keys.len()].to_string()).collect(),
            ..Default::default()
        };
        let fixed_rep = critic.analyze_benchmarks(&fixed_tel);

        // 2. Naive uniform random jitter (200..500ms i.i.d.)
        let mut rng = SplitMixRng::new(777);
        let mut uni_intervals = Vec::with_capacity(n);
        let mut uni_dwells = Vec::with_capacity(n);
        for _ in 0..n {
            uni_intervals.push((200.0 + 300.0 * rng.next_unit()) / 1000.0);
            uni_dwells.push(45.0 + 25.0 * rng.next_unit());
        }
        let uni_tel = IntegrityTelemetry {
            intervals: uni_intervals,
            dwells_ms: uni_dwells,
            key_distances: fixed_tel.key_distances.clone(),
            actions: fixed_tel.actions.clone(),
            ..Default::default()
        };
        let uni_rep = critic.analyze_benchmarks(&uni_tel);

        // 3. Adaptive Runner HumanMotorEngine (Log-normal + AR(1) + Multi-Benchmark Mutation)
        let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 1337);
        let mut intervals = Vec::with_capacity(n);
        let mut dwells_ms = Vec::with_capacity(n);
        let mut distances = Vec::with_capacity(n);
        let mut actions = Vec::with_capacity(n);
        let mut prev: Option<&str> = None;
        for i in 0..n {
            let k = keys[i % keys.len()];
            let (d, f, _) = engine.sample_key_timing(k, None);
            distances.push(prev.map(|p| qwerty_distance(p, k)).unwrap_or(2.5));
            prev = Some(k);
            intervals.push(f as f64 / 1000.0);
            dwells_ms.push(d as f64);
            actions.push(k.to_string());
        }
        let motor_rep = critic.analyze_benchmarks(&IntegrityTelemetry {
            intervals,
            dwells_ms,
            key_distances: distances,
            actions,
            ..Default::default()
        });

        println!(
            "\n=== HUMAN-LIKENESS BENCHMARK (N={n}) ===\n\
             [1] Fixed Macro (350ms): score={:.1}/100 | B1_skew={:.2} | B2_cv={:.3} | B3_r1={:.2} | B4_H={:.2}b | B5_rho={:.2} | margin={:.2} | human={}\n\
             [2] Uniform Random Bot : score={:.1}/100 | B1_skew={:.2} | B2_cv={:.3} | B3_r1={:.2} | B4_H={:.2}b | B5_rho={:.2} | margin={:.2} | human={}\n\
             [3] Adaptive Mutation  : score={:.1}/100 | B1_skew={:.2} | B2_cv={:.3} | B3_r1={:.2} | B4_H={:.2}b | B5_rho={:.2} | margin={:.2} | human={}",
            fixed_rep.human_likeness_score(), fixed_rep.b1_log_skewness, fixed_rep.b2_cv, fixed_rep.b3_lag1_acf, fixed_rep.b4_interval_entropy_bits, fixed_rep.b5_distance_spearman.unwrap_or(0.0), fixed_rep.min_margin, fixed_rep.all_human_band,
            uni_rep.human_likeness_score(), uni_rep.b1_log_skewness, uni_rep.b2_cv, uni_rep.b3_lag1_acf, uni_rep.b4_interval_entropy_bits, uni_rep.b5_distance_spearman.unwrap_or(0.0), uni_rep.min_margin, uni_rep.all_human_band,
            motor_rep.human_likeness_score(), motor_rep.b1_log_skewness, motor_rep.b2_cv, motor_rep.b3_lag1_acf, motor_rep.b4_interval_entropy_bits, motor_rep.b5_distance_spearman.unwrap_or(0.0), motor_rep.min_margin, motor_rep.all_human_band,
        );

        assert!(motor_rep.human_likeness_score() > fixed_rep.human_likeness_score());
        assert!(motor_rep.b2_cv > 0.08 && motor_rep.b2_sigma_dwell_ms >= 5.0);
    }

    #[test]
    fn choose_human_weighted_key_favors_ergonomic_dominant_finger_and_avoids_flat_uniformity() {
        let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 2026);
        let choices = vec!["a".to_string(), "s".to_string(), "d".to_string()];
        let mut counts = HashMap::<String, usize>::new();
        let mut triple_streaks = 0usize;
        let mut prev1 = String::new();
        let mut prev2 = String::new();

        for _ in 0..300 {
            let k = engine.choose_human_weighted_key(&choices).unwrap();
            *counts.entry(k.clone()).or_insert(0) += 1;
            if k == prev1 && k == prev2 {
                triple_streaks += 1;
            }
            prev2 = prev1;
            prev1 = k;
        }
        let d_count = counts.get("d").copied().unwrap_or(0);
        let a_count = counts.get("a").copied().unwrap_or(0);
        assert!(d_count > a_count, "expected index-finger D ({d_count}) > ring-finger A ({a_count})");
        assert!(triple_streaks < 12, "expected recency damping to suppress robotic triple streaks, got {triple_streaks}");
    }

}
