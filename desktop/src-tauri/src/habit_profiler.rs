//! Modular keyboard & mouse habit profiling + passive cadence monitoring service.
//!
//! Architectural boundaries:
//! - Cleanly separable from `runner.rs` and `motor.rs` (can be extracted to a standalone crate).
//! - Default ON (`enabled = true`): silently collects human keyboard & mouse samples when the
//!   runner is NOT actively dispatching synthetic inputs, refits in the background, and
//!   autonomously pauses (`AutoPausedConverged`) once statistical convergence is reached.
//! - Persists fitted profiles atomically to `.adaptive-runner/habit-profile.arprof` and delegates
//!   all raw time-series telemetry logging to the dedicated `arlog_store::ArlogLogger` module.
//! - Passive Cadence Monitor: observes live runner timing metrics in read-only mode (ZERO
//!   interference with humanistic motor generation) and exposes a bounded time-series buffer
//!   with explicit Y-axis thresholds for the real-time function graph UI.

use crate::arlog_store::{ArlogLogger, ArlogStats, ArlogStream};
use crate::motor::{HabitCalibration, KeystrokeSample};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub const ARPROF_EXTENSION: &str = "arprof";
const MIN_KEYBOARD_SAMPLES_FOR_CONVERGENCE: usize = 48;
const MIN_MOUSE_SAMPLES_FOR_CONVERGENCE: usize = 16;
const CONVERGENCE_RSE_THRESHOLD: f64 = 0.04;
const CONVERGENCE_DELTA_RATIO: f64 = 0.025;
const FIT_BATCH_INTERVAL: usize = 8;
const MAX_STORED_KEY_SAMPLES: usize = 600;
const MAX_STORED_MOUSE_SAMPLES: usize = 300;
const MAX_CADENCE_POINTS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfilerCollectionState {
    Off,
    Collecting,
    AutoPausedConverged,
}

impl ProfilerCollectionState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Collecting => "collecting",
            Self::AutoPausedConverged => "auto_paused_converged",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MouseTrajectorySample {
    pub distance_px: f64,
    pub target_width_px: f64,
    pub duration_ms: f64,
    pub curvature_ratio: f64,
    pub overshoot_ratio: f64,
    pub click_dwell_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MouseHabitProfile {
    pub custom: bool,
    pub sample_count: usize,
    pub fitts_a_ms: f64,
    pub fitts_b_ms_per_bit: f64,
    pub mean_curvature: f64,
    pub mean_overshoot: f64,
    pub mean_click_dwell_ms: f64,
}

impl Default for MouseHabitProfile {
    fn default() -> Self {
        Self {
            custom: false,
            sample_count: 0,
            fitts_a_ms: 85.0,
            fitts_b_ms_per_bit: 135.0,
            mean_curvature: 1.07,
            mean_overshoot: 0.04,
            mean_click_dwell_ms: 72.0,
        }
    }
}

impl MouseHabitProfile {
    pub fn fit(samples: &[MouseTrajectorySample]) -> Result<Self, String> {
        if samples.len() < 4 {
            return Err("마우스 프로파일링에는 최소 4개 이상의 궤적 표본이 필요합니다.".into());
        }
        let mut ids = Vec::with_capacity(samples.len());
        let mut durs = Vec::with_capacity(samples.len());
        let mut curvatures = Vec::with_capacity(samples.len());
        let mut overshoots = Vec::with_capacity(samples.len());
        let mut click_dwells = Vec::with_capacity(samples.len());

        for s in samples {
            if !s.distance_px.is_finite()
                || !s.target_width_px.is_finite()
                || !s.duration_ms.is_finite()
            {
                return Err("마우스 표본 값은 유한한 숫자여야 합니다.".into());
            }
            let dist = s.distance_px.clamp(4.0, 4000.0);
            let width = s.target_width_px.clamp(4.0, 600.0);
            let id = (dist / width + 1.0).log2();
            ids.push(id);
            durs.push(s.duration_ms.clamp(25.0, 3500.0));
            curvatures.push(s.curvature_ratio.clamp(1.0, 2.5));
            overshoots.push(s.overshoot_ratio.clamp(0.0, 0.5));
            click_dwells.push(s.click_dwell_ms.clamp(15.0, 600.0));
        }

        // Ordinary least-squares regression for Fitts's Law: MT = a + b * ID
        let n = ids.len() as f64;
        let mean_id = ids.iter().sum::<f64>() / n;
        let mean_dur = durs.iter().sum::<f64>() / n;
        let mut cov = 0.0;
        let mut var_id = 0.0;
        for (id, dur) in ids.iter().zip(durs.iter()) {
            let di = id - mean_id;
            cov += di * (dur - mean_dur);
            var_id += di * di;
        }
        let b = if var_id > 1e-6 {
            (cov / var_id).clamp(40.0, 380.0)
        } else {
            135.0
        };
        let a = (mean_dur - b * mean_id).clamp(20.0, 350.0);

        Ok(Self {
            custom: true,
            sample_count: samples.len(),
            fitts_a_ms: a,
            fitts_b_ms_per_bit: b,
            mean_curvature: curvatures.iter().sum::<f64>() / n,
            mean_overshoot: overshoots.iter().sum::<f64>() / n,
            mean_click_dwell_ms: click_dwells.iter().sum::<f64>() / n,
        })
    }
}

/// Atomic `.arprof` profile snapshot persisted to disk for zero-loss restarts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CombinedHabitProfile {
    pub magic: String,
    pub schema_version: u32,
    pub updated_ts_ms: u64,
    pub keyboard: HabitCalibration,
    pub mouse: MouseHabitProfile,
}

