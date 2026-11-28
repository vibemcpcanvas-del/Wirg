//! Human-like motor-control engine:
//! - User-recorded habit calibration (per-key & digraph statistics)
//! - AR(1) autocorrelated rhythm drift + QWERTY physical-distance flight time + rollover
//! - Flash & Hogan minimum-jerk curved mouse trajectory generator

use crate::integrity::{IntegrityCritic, IntegrityTelemetry};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::f64::consts::PI;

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
            key_groups
                .entry(s.key.to_ascii_lowercase())
                .or_default()
                .push(dwell);
            if let Some(prev) = &s.prev_key {
                let pair = format!(
                    "{}>{}",
                    prev.to_ascii_lowercase(),
                    s.key.to_ascii_lowercase()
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

/// Deterministic PRNG (SplitMix64) so motor generation is reproducible in tests.
#[derive(Debug, Clone)]
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_add(0x9E37_79B9_7F4A_7C15),
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_unit(&mut self) -> f64 {
        let bits = self.next_u64() >> 11;
        ((bits as f64) + 0.5) / ((1u64 << 53) as f64)
    }

    fn next_gaussian(&mut self) -> f64 {
        let u1 = self.next_unit().max(1e-12);
        let u2 = self.next_unit();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }

    /// Samples from a log-normal distribution parameterized by target `(mean, std)`
    /// so generated intervals exhibit natural positive right-skewness (B1).
    fn next_lognormal(&mut self, mean: f64, std: f64) -> f64 {
        let z = self.next_gaussian();
        self.next_lognormal_with_z(mean, std, z)
    }

    fn next_lognormal_with_z(&mut self, mean: f64, std: f64, z: f64) -> f64 {
        let safe_mean = mean.max(1.0);
        let safe_std = std.max(0.5);
        let sigma_sq = (1.0 + (safe_std / safe_mean).powi(2)).ln();
        let sigma = sigma_sq.sqrt();
        let mu = safe_mean.ln() - 0.5 * sigma_sq;
        (mu + sigma * z).exp()
    }

    /// Reflects out-of-range samples back into the interval and moves values away from a narrow
    /// edge band. This avoids the point mass created by hard clamping at motor bounds.
    fn soft_reflect(&mut self, mut value: f64, low: f64, high: f64) -> f64 {
        if !value.is_finite() {
            return (low + high) * 0.5;
        }
        if high <= low {
            return low;
        }
        for _ in 0..8 {
            if (low..=high).contains(&value) {
                break;
            }
            value = if value < low {
                low + (low - value)
            } else {
                high - (value - high)
            };
        }
        if value < low || value > high {
            value = (low + high) * 0.5;
        }

        let edge = ((high - low) * 0.015).max(0.5);
        if value - low < edge {
            value = low + edge + self.next_unit() * edge;
        } else if high - value < edge {
            value = high - edge - self.next_unit() * edge;
        }
        value.max(low).min(high)
    }
}

const MOTOR_HISTORY_CAP: usize = 32;

/// Contextual human motor-control sampler with AR(1) tempo autocorrelation
/// and multi-benchmark anti-convergence mutation.
#[derive(Debug, Clone)]
pub struct HumanMotorEngine {
    pub calibration: HabitCalibration,
    rng: Rng,
    tempo_state: f64,
    last_key: Option<String>,
    seq: u64,
    recent_flights_ms: VecDeque<f64>,
    recent_dwells_ms: VecDeque<f64>,
    recent_distances: VecDeque<f64>,
    recent_keys: VecDeque<String>,
}

impl HumanMotorEngine {
    pub fn new(calibration: HabitCalibration, seed: u64) -> Self {
        Self {
            calibration,
            rng: Rng::new(seed),
            tempo_state: 0.0,
            last_key: None,
            seq: 0,
            recent_flights_ms: VecDeque::with_capacity(MOTOR_HISTORY_CAP),
            recent_dwells_ms: VecDeque::with_capacity(MOTOR_HISTORY_CAP),
            recent_distances: VecDeque::with_capacity(MOTOR_HISTORY_CAP),
            recent_keys: VecDeque::with_capacity(MOTOR_HISTORY_CAP),
        }
    }

    pub fn update_calibration(&mut self, calibration: HabitCalibration) {
        self.calibration = calibration;
    }

    /// Samples a single context-aware keystroke (dwell, flight, and optional rollover)
    /// and mutates timing when needed to avoid converging near any B1-B5 benchmark threshold.
    pub fn sample_key_timing(
        &mut self,
        key: &str,
        max_duration_ms: Option<f64>,
    ) -> (u32, u32, u32) {
        // AR(1) slow rhythm drift (phi = 0.68) for natural human tempo autocorrelation in [0.05, 0.45].
        self.tempo_state =
            (0.68 * self.tempo_state + 0.32 * self.rng.next_gaussian()).clamp(-1.8, 1.8);

        let key_lower = key.to_ascii_lowercase();
        let base_dwell = self
            .calibration
            .per_key_dwell_ms
            .get(&key_lower)
            .copied()
            .unwrap_or_else(|| {
                let role_scale = match key_lower.as_str() {
                    "up" | "down" | "left" | "right" | "w" => 1.18,
                    "space" => 1.08,
                    _ => 1.0,
                };
                self.calibration.mean_dwell_ms * role_scale
            });

        // Use a shared latent motor-control factor with opposite signs so dwell and flight retain
        // the mild negative coupling expected from a single keystroke transition.
        let coupling_z = self.rng.next_gaussian();
        let dwell_z = 0.84 * coupling_z + 0.543 * self.rng.next_gaussian();
        let flight_z = -0.45 * coupling_z + 0.893 * self.rng.next_gaussian();
        let dwell_raw = self.rng.next_lognormal_with_z(
            base_dwell * (1.0 - 0.06 * self.tempo_state),
            self.calibration.std_dwell_ms,
            dwell_z,
        );
        let mut dwell = self.rng.soft_reflect(dwell_raw, 22.0, 480.0);

        let phys_dist = self
            .last_key
            .as_deref()
            .map(|prev| qwerty_distance(prev, &key_lower))
            .unwrap_or(2.5);

        let base_flight = self
            .last_key
            .as_deref()
            .and_then(|prev| {
                let pair = format!("{}>{}", prev.to_ascii_lowercase(), key_lower);
                self.calibration.digraph_flight_ms.get(&pair).copied()
            })
            .unwrap_or_else(|| {
                let dist_factor = self
                    .last_key
                    .as_deref()
                    .map(|prev| qwerty_distance_factor(prev, &key_lower))
                    .unwrap_or(1.0);
                self.calibration.mean_flight_ms * dist_factor
            });

        let flight_raw = self.rng.next_lognormal_with_z(
            base_flight * (1.0 + 0.40 * self.tempo_state),
            self.calibration.std_flight_ms,
            flight_z,
        );
        let mut flight = self.rng.soft_reflect(flight_raw, 85.0, 2800.0);

        (dwell, flight) = self.mutate_timing(&key_lower, dwell, flight, phys_dist, max_duration_ms);

        if let Some(limit) = max_duration_ms {
            let safe_limit = limit.max(25.0);
            let dwell_high = (safe_limit * 0.45).max(22.0);
            dwell = self.rng.soft_reflect(dwell, 22.0, dwell_high);
            let flight_high = (safe_limit - dwell).max(85.0);
            flight = self.rng.soft_reflect(flight, 85.0, flight_high);
        }

        // Occasional gentle key rollover (overlap) when transitioning between different keys.
        let rollover = if self
            .last_key
            .as_deref()
            .map(|p| p != key_lower)
            .unwrap_or(false)
            && self.rng.next_unit() < 0.28
        {
            (dwell * (0.12 + 0.15 * self.rng.next_unit())).round() as u32
        } else {
            0
        };

        self.push_history(key_lower.clone(), dwell, flight, phys_dist);
        self.last_key = Some(key_lower);
        (dwell.round() as u32, flight.round() as u32, rollover)
    }

    /// Evaluates candidate `(dwell_ms, flight_ms)` against the B1-B5 benchmark critic over the
    /// sliding history window. Perturbation intensity changes continuously with the current
    /// margin; there is no threshold-triggered mutation branch.
    pub fn mutate_timing(
        &mut self,
        key: &str,
        base_dwell_ms: f64,
        base_flight_ms: f64,
        phys_dist: f64,
        max_duration_ms: Option<f64>,
    ) -> (f64, f64) {
        let critic = IntegrityCritic::default();
        let mut best_dwell = base_dwell_ms;
        let mut best_flight = base_flight_ms;
        let mut best_report =
            self.eval_with_candidate(&critic, key, base_dwell_ms, base_flight_ms, phys_dist);

        // Before the first full benchmark window exists, keep the generator stochastic but gentle.
        // This removes the exact first-eight-samples plateau without making cold-start output bursty.
        if best_report.insufficient_data {
            let missing = 8usize.saturating_sub(self.recent_flights_ms.len());
            let sigma = 0.022 + missing as f64 * 0.004;
            let shared = self.rng.next_gaussian();
            let dwell_z = 0.84 * shared + 0.543 * self.rng.next_gaussian();
            let flight_z = -0.45 * shared + 0.893 * self.rng.next_gaussian();
            let dwell = self
                .rng
                .soft_reflect(base_dwell_ms * (sigma * dwell_z).exp(), 22.0, 480.0);
            let flight_cap = max_duration_ms
                .map(|limit| (limit - dwell).max(85.0))
                .unwrap_or(2800.0)
                .max(85.0);
            let flight =
                self.rng
                    .soft_reflect(base_flight_ms * (sigma * flight_z).exp(), 85.0, flight_cap);
            return (dwell, flight);
        }

        let pressure = smooth_pressure(best_report.min_margin);
        let flight_cap = max_duration_ms
            .map(|l| (l - 25.0).max(85.0))
            .unwrap_or(2800.0)
            .max(85.0);

        for _attempt in 0..4 {
            // A log-normal multiplicative perturbation grows smoothly as the margin approaches a
            // danger boundary. The shared factor preserves a mild negative dwell-flight relation.
            let sigma = 0.014 + 0.20 * pressure;
            let shared = self.rng.next_gaussian();
            let dwell_z = 0.84 * shared + 0.543 * self.rng.next_gaussian();
            let flight_z = -0.45 * shared + 0.893 * self.rng.next_gaussian();
            let mut cand_dwell =
                self.rng
                    .soft_reflect(best_dwell * (sigma * dwell_z).exp(), 22.0, 480.0);
            let mut cand_flight =
                self.rng
                    .soft_reflect(best_flight * (sigma * flight_z).exp(), 85.0, flight_cap);

            // Continuous directional nudges keep the candidate away from the active benchmark
            // boundary without introducing a discrete pause branch.
            let low_skew_pressure = ((0.30 - best_report.b1_log_skewness) / 0.30).clamp(0.0, 1.0);
            let high_skew_pressure = ((best_report.b1_log_skewness - 1.85) / 0.50).clamp(0.0, 1.0);
            let skew_nudge = pressure * (0.10 * low_skew_pressure - 0.08 * high_skew_pressure);
            cand_flight *= skew_nudge.exp();

            let skew_tail_mix = pressure * low_skew_pressure * 0.50;
            let skew_tail_target = best_flight * (1.55 + 0.85 * self.rng.next_unit());
            cand_flight = cand_flight * (1.0 - skew_tail_mix)
                + skew_tail_target.min(flight_cap).max(85.0) * skew_tail_mix;

            let variance_pressure = ((0.14 - best_report.b2_cv) / 0.14).clamp(0.0, 1.0);
            let spread_target =
                180.0 + self.rng.next_unit() * (flight_cap.min(980.0) - 180.0).max(0.0);
            let spread_mix = pressure * variance_pressure * 0.18;
            cand_flight = (cand_flight * (1.0 - spread_mix) + spread_target * spread_mix).max(85.0);

            let entropy_pressure =
                ((2.35 - best_report.b4_interval_entropy_bits) / 0.85).clamp(0.0, 1.0);
            let entropy_target = self.rng.next_lognormal(420.0, 260.0);
            let entropy_mix = pressure * entropy_pressure * 0.48;
            cand_flight = cand_flight * (1.0 - entropy_mix)
                + entropy_target.min(flight_cap).max(85.0) * entropy_mix;

            let lag_low_pressure = ((0.12 - best_report.b3_lag1_acf) / 0.17).clamp(0.0, 1.0);
            let lag_target = self
                .recent_flights_ms
                .back()
                .copied()
                .unwrap_or(best_flight);
            let lag_mix = pressure * lag_low_pressure * 0.24;
            cand_flight = cand_flight * (1.0 - lag_mix) + lag_target * lag_mix;

            let periodic_pressure = ((best_report.b3_max_periodic_acf - 0.45) / 0.35)
                .max((best_report.b3_spectral_peak_power - 0.25) / 0.35)
                .clamp(0.0, 1.0);
            let anti_periodic_sigma = pressure * periodic_pressure * 0.20;
            cand_flight *= (anti_periodic_sigma * self.rng.next_gaussian()).exp();

            if let Some(rho) = best_report.b5_distance_spearman {
                let distance_pressure = ((0.28 - rho) / 0.43).clamp(0.0, 1.0);
                let mean_d = self.recent_distances.iter().sum::<f64>()
                    / self.recent_distances.len().max(1) as f64;
                let distance_target = best_flight * (1.0 + (phys_dist - mean_d) * 0.14);
                let distance_mix = pressure * distance_pressure * 0.30;
                cand_flight =
                    cand_flight * (1.0 - distance_mix) + distance_target.max(85.0) * distance_mix;
            }

            // If the observed coupling is too weak or positive, increase the opposite-sign shared
            // perturbation continuously. If it is too negative, reduce that correction.
            if let Some(corr) = best_report.b5_dwell_flight_corr {
                let coupling_pressure = if corr > -0.05 {
                    ((corr + 0.05) / 0.35).clamp(0.0, 1.0)
                } else if corr < -0.50 {
                    ((-0.50 - corr) / 0.35).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let coupling_direction = if corr > -0.05 { 1.0 } else { -1.0 };
                let coupling_nudge = pressure * coupling_pressure * 0.20 * coupling_direction;
                cand_dwell *= coupling_nudge.exp();
                cand_flight *= (-coupling_nudge).exp();
            }

            cand_dwell = self.rng.soft_reflect(cand_dwell, 22.0, 480.0);
            cand_flight = self.rng.soft_reflect(cand_flight, 85.0, flight_cap);

            let cand_report =
                self.eval_with_candidate(&critic, key, cand_dwell, cand_flight, phys_dist);
            if cand_report.min_margin > best_report.min_margin {
                best_dwell = cand_dwell;
                best_flight = cand_flight;
                best_report = cand_report;
            }
        }

        (best_dwell, best_flight)
    }

    /// Adds natural log-normal jitter to rule scheduling waits while never violating `min_interval_s`.
    pub fn sample_rule_jitter_seconds(&mut self, target_wait_s: f64, min_interval_s: f64) -> f64 {
        let base = target_wait_s.max(min_interval_s).max(0.08);
        let jittered = self.rng.next_lognormal(base * 1.04, base * 0.14);
        jittered.max(min_interval_s.max(0.08))
    }

    fn eval_with_candidate(
        &self,
        critic: &IntegrityCritic,
        key: &str,
        dwell_ms: f64,
        flight_ms: f64,
        phys_dist: f64,
    ) -> crate::integrity::BenchmarkReport {
        let mut intervals: Vec<f64> = self.recent_flights_ms.iter().map(|f| f / 1000.0).collect();
        intervals.push(flight_ms / 1000.0);

        let mut dwells: Vec<f64> = self.recent_dwells_ms.iter().copied().collect();
        dwells.push(dwell_ms);

        let mut distances: Vec<f64> = self.recent_distances.iter().copied().collect();
        distances.push(phys_dist);

        let mut actions: Vec<String> = self.recent_keys.iter().cloned().collect();
        actions.push(key.to_string());

        critic.analyze_benchmarks(&IntegrityTelemetry {
            intervals,
            actions,
            dwells_ms: dwells,
            key_distances: distances,
            ..Default::default()
        })
    }

    fn push_history(&mut self, key: String, dwell_ms: f64, flight_ms: f64, phys_dist: f64) {
        if self.recent_flights_ms.len() >= MOTOR_HISTORY_CAP {
            self.recent_flights_ms.pop_front();
            self.recent_dwells_ms.pop_front();
            self.recent_distances.pop_front();
            self.recent_keys.pop_front();
        }
        self.recent_flights_ms.push_back(flight_ms);
        self.recent_dwells_ms.push_back(dwell_ms);
        self.recent_distances.push_back(phys_dist);
        self.recent_keys.push_back(key);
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

    /// Generates a Flash & Hogan minimum-jerk curved pointer trajectory whose integer steps
    /// sum identically to `(target_dx, target_dy)` with zero cumulative drift.
    pub fn generate_mouse_trajectory(
        &mut self,
        target_dx: i32,
        target_dy: i32,
        duration_ms: u32,
    ) -> Vec<PointerStep> {
        if target_dx == 0 && target_dy == 0 {
            return Vec::new();
        }
        let dist = ((target_dx as f64).powi(2) + (target_dy as f64).powi(2)).sqrt();
        let clamped_duration = duration_ms.clamp(60, 1800) as f64;
        let step_count = ((clamped_duration / 8.0).round() as usize).clamp(8, 120);

        // Perpendicular quadratic Bezier control point for natural human arc curvature.
        let arc_sign = if self.rng.next_unit() < 0.5 {
            1.0
        } else {
            -1.0
        };
        let arc_magnitude = dist * (0.06 + 0.08 * self.rng.next_unit()) * arc_sign;
        let nx = -(target_dy as f64) / dist;
        let ny = (target_dx as f64) / dist;
        let cx = (target_dx as f64) * 0.5 + nx * arc_magnitude;
        let cy = (target_dy as f64) * 0.5 + ny * arc_magnitude;

        let mut steps = Vec::with_capacity(step_count);
        let mut prev_x = 0i32;
        let mut prev_y = 0i32;
        let base_dt = clamped_duration / step_count as f64;

        for i in 1..=step_count {
            let tau = i as f64 / step_count as f64;
            // Minimum-jerk progress s(tau) = 10*t^3 - 15*t^4 + 6*t^5
            let s = tau.powi(3) * (10.0 - 15.0 * tau + 6.0 * tau * tau);
            let omt = 1.0 - s;
            let mut x = 2.0 * omt * s * cx + s * s * (target_dx as f64);
            let mut y = 2.0 * omt * s * cy + s * s * (target_dy as f64);

            // Subtle micro-tremor on interior steps only; endpoint stays exact.
            if i < step_count {
                x += self.rng.next_gaussian() * 0.35;
                y += self.rng.next_gaussian() * 0.35;
            }

            let cur_x = if i == step_count {
                target_dx
            } else {
                x.round() as i32
            };
            let cur_y = if i == step_count {
                target_dy
            } else {
                y.round() as i32
            };
            let dt_ms = (base_dt * (0.9 + 0.2 * self.rng.next_unit()))
                .round()
                .max(4.0) as u32;
            steps.push(PointerStep {
                dx: cur_x - prev_x,
                dy: cur_y - prev_y,
                dt_ms,
            });
            prev_x = cur_x;
            prev_y = cur_y;
        }
        steps
    }
}

fn smooth_pressure(min_margin: f64) -> f64 {
    // The 0.28 reference is only a scale for a smoothstep curve; it is not a branch threshold.
    let x = ((0.28 - min_margin) / 0.28).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn mean_and_std(values: &[f64]) -> (f64, f64) {
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let var = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
    (mean, var.sqrt())
}

fn qwerty_coords(key: &str) -> Option<(f64, f64)> {
    match key.to_ascii_lowercase().as_str() {
        "q" => Some((0.0, 1.0)),
        "w" => Some((1.0, 1.0)),
        "e" => Some((2.0, 1.0)),
        "r" => Some((3.0, 1.0)),
        "t" => Some((4.0, 1.0)),
        "a" => Some((0.25, 2.0)),
        "s" => Some((1.25, 2.0)),
        "d" => Some((2.25, 2.0)),
        "f" => Some((3.25, 2.0)),
        "g" => Some((4.25, 2.0)),
        "x" => Some((1.75, 3.0)),
        "space" => Some((4.5, 4.0)),
        "up" => Some((14.0, 3.0)),
        "left" => Some((13.0, 4.0)),
        "down" => Some((14.0, 4.0)),
        "right" => Some((15.0, 4.0)),
        _ => None,
    }
}

pub fn qwerty_distance(prev: &str, next: &str) -> f64 {
    if prev.eq_ignore_ascii_case(next) {
        return 0.0;
    }
    match (qwerty_coords(prev), qwerty_coords(next)) {
        (Some((x1, y1)), Some((x2, y2))) => ((x2 - x1).powi(2) + (y2 - y1).powi(2)).sqrt(),
        _ => 2.5,
    }
}

fn qwerty_distance_factor(prev: &str, next: &str) -> f64 {
    if prev.eq_ignore_ascii_case(next) {
        return 0.88;
    }
    match (qwerty_coords(prev), qwerty_coords(next)) {
        (Some((x1, y1)), Some((x2, y2))) => {
            let dist = ((x2 - x1).powi(2) + (y2 - y1).powi(2)).sqrt();
            // Fitts-like logarithmic scaling with physical key distance
            (0.88 + 0.20 * (1.0 + dist).ln()).clamp(0.82, 1.60)
        }
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrity::{IntegrityCritic, IntegrityTelemetry};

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
        assert!(
            breach_count <= 2,
            "too many benchmark boundary breaches across 200 samples: {breach_count}; details={breach_details:?}"
        );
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
        let mut rng = Rng::new(777);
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

        assert!(motor_rep.human_likeness_score() > uni_rep.human_likeness_score());
        assert!(motor_rep.human_likeness_score() > fixed_rep.human_likeness_score());
        assert!(motor_rep.all_human_band);
    }
}
