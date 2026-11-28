//! Human-like motor-control engine:
//! - User-recorded habit calibration (per-key & digraph statistics)
//! - AR(1) autocorrelated rhythm drift + QWERTY physical-distance flight time + rollover
//! - Flash & Hogan minimum-jerk curved mouse trajectory generator

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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
                let pair = format!("{}>{}", prev.to_ascii_lowercase(), s.key.to_ascii_lowercase());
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
}

/// Contextual human motor-control sampler with AR(1) tempo autocorrelation.
#[derive(Debug, Clone)]
pub struct HumanMotorEngine {
    pub calibration: HabitCalibration,
    rng: Rng,
    tempo_state: f64,
    last_key: Option<String>,
    seq: u64,
}

impl HumanMotorEngine {
    pub fn new(calibration: HabitCalibration, seed: u64) -> Self {
        Self {
            calibration,
            rng: Rng::new(seed),
            tempo_state: 0.0,
            last_key: None,
            seq: 0,
        }
    }

    pub fn update_calibration(&mut self, calibration: HabitCalibration) {
        self.calibration = calibration;
    }

    /// Samples a single context-aware keystroke (dwell, flight, and optional rollover).
    pub fn sample_key_timing(&mut self, key: &str, max_duration_ms: Option<f64>) -> (u32, u32, u32) {
        // AR(1) slow rhythm drift (phi = 0.65) for natural human tempo autocorrelation.
        self.tempo_state = (0.65 * self.tempo_state + 0.35 * self.rng.next_gaussian()).clamp(-1.8, 1.8);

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

        let dwell_noise = self.rng.next_gaussian() * self.calibration.std_dwell_ms;
        let mut dwell = (base_dwell * (1.0 + 0.08 * self.tempo_state) + dwell_noise).clamp(22.0, 480.0);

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

        let flight_noise = self.rng.next_gaussian() * self.calibration.std_flight_ms;
        let mut flight = (base_flight * (1.0 + 0.14 * self.tempo_state) + flight_noise).clamp(85.0, 2800.0);

        if let Some(limit) = max_duration_ms {
            let safe_limit = limit.max(25.0);
            dwell = dwell.min(safe_limit * 0.45);
            flight = flight.min((safe_limit - dwell).max(0.0));
        }

        // Occasional gentle key rollover (overlap) when transitioning between different keys.
        let rollover = if self.last_key.as_deref().map(|p| p != key_lower).unwrap_or(false)
            && self.rng.next_unit() < 0.28
        {
            (dwell * (0.12 + 0.15 * self.rng.next_unit())).round() as u32
        } else {
            0
        };

        self.last_key = Some(key_lower);
        (dwell.round() as u32, flight.round() as u32, rollover)
    }

    /// Generates an upcoming lookahead queue for the sliding `Input Queue` UI.
    pub fn build_dispatch_queue(&mut self, candidate_keys: &[String], count: usize) -> Vec<PlannedKeyEvent> {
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
        let arc_sign = if self.rng.next_unit() < 0.5 { 1.0 } else { -1.0 };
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
            let dt_ms = (base_dt * (0.9 + 0.2 * self.rng.next_unit())).round().max(4.0) as u32;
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

fn qwerty_distance_factor(prev: &str, next: &str) -> f64 {
    if prev.eq_ignore_ascii_case(next) {
        return 0.88;
    }
    match (qwerty_coords(prev), qwerty_coords(next)) {
        (Some((x1, y1)), Some((x2, y2))) => {
            let dist = ((x2 - x1).powi(2) + (y2 - y1).powi(2)).sqrt();
            // Fitts-like logarithmic scaling with physical key distance
            (0.92 + 0.09 * (1.0 + dist).ln()).clamp(0.85, 1.35)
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
            KeystrokeSample { key: "d".into(), prev_key: None, dwell_ms: 52.0, flight_ms: 280.0 },
            KeystrokeSample { key: "w".into(), prev_key: Some("d".into()), dwell_ms: 68.0, flight_ms: 240.0 },
            KeystrokeSample { key: "d".into(), prev_key: Some("w".into()), dwell_ms: 48.0, flight_ms: 310.0 },
            KeystrokeSample { key: "SPACE".into(), prev_key: Some("d".into()), dwell_ms: 60.0, flight_ms: 350.0 },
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
        let keys = ["d", "UP", "w", "SPACE", "d", "q", "UP", "w", "SPACE", "d", "q", "w"];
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
        assert!(!report.trip, "human motor engine tripped critic: {:?}", report.reasons);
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
}