impl Default for CombinedHabitProfile {
    fn default() -> Self {
        Self {
            magic: "ARPROF".to_string(),
            schema_version: 1,
            updated_ts_ms: now_ms(),
            keyboard: HabitCalibration::default(),
            mouse: MouseHabitProfile::default(),
        }
    }
}

/// Single time-series observation emitted by the passive Cadence Monitor (read-only).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CadenceMetricPoint {
    pub index: u64,
    pub ts_ms: u64,
    pub interval_cv: f64,
    pub autocorr_lag1: f64,
    pub dwell_entropy: f64,
    pub robotic_risk_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CadenceThresholds {
    pub robotic_risk_max: f64,
    pub interval_cv_min: f64,
    pub autocorr_max: f64,
    pub dwell_entropy_min: f64,
}

impl Default for CadenceThresholds {
    fn default() -> Self {
        Self {
            robotic_risk_max: 0.70,
            interval_cv_min: 0.08,
            autocorr_max: 0.85,
            dwell_entropy_min: 1.10,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CadenceSeriesSnapshot {
    pub thresholds: CadenceThresholds,
    pub points: Vec<CadenceMetricPoint>,
    pub log_stats: ArlogStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HabitProfilerStatus {
    pub enabled: bool,
    pub state: ProfilerCollectionState,
    pub logging_enabled: bool,
    pub keyboard_samples: usize,
    pub mouse_samples: usize,
    pub convergence_progress: f64,
    pub profile_path: String,
    pub log_path: String,
    pub log_record_count: u64,
    pub keyboard_calibration: HabitCalibration,
    pub mouse_profile: MouseHabitProfile,
}

struct ProfilerInner {
    enabled: bool,
    state: ProfilerCollectionState,
    key_samples: VecDeque<KeystrokeSample>,
    mouse_samples: VecDeque<MouseTrajectorySample>,
    total_keyboard_samples: usize,
    total_mouse_samples: usize,
    since_last_fit: usize,
    consecutive_stable_fits: u8,
    last_fit_mean_dwell: Option<f64>,
    last_fit_mean_flight: Option<f64>,
    profile: CombinedHabitProfile,
    cadence_seq: u64,
    recent_intervals_ms: VecDeque<f64>,
    recent_dwells_ms: VecDeque<f64>,
    cadence_series: VecDeque<CadenceMetricPoint>,
    global_key_downs: std::collections::HashMap<String, u32>,
    global_last_key_up_ms: Option<u32>,
    global_last_key_name: Option<String>,
    global_move_start_ms: Option<u32>,
    global_move_start_xy: (i32, i32),
    global_last_xy: (i32, i32),
    global_path_len: f64,
    global_max_dist: f64,
    global_click_down_ms: Option<u32>,
    provenance_barrier: crate::provenance::ProvenanceBarrier,
}

/// Modular habit profiler + passive cadence monitor backed by `.arprof` and `.arlog`.
pub struct HabitProfilerService {
    profile_path: PathBuf,
    logger: Arc<ArlogLogger>,
    inner: Mutex<ProfilerInner>,
}

impl HabitProfilerService {
    pub fn initialize(workspace: impl AsRef<Path>) -> Self {
        let base = workspace.as_ref().join(".adaptive-runner");
        let profile_path = base.join(format!("habit-profile.{ARPROF_EXTENSION}"));
        let log_path = base.join("telemetry").join("session.arlog");

        let logger = Arc::new(
            ArlogLogger::open(&log_path, true).unwrap_or_else(|_| {
                let fallback = std::env::temp_dir().join("adaptive-runner-session.arlog");
                ArlogLogger::open(&fallback, true)
                    .unwrap_or_else(|_| ArlogLogger::disabled_fallback(fallback))
            }),
        );

        let loaded_profile = Self::load_profile_file(&profile_path).unwrap_or_default();
        let initial_state = if loaded_profile.keyboard.custom
            && loaded_profile.keyboard.sample_count >= MIN_KEYBOARD_SAMPLES_FOR_CONVERGENCE
        {
            ProfilerCollectionState::AutoPausedConverged
        } else {
            ProfilerCollectionState::Collecting
        };

        // Restore recent cadence points from `.arlog` so monitoring graphs survive restarts.
        let mut cadence_series = VecDeque::with_capacity(MAX_CADENCE_POINTS);
        let mut max_idx = 0u64;
        if let Ok(records) = logger.read_recent(Some(ArlogStream::CadenceMetric), MAX_CADENCE_POINTS) {
            for rec in records {
                if let Ok(pt) = serde_json::from_value::<CadenceMetricPoint>(rec.payload) {
                    if pt.index > max_idx {
                        max_idx = pt.index;
                    }
                    cadence_series.push_back(pt);
                }
            }
        }

        Self {
            profile_path,
            logger,
            inner: Mutex::new(ProfilerInner {
                enabled: true, // Default ON as requested
                state: initial_state,
                key_samples: VecDeque::with_capacity(MAX_STORED_KEY_SAMPLES),
                mouse_samples: VecDeque::with_capacity(MAX_STORED_MOUSE_SAMPLES),
                total_keyboard_samples: loaded_profile.keyboard.sample_count,
                total_mouse_samples: loaded_profile.mouse.sample_count,
                since_last_fit: 0,
                consecutive_stable_fits: 0,
                last_fit_mean_dwell: loaded_profile.keyboard.custom.then_some(loaded_profile.keyboard.mean_dwell_ms),
                last_fit_mean_flight: loaded_profile.keyboard.custom.then_some(loaded_profile.keyboard.mean_flight_ms),
                profile: loaded_profile,
                cadence_seq: max_idx,
                recent_intervals_ms: VecDeque::with_capacity(32),
                recent_dwells_ms: VecDeque::with_capacity(32),
                cadence_series,
                global_key_downs: std::collections::HashMap::new(),
                global_last_key_up_ms: None,
                global_last_key_name: None,
                global_move_start_ms: None,
                global_move_start_xy: (0, 0),
                global_last_xy: (0, 0),
                global_path_len: 0.0,
                global_max_dist: 0.0,
                global_click_down_ms: None,
            provenance_barrier: crate::provenance::ProvenanceBarrier::default(),
            }),
        }
    }

    pub fn initial_calibration(&self) -> HabitCalibration {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .profile
            .keyboard
            .clone()
    }

    pub fn set_enabled(&self, enabled: bool) -> HabitProfilerStatus {
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.enabled = enabled;
            if !enabled {
                guard.state = ProfilerCollectionState::Off;
            } else if guard.state == ProfilerCollectionState::Off {
                guard.state = if guard.consecutive_stable_fits >= 2 {
                    ProfilerCollectionState::AutoPausedConverged
                } else {
                    ProfilerCollectionState::Collecting
                };
            }
        }
        self.status()
    }

    pub fn set_logging_enabled(&self, enabled: bool) -> HabitProfilerStatus {
        self.logger.set_enabled(enabled);
        self.status()
    }

    pub fn reset_collection(&self) -> HabitProfilerStatus {
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.key_samples.clear();
            guard.mouse_samples.clear();
            guard.profile.keyboard.sample_count = 0;
            guard.profile.mouse.sample_count = 0;
            guard.total_keyboard_samples = 0;
            guard.total_mouse_samples = 0;
            guard.since_last_fit = 0;
            guard.consecutive_stable_fits = 0;
            guard.last_fit_mean_dwell = None;
            guard.last_fit_mean_flight = None;
            if guard.enabled {
                guard.state = ProfilerCollectionState::Collecting;
            }
        }
        self.status()
    }

    /// Silently ingests a keyboard sample when ON and not yet auto-paused.
    /// Returns `Some(HabitCalibration)` whenever a silent background refit completes.
    pub fn ingest_key_sample(&self, sample: KeystrokeSample) -> Option<HabitCalibration> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.enabled || guard.state != ProfilerCollectionState::Collecting {
            return None;
        }
        if !sample.dwell_ms.is_finite() || !sample.flight_ms.is_finite() {
            return None;
        }

        if guard.key_samples.len() >= MAX_STORED_KEY_SAMPLES {
            guard.key_samples.pop_front();
        }
        guard.key_samples.push_back(sample.clone());
        guard.total_keyboard_samples = guard.total_keyboard_samples.saturating_add(1);
        guard.since_last_fit += 1;

        let _ = self.logger.append(
            ArlogStream::HabitKey,
            serde_json::to_value(&sample).unwrap_or(serde_json::Value::Null),
        );

        self.maybe_silent_refit(&mut guard)
    }

    /// Silently ingests a mouse trajectory sample when ON and not yet auto-paused.
    pub fn ingest_mouse_sample(&self, sample: MouseTrajectorySample) -> Option<HabitCalibration> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.enabled || guard.state != ProfilerCollectionState::Collecting {
            return None;
        }
        if !sample.distance_px.is_finite() || !sample.duration_ms.is_finite() {
            return None;
        }

        if guard.mouse_samples.len() >= MAX_STORED_MOUSE_SAMPLES {
            guard.mouse_samples.pop_front();
        }
        guard.mouse_samples.push_back(sample.clone());
        guard.total_mouse_samples = guard.total_mouse_samples.saturating_add(1);
        guard.since_last_fit += 1;

        let _ = self.logger.append(
            ArlogStream::HabitMouse,
            serde_json::to_value(&sample).unwrap_or(serde_json::Value::Null),
        );

        self.maybe_silent_refit(&mut guard)
    }


    /// Processes OS-global physical key down/up events (guaranteed non-injected by Win32 LL hook)
    /// so silent habit collection continues even when minimized to the system tray.
    pub fn on_global_key_event(
        &self,
        key_name: &str,
        pressed: bool,
        time_ms: u32,
    ) -> Option<HabitCalibration> {
        let sample = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.enabled || guard.state != ProfilerCollectionState::Collecting {
                return None;
            }
            if pressed {
                guard
                    .global_key_downs
                    .entry(key_name.to_string())
                    .or_insert(time_ms);
                return None;
            }
            let down_ms = guard
                .global_key_downs
                .remove(key_name)
                .or_else(|| guard.global_key_downs.remove("VK_E5"))?;
            let dwell = f64::from(time_ms.wrapping_sub(down_ms)).clamp(15.0, 1200.0);
            let flight = guard
                .global_last_key_up_ms
                .map(|prev| f64::from(down_ms.wrapping_sub(prev)).clamp(40.0, 4000.0))
                .unwrap_or(260.0);
            let prev_key = guard.global_last_key_name.clone();
            guard.global_last_key_up_ms = Some(time_ms);
            guard.global_last_key_name = Some(key_name.to_string());
            KeystrokeSample {
                key: key_name.to_string(),
                prev_key,
                dwell_ms: dwell,
                flight_ms: flight,
            }
        };
        self.ingest_key_sample(sample)
    }

    /// Processes OS-global physical mouse move/click events (kind: 0=Move, 1=LeftDown, 2=LeftUp).
    pub fn on_global_mouse_event(
        &self,
        x: i32,
        y: i32,
        kind: u8,
        time_ms: u32,
    ) -> Option<HabitCalibration> {
        let sample = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.enabled || guard.state != ProfilerCollectionState::Collecting {
                return None;
            }
            match kind {
                0 => {
                    if guard.global_move_start_ms.is_none() {
                        guard.global_move_start_ms = Some(time_ms);
                        guard.global_move_start_xy = (x, y);
                        guard.global_last_xy = (x, y);
                        guard.global_path_len = 0.0;
                        guard.global_max_dist = 0.0;
                        return None;
                    }
                    let step = (((x - guard.global_last_xy.0) as f64).powi(2)
                        + ((y - guard.global_last_xy.1) as f64).powi(2))
                    .sqrt();
                    guard.global_path_len += step;
                    guard.global_last_xy = (x, y);
                    let dist = (((x - guard.global_move_start_xy.0) as f64).powi(2)
                        + ((y - guard.global_move_start_xy.1) as f64).powi(2))
                    .sqrt();
                    if dist > guard.global_max_dist {
                        guard.global_max_dist = dist;
                    }
                    return None;
                }
                1 => {
                    guard.global_click_down_ms = Some(time_ms);
                    if guard.global_move_start_ms.is_none() {
                        guard.global_move_start_ms = Some(time_ms);
                        guard.global_move_start_xy = (x, y);
                        guard.global_last_xy = (x, y);
                    }
                    return None;
                }
                _ => {
                    let click_dwell = guard
                        .global_click_down_ms
                        .take()
                        .map(|d| f64::from(time_ms.wrapping_sub(d)).clamp(15.0, 600.0))
                        .unwrap_or(65.0);
                    let start_ms = guard.global_move_start_ms.take();
                    let start_xy = guard.global_move_start_xy;
                    let path_len = guard.global_path_len;
                    let max_dist = guard.global_max_dist;
                    guard.global_path_len = 0.0;
                    guard.global_max_dist = 0.0;

                    let start_ms = start_ms?;
                    let direct_dist =
                        (((x - start_xy.0) as f64).powi(2) + ((y - start_xy.1) as f64).powi(2))
                            .sqrt();
                    if direct_dist < 16.0 {
                        return None;
                    }
                    let duration = f64::from(time_ms.wrapping_sub(start_ms)).clamp(25.0, 3500.0);
                    let curvature = if path_len > direct_dist {
                        (path_len / direct_dist).min(2.5)
                    } else {
                        1.0
                    };
                    let overshoot = if max_dist > direct_dist {
                        ((max_dist - direct_dist) / direct_dist).min(0.5)
                    } else {
                        0.0
                    };
                    MouseTrajectorySample {
                        distance_px: direct_dist,
                        target_width_px: 36.0,
                        duration_ms: duration,
                        curvature_ratio: curvature,
                        overshoot_ratio: overshoot,
                        click_dwell_ms: click_dwell,
                    }
                }
            }
        };
        self.ingest_mouse_sample(sample)
    }

    /// Passive read-only observer called on executed ticks to log time-series metrics
    /// without ever mutating or blocking the humanistic motor generator.
    pub fn record_cadence_observation(&self, dwell_ms: u32, interval_ms: u32) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.recent_dwells_ms.len() >= 24 {
            guard.recent_dwells_ms.pop_front();
        }
        guard.recent_dwells_ms.push_back(f64::from(dwell_ms.max(1)));

        if interval_ms > 0 {
            if guard.recent_intervals_ms.len() >= 24 {
                guard.recent_intervals_ms.pop_front();
            }
            guard.recent_intervals_ms.push_back(f64::from(interval_ms));
        }

        let intervals: Vec<f64> = guard.recent_intervals_ms.iter().copied().collect();
        let dwells: Vec<f64> = guard.recent_dwells_ms.iter().copied().collect();

        let interval_cv = compute_cv(&intervals);
        let autocorr_lag1 = compute_lag1_autocorr(&intervals);
        let dwell_entropy = compute_shannon_entropy(&dwells, 8.0);
        let robotic_risk_score = compute_robotic_risk(interval_cv, autocorr_lag1, dwell_entropy);

        guard.cadence_seq += 1;
        let point = CadenceMetricPoint {
            index: guard.cadence_seq,
            ts_ms: now_ms(),
            interval_cv,
            autocorr_lag1,
            dwell_entropy,
            robotic_risk_score,
        };
        if guard.cadence_series.len() >= MAX_CADENCE_POINTS {
            guard.cadence_series.pop_front();
        }
        // Keep live Monitor Graph series in memory only; never append synthetic Runner outputs
        // into the human habit `.arlog` archive (0% self-contamination contract).
        guard.cadence_series.push_back(point);
    }

    pub fn cadence_series(&self, limit: usize) -> CadenceSeriesSnapshot {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let cap = if limit == 0 { MAX_CADENCE_POINTS } else { limit.min(MAX_CADENCE_POINTS) };
        let start = guard.cadence_series.len().saturating_sub(cap);
        let points: Vec<CadenceMetricPoint> = guard.cadence_series.iter().skip(start).cloned().collect();
        CadenceSeriesSnapshot {
            thresholds: CadenceThresholds::default(),
            points,
            log_stats: self.logger.stats(),
        }
    }

    pub fn status(&self) -> HabitProfilerStatus {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let log_stats = self.logger.stats();
        let kb_count = guard.total_keyboard_samples.max(guard.key_samples.len());
        let ms_count = guard.total_mouse_samples.max(guard.mouse_samples.len());
        let progress = if guard.state == ProfilerCollectionState::AutoPausedConverged {
            1.0
        } else {
            let kb_ratio = (kb_count as f64 / MIN_KEYBOARD_SAMPLES_FOR_CONVERGENCE as f64).min(1.0);
            let ms_ratio = (ms_count as f64 / MIN_MOUSE_SAMPLES_FOR_CONVERGENCE as f64).min(1.0);
            (kb_ratio * 0.7 + ms_ratio * 0.3).clamp(0.0, 0.99)
        };
        HabitProfilerStatus {
            enabled: guard.enabled,
            state: guard.state,
            logging_enabled: log_stats.enabled,
            keyboard_samples: kb_count,
            mouse_samples: ms_count,
            convergence_progress: progress,
            profile_path: self.profile_path.to_string_lossy().to_string(),
            log_path: log_stats.file_path,
            log_record_count: log_stats.record_count,
            keyboard_calibration: guard.profile.keyboard.clone(),
            mouse_profile: guard.profile.mouse.clone(),
        }
    }

    fn maybe_silent_refit(&self, guard: &mut ProfilerInner) -> Option<HabitCalibration> {
        if guard.since_last_fit < FIT_BATCH_INTERVAL {
            return None;
        }
        guard.since_last_fit = 0;

        let mut updated_kb: Option<HabitCalibration> = None;
        if guard.key_samples.len() >= 4 {
            let slice: Vec<KeystrokeSample> = guard.key_samples.iter().cloned().collect();
            if let Ok(cal) = HabitCalibration::fit(&slice) {
                let stable = check_fit_stability(
                    &cal,
                    guard.last_fit_mean_dwell,
                    guard.last_fit_mean_flight,
                    guard.key_samples.len(),
                );
                guard.last_fit_mean_dwell = Some(cal.mean_dwell_ms);
                guard.last_fit_mean_flight = Some(cal.mean_flight_ms);
                if stable {
                    guard.consecutive_stable_fits = guard.consecutive_stable_fits.saturating_add(1);
                } else {
                    guard.consecutive_stable_fits = 0;
                }
                guard.profile.keyboard = cal.clone();
                updated_kb = Some(cal);
            }
        }

        if guard.mouse_samples.len() >= 4 {
            let slice: Vec<MouseTrajectorySample> = guard.mouse_samples.iter().cloned().collect();
            if let Ok(mouse_prof) = MouseHabitProfile::fit(&slice) {
                guard.profile.mouse = mouse_prof;
            }
        }

        // Algorithmic Auto-Stop: once keyboard statistics have converged across 2 consecutive fits
        // (and mouse has converged or no mouse movement was present yet after 1.5x keyboard floor),
        // silently pause collection to save CPU and prevent overfitting/drift.
        let mouse_ready = guard.mouse_samples.len() >= MIN_MOUSE_SAMPLES_FOR_CONVERGENCE
            || guard.key_samples.len() >= (MIN_KEYBOARD_SAMPLES_FOR_CONVERGENCE * 3 / 2);
        if guard.consecutive_stable_fits >= 2 && mouse_ready {
            guard.state = ProfilerCollectionState::AutoPausedConverged;
        }

        if updated_kb.is_some() || guard.profile.mouse.custom {
            guard.profile.updated_ts_ms = now_ms();
            let _ = Self::save_profile_file(&self.profile_path, &guard.profile);
            let _ = self.logger.append(
                ArlogStream::ProfileSnapshot,
                serde_json::to_value(&guard.profile).unwrap_or(serde_json::Value::Null),
            );
        }

        updated_kb
    }

    fn load_profile_file(path: &Path) -> Option<CombinedHabitProfile> {
        let raw = fs::read_to_string(path).ok()?;
        let parsed: CombinedHabitProfile = serde_json::from_str(&raw).ok()?;
        if parsed.magic != "ARPROF" {
            return None;
        }
        Some(parsed)
    }

    fn save_profile_file(path: &Path, profile: &CombinedHabitProfile) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut encoded = serde_json::to_string_pretty(profile)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        encoded.push('\n');
        crate::security_io::write_secure_atomic(path, encoded.as_bytes())
    }
}

fn check_fit_stability(
    cal: &HabitCalibration,
    prev_dwell: Option<f64>,
    prev_flight: Option<f64>,
    n: usize,
) -> bool {
    if n < MIN_KEYBOARD_SAMPLES_FOR_CONVERGENCE {
        return false;
    }
    let sqrt_n = (n as f64).sqrt();
    let rse_dwell = cal.std_dwell_ms / (cal.mean_dwell_ms.max(1.0) * sqrt_n);
    let rse_flight = cal.std_flight_ms / (cal.mean_flight_ms.max(1.0) * sqrt_n);
    if rse_dwell > CONVERGENCE_RSE_THRESHOLD || rse_flight > CONVERGENCE_RSE_THRESHOLD {
        return false;
    }
    match (prev_dwell, prev_flight) {
        (Some(pd), Some(pf)) => {
            let dd = (cal.mean_dwell_ms - pd).abs() / pd.max(1.0);
            let df = (cal.mean_flight_ms - pf).abs() / pf.max(1.0);
            dd <= CONVERGENCE_DELTA_RATIO && df <= CONVERGENCE_DELTA_RATIO
        }
        _ => false,
    }
}

fn compute_cv(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.25;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    if mean <= 1e-6 {
        return 0.0;
    }
    let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
    (var.sqrt() / mean).clamp(0.0, 2.0)
}

fn compute_lag1_autocorr(values: &[f64]) -> f64 {
    if values.len() < 4 {
        return 0.15;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let mut num = 0.0;
    let mut den = 0.0;
    for i in 0..values.len() {
        let d = values[i] - mean;
        den += d * d;
        if i + 1 < values.len() {
            num += d * (values[i + 1] - mean);
        }
    }
    if den <= 1e-6 {
        return 1.0;
    }
    (num / den).abs().clamp(0.0, 1.0)
}

fn compute_shannon_entropy(values: &[f64], bin_width: f64) -> f64 {
    if values.is_empty() {
        return 2.0;
    }
    let mut bins = std::collections::HashMap::<i64, usize>::new();
    for &v in values {
        let key = (v / bin_width).floor() as i64;
        *bins.entry(key).or_insert(0) += 1;
    }
    let n = values.len() as f64;
    let mut entropy = 0.0;
    for count in bins.values() {
        let p = *count as f64 / n;
        if p > 0.0 {
            entropy -= p * p.log2();
        }
    }
    entropy.clamp(0.0, 5.0)
}

/// Composite 0.0..1.0 robotic-risk indicator for intuitive Y-axis threshold graphing.
fn compute_robotic_risk(interval_cv: f64, autocorr_lag1: f64, dwell_entropy: f64) -> f64 {
    let cv_risk = if interval_cv < 0.08 {
        ((0.08 - interval_cv) / 0.08).clamp(0.0, 1.0)
    } else {
        (0.16 - interval_cv).max(0.0) / 0.16 * 0.35
    };
    let ac_risk = ((autocorr_lag1 - 0.55) / 0.45).clamp(0.0, 1.0);
    let ent_risk = ((1.8 - dwell_entropy) / 1.8).clamp(0.0, 1.0);
    (0.45 * cv_risk + 0.30 * ac_risk + 0.25 * ent_risk).clamp(0.0, 1.0)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}




impl HabitProfilerService {
    /// Phase 17 (T1/T2): Filters global keyboard events through `ProvenanceBarrier` before
    /// admitting `VerifiedHumanInput` to habit profiling (0% self-contamination).
    pub fn admit_and_record_key_event(
        &self,
        provenance: crate::provenance::EventProvenance,
        key: &str,
        pressed: bool,
        time_ms: u32,
    ) -> Option<HabitCalibration> {
        self.admit_and_record_key_event_at(
            provenance,
            key,
            pressed,
            time_ms,
            crate::runner::monotonic_ms(),
        )
    }

    /// Phase 21 (RT-03): Gates global mouse events through `ProvenanceBarrier` before profiling.
    pub fn admit_and_record_mouse_event(
        &self,
        provenance: crate::provenance::EventProvenance,
        x: i32,
        y: i32,
        kind_code: u8,
        time_ms: u32,
    ) -> Option<HabitCalibration> {
        self.admit_and_record_mouse_event_at(
            provenance,
            x,
            y,
            kind_code,
            time_ms,
            crate::runner::monotonic_ms(),
        )
    }

    pub fn admit_and_record_mouse_event_at(
        &self,
        provenance: crate::provenance::EventProvenance,
        x: i32,
        y: i32,
        kind_code: u8,
        time_ms: u32,
        barrier_now_ms: u64,
    ) -> Option<HabitCalibration> {
        let admitted = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .provenance_barrier
                .admit_mouse_event(provenance, barrier_now_ms)
        };
        if !admitted {
            return None;
        }
        self.on_global_mouse_event(x, y, kind_code, time_ms)
    }

    /// Testable variant taking an explicit barrier wall-clock `barrier_now_ms` (Unix epoch ms)
    /// separate from Win32 `kb.time` (`time_ms: u32` uptime ms) to prevent clock-domain mismatch.
    pub fn admit_and_record_key_event_at(
        &self,
        provenance: crate::provenance::EventProvenance,
        key: &str,
        pressed: bool,
        time_ms: u32,
        barrier_now_ms: u64,
    ) -> Option<HabitCalibration> {
        let verified = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let v = guard
                .provenance_barrier
                .admit_key_event(provenance, key, pressed, barrier_now_ms)?;
            if v.after_gap() {
                guard.global_last_key_name = None;
                guard.global_last_key_up_ms = None;
            }
            v
        };
        self.on_global_key_event(verified.key(), verified.pressed(), time_ms)
    }

    pub fn notify_runner_armed(&self, now_ms: u64) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.provenance_barrier.on_runner_armed(now_ms);
        guard.global_last_key_name = None;
        guard.global_last_key_up_ms = None;
    }

    pub fn notify_runner_disarmed(&self, now_ms: u64) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.provenance_barrier.on_runner_disarmed(now_ms);
    }

    pub fn collector_status_response(&self) -> crate::hub_contract::CollectorStatusResponse {
        let st = self.status();
        let log_stats = self.logger.stats();
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        crate::hub_contract::CollectorStatusResponse {
            enabled: st.enabled,
            state: st.state.as_str().to_string(),
            gate_state: guard
                .provenance_barrier
                .effective_state(crate::runner::monotonic_ms()),
            keyboard_samples: st.keyboard_samples,
            mouse_samples: st.mouse_samples,
            convergence_progress: st.convergence_progress,
            provenance_stats: guard.provenance_barrier.stats.clone(),
            rotated_archive_count: log_stats.rotated_archive_count,
            state_seq: crate::hub_contract::next_hub_state_seq(),
        }
    }
}

// ============================================================================
// Adaptive Runner v3.0 Phase A — `.arprof v2` Schema & Pure-Rust SHA-256
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArProfV2 {
    pub schema_version: String,
    pub profile_id: String,
    pub updated_ts_ms: u64,
    pub migrated_from_v1: bool,
    pub priors: crate::motor_v3::BiomechPriors,
    pub class_posteriors: std::collections::HashMap<crate::motor_v3::TransitionClass, crate::motor_v3::NiwSufficientStats>,
    pub digraph_niw_sparse: std::collections::HashMap<String, crate::motor_v3::NiwSufficientStats>,
    pub bct_transition_tree: crate::motor_v3::BctTransitionTree,
    pub cognitive_drift_params: crate::motor_v3::CognitiveDriftParams,
    pub pointer_closed_loop_params: crate::motor_v3::PointerPhysicsParams,
    pub canonical_payload_sha256: String,
}

impl Default for ArProfV2 {
    fn default() -> Self {
        let mut prof = Self {
            schema_version: "3.0.0".to_string(),
            profile_id: Uuid::new_v4().to_string(),
            updated_ts_ms: now_ms(),
            migrated_from_v1: false,
            priors: crate::motor_v3::BiomechPriors::default(),
            class_posteriors: std::collections::HashMap::new(),
            digraph_niw_sparse: std::collections::HashMap::new(),
            bct_transition_tree: crate::motor_v3::BctTransitionTree::default(),
            cognitive_drift_params: crate::motor_v3::CognitiveDriftParams::default(),
            pointer_closed_loop_params: crate::motor_v3::PointerPhysicsParams::default(),
            canonical_payload_sha256: String::new(),
        };
        prof.canonical_payload_sha256 = prof.canonical_sha256_hex();
        prof
    }
}

impl ArProfV2 {
    /// Automatically migrates a legacy `.arprof v1` profile by softly seeding NIW pseudo-observations
    /// capped at `n_v1 = min(sample_count, 15)` so Bayesian shrinkage remains well-calibrated.
    pub fn migrate_from_v1(v1: &CombinedHabitProfile) -> Self {
        let mut v2 = Self::default();
        v2.migrated_from_v1 = true;
        v2.updated_ts_ms = v1.updated_ts_ms;
        let pseudo_n = v1.keyboard.sample_count.min(15);
        let log_h = (v1.keyboard.mean_dwell_ms.clamp(20.0, 600.0) / 1000.0).ln();
        let log_dd = ((v1.keyboard.mean_dwell_ms + v1.keyboard.mean_flight_ms).clamp(40.0, 2500.0) / 1000.0).ln();
        let mut cross = crate::motor_v3::NiwSufficientStats::default();
        for _ in 0..pseudo_n {
            cross.observe([log_h, log_dd]);
        }
        v2.class_posteriors.insert(crate::motor_v3::TransitionClass::CrossHand, cross);

        for (digraph, flight_ms) in &v1.keyboard.digraph_flight_ms {
            let mut st = crate::motor_v3::NiwSufficientStats::default();
            let dg_dd = ((v1.keyboard.mean_dwell_ms + *flight_ms).clamp(40.0, 2500.0) / 1000.0).ln();
            st.observe([log_h, dg_dd]);
            v2.digraph_niw_sparse.insert(digraph.clone(), st);
        }
        v2.canonical_payload_sha256 = v2.canonical_sha256_hex();
        v2
    }

    /// Computes a deterministic SHA-256 hex digest over the canonical payload (excluding the digest field).
    pub fn canonical_sha256_hex(&self) -> String {
        let mut clone = self.clone();
        clone.canonical_payload_sha256.clear();
        let bytes = serde_json::to_vec(&clone).unwrap_or_default();
        sha256_hex(&bytes)
    }

    pub fn verify_integrity(&self) -> bool {
        !self.canonical_payload_sha256.is_empty()
            && self.canonical_payload_sha256 == self.canonical_sha256_hex()
    }

    /// Atomically promotes a verified ArProfV2 to `target`, archiving the prior version to `.prev`.
    pub fn atomic_promote(target: &Path, candidate: &ArProfV2) -> Result<(), String> {
        if !candidate.verify_integrity() {
            return Err("ArProfV2 SHA-256 integrity check failed; promotion blocked".into());
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
        }
        if target.exists() {
            let prev = target.with_extension("arprof2.prev");
            let _ = fs::copy(target, &prev);
        }
        let payload = serde_json::to_vec_pretty(candidate)
            .map_err(|e| format!("serialize ArProfV2 failed: {e}"))?;
        crate::security_io::write_secure_atomic(target, &payload)
            .map_err(|e| format!("secure atomic write failed: {e}"))?;
        Ok(())
    }
}

pub fn sha256_hex_public(data: &[u8]) -> String {
    sha256_hex(data)
}

/// Pure-Rust FIPS 180-4 SHA-256 (zero external crate dependency).
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4*i], chunk[4*i+1], chunk[4*i+2], chunk[4*i+3]]);
        }
        for i in 16..64 {
            let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3);
            let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10);
            w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(temp1);
            d = c; c = b; b = a; a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a); h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c); h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e); h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g); h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn profiler_defaults_on_and_auto_pauses_after_convergence() {
        let dir = TempDir::new().unwrap();
        let svc = HabitProfilerService::initialize(dir.path());
        assert!(svc.status().enabled);
        assert_eq!(svc.status().state, ProfilerCollectionState::Collecting);

        // Feed mouse samples alongside steady human-like keyboard samples before convergence auto-stop.
        for i in 0..20 {
            let dist = 120.0 + (i as f64) * 15.0;
            svc.ingest_mouse_sample(MouseTrajectorySample {
                distance_px: dist,
                target_width_px: 36.0,
                duration_ms: 95.0 + 130.0 * (dist / 36.0 + 1.0).log2(),
                curvature_ratio: 1.08,
                overshoot_ratio: 0.03,
                click_dwell_ms: 68.0,
            });
        }
        for i in 0..80 {
            let dwell = 58.0 + ((i % 5) as f64 - 2.0) * 1.5;
            let flight = 240.0 + ((i % 7) as f64 - 3.0) * 4.0;
            svc.ingest_key_sample(KeystrokeSample {
                key: if i % 2 == 0 { "d".into() } else { "w".into() },
                prev_key: Some(if i % 2 == 0 { "w".into() } else { "d".into() }),
                dwell_ms: dwell,
                flight_ms: flight,
            });
        }

        let status = svc.status();
        assert_eq!(status.state, ProfilerCollectionState::AutoPausedConverged);
        assert!(status.keyboard_calibration.custom);
        assert!(status.mouse_profile.custom);
        assert!(Path::new(&status.profile_path).exists());
        assert!(Path::new(&status.log_path).exists());
    }

    #[test]
    fn passive_cadence_observer_keeps_series_in_memory_without_polluting_arlog() {
        let dir = TempDir::new().unwrap();
        let svc = HabitProfilerService::initialize(dir.path());
        for i in 0..12 {
            svc.record_cadence_observation(55 + (i % 4) * 3, 220 + (i % 5) * 12);
        }
        let series = svc.cadence_series(20);
        assert_eq!(series.points.len(), 12);
        assert_eq!(series.thresholds.robotic_risk_max, 0.70);
        assert_eq!(series.log_stats.record_count, 0);
    }

    #[test]
    fn sample_counters_increment_immediately_above_loaded_baseline() {
        let dir = TempDir::new().unwrap();
        let svc = HabitProfilerService::initialize(dir.path());
        {
            let mut guard = svc.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.profile.mouse.sample_count = 40;
            guard.total_mouse_samples = 40;
        }
        assert_eq!(svc.status().mouse_samples, 40);
        svc.ingest_mouse_sample(MouseTrajectorySample {
            distance_px: 150.0,
            target_width_px: 36.0,
            duration_ms: 180.0,
            curvature_ratio: 1.05,
            overshoot_ratio: 0.02,
            click_dwell_ms: 65.0,
        });
        assert_eq!(svc.status().mouse_samples, 41);
    }

    #[test]
    fn korean_ime_vk_processkey_fallback_records_keystroke() {
        let dir = TempDir::new().unwrap();
        let svc = HabitProfilerService::initialize(dir.path());
        svc.on_global_key_event("VK_E5", true, 1000);
        svc.on_global_key_event("d", false, 1075);
        assert_eq!(svc.status().keyboard_samples, 1);
    }

    #[test]
    fn provenance_barrier_blocks_synthetic_and_armed_events_in_profiler_service() {
        let dir = TempDir::new().unwrap();
        let svc = HabitProfilerService::initialize(dir.path());
        let human = crate::provenance::EventProvenance::HumanPhysical { device_handle: 55 };

        svc.notify_runner_armed(1000);
        svc.admit_and_record_key_event_at(
            crate::provenance::EventProvenance::SyntheticSoftware,
            "d",
            true,
            100,
            1010,
        );
        svc.admit_and_record_key_event_at(
            crate::provenance::EventProvenance::SyntheticSoftware,
            "d",
            false,
            170,
            1080,
        );
        svc.admit_and_record_key_event_at(human, "w", true, 200, 1100);
        svc.admit_and_record_key_event_at(human, "w", false, 260, 1160);
        assert_eq!(svc.status().keyboard_samples, 0);

        svc.notify_runner_disarmed(1200);
        // Inside 500ms cooldown -> still blocked
        svc.admit_and_record_key_event_at(human, "w", true, 300, 1600);
        svc.admit_and_record_key_event_at(human, "w", false, 360, 1660);
        assert_eq!(svc.status().keyboard_samples, 0);

        // Past 500ms cooldown -> human keystroke admitted
        svc.admit_and_record_key_event_at(human, "w", true, 400, 1800);
        svc.admit_and_record_key_event_at(human, "w", false, 470, 1870);
        let resp = svc.collector_status_response();
        assert_eq!(resp.state, "collecting");
        assert_eq!(resp.keyboard_samples, 1);
        assert!(resp.provenance_stats.rejected_synthetic_software >= 2);
    }

    #[test]
    fn collector_pause_resume_and_reset_maintain_state_invariants() {
        let dir = TempDir::new().unwrap();
        let svc = HabitProfilerService::initialize(dir.path());

        let paused = svc.set_enabled(false);
        assert!(!paused.enabled);
        assert_eq!(paused.state, ProfilerCollectionState::Off);
        assert_eq!(svc.collector_status_response().state, "off");

        // Ingesting while paused must not accumulate samples
        svc.ingest_key_sample(KeystrokeSample {
            key: "a".into(),
            prev_key: None,
            dwell_ms: 65.0,
            flight_ms: 210.0,
        });
        assert_eq!(svc.status().keyboard_samples, 0);

        // Resume and record 1 sample, then reset
        let resumed = svc.set_enabled(true);
        assert!(resumed.enabled);
        assert_eq!(resumed.state, ProfilerCollectionState::Collecting);
        svc.ingest_key_sample(KeystrokeSample {
            key: "a".into(),
            prev_key: None,
            dwell_ms: 65.0,
            flight_ms: 210.0,
        });
        assert_eq!(svc.status().keyboard_samples, 1);

        let reset = svc.reset_collection();
        assert_eq!(reset.keyboard_samples, 0);
        assert_eq!(reset.state, ProfilerCollectionState::Collecting);
    }

    #[test]
    fn mouse_provenance_barrier_blocks_while_armed_and_admits_after_cooldown() {
        let dir = TempDir::new().unwrap();
        let svc = HabitProfilerService::initialize(dir.path());
        let human = crate::provenance::EventProvenance::HumanPhysical { device_handle: 77 };

        svc.notify_runner_armed(2000);
        svc.admit_and_record_mouse_event_at(human, 10, 10, 0, 100, 2010);
        svc.admit_and_record_mouse_event_at(human, 200, 120, 1, 250, 2050);
        svc.admit_and_record_mouse_event_at(human, 200, 120, 2, 320, 2080);
        assert_eq!(svc.status().mouse_samples, 0);

        svc.notify_runner_disarmed(2100);
        // Past 500ms cooldown -> move + click down + click up admitted
        svc.admit_and_record_mouse_event_at(human, 10, 10, 0, 500, 2700);
        svc.admit_and_record_mouse_event_at(human, 220, 150, 1, 680, 2880);
        svc.admit_and_record_mouse_event_at(human, 220, 150, 2, 750, 2950);
        assert_eq!(svc.status().mouse_samples, 1);
    }
}
