//! Behavioral-integrity diagnostics and fail-closed circuit breaker.
//! Direct Rust port of `adaptive_runner/integrity_critic.py`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const B1_LOG_NORMALITY_Z_LIMIT: f64 = 1.50;
const B2_SIGMA_FLIGHT_MIN_MS: f64 = 8.0;
const B2_SIGMA_FLIGHT_MAX_MS: f64 = 450.0;
const B2_SIGMA_FLIGHT_SAFE_RANGE_MS: f64 = 40.0;
const B2_SIGMA_DWELL_MIN_MS: f64 = 5.0;
const B2_SIGMA_DWELL_SAFE_RANGE_MS: f64 = 12.0;
const B2_CV_MIN: f64 = 0.08;
const B2_CV_MAX: f64 = 0.85;
const B2_CV_SAFE_RANGE: f64 = 0.25;
const B2_DWELL_MIN_MS: f64 = 20.0;
const B2_DWELL_SAFE_RANGE_MS: f64 = 20.0;
const B3_PERIODIC_ACF_LIMIT: f64 = 0.55;
const B3_SPECTRAL_PEAK_LIMIT: f64 = 0.45;
const B4_INTERVAL_ENTROPY_MIN: f64 = 2.0;
const B4_INTERVAL_ENTROPY_MAX: f64 = 4.0;
const B4_ACTION_ENTROPY_MIN: f64 = 0.30;
const B5_DWELL_FLIGHT_CORR_MIN: f64 = -0.50;
const B5_DWELL_FLIGHT_CORR_MAX: f64 = -0.05;
const FIXED_INTERVAL_BIN_COUNT: usize = 16;
const FIXED_INTERVAL_MIN_MS: f64 = 40.0;
const FIXED_INTERVAL_MAX_MS: f64 = 2500.0;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IntegrityTelemetry {
    pub intervals: Vec<f64>,
    pub actions: Vec<String>,
    pub feeder_statuses: Vec<String>,
    pub lock_jitter: Vec<f64>,
    pub step_jitter: Vec<f64>,
    pub model_values: Vec<f64>,
    #[serde(default)]
    pub dwells_ms: Vec<f64>,
    #[serde(default)]
    pub key_distances: Vec<f64>,
}

/// Multi-benchmark keystroke dynamics evaluation report (B1-B5).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkReport {
    pub sample_count: usize,
    /// True when the interval window is too short for the configured benchmark minimum.
    #[serde(default)]
    pub insufficient_data: bool,
    /// B1: Raw-flight skewness, retained as a supplementary positive-skew signal.
    pub b1_log_skewness: f64,
    /// B1: Skewness after taking ln(flight_ms); a fitted log-normal sample should be close to 0.
    #[serde(default)]
    pub b1_log_space_skewness: f64,
    /// B1: Lilliefors-style normal-fit statistic: sqrt(N) * KS distance in log space.
    /// Lower values indicate a closer log-normal fit.
    #[serde(default)]
    pub b1_log_normality_z: f64,
    /// B2: Flight standard deviation (ms).
    pub b2_sigma_flight_ms: f64,
    /// B2: Dwell standard deviation (ms).
    pub b2_sigma_dwell_ms: f64,
    /// B2: Minimum observed dwell time (ms).
    #[serde(default)]
    pub b2_min_dwell_ms: f64,
    /// B2: Coefficient of variation of intervals.
    pub b2_cv: f64,
    /// B3: Lag-1 autocorrelation of intervals; human band [0.05, 0.45].
    pub b3_lag1_acf: f64,
    /// B3: Maximum absolute autocorrelation for lag >= 2.
    pub b3_max_periodic_acf: f64,
    /// B3: Maximum normalized non-DC DFT power across the interval series.
    #[serde(default)]
    pub b3_spectral_peak_power: f64,
    /// B4: Shannon entropy (bits) of fixed-log-binned intervals; range [0, log2(16)].
    pub b4_interval_entropy_bits: f64,
    /// B4: Shannon entropy (nats) of action sequence.
    pub b4_action_entropy: f64,
    /// B5: Spearman rank correlation between QWERTY distance and flight time; human >= 0.15.
    pub b5_distance_spearman: Option<f64>,
    /// B5: Pearson correlation between dwell and flight time.
    pub b5_dwell_flight_corr: Option<f64>,
    /// Minimum normalized safety margin across active benchmarks (< 0.15 = near threshold, < 0 = breach).
    pub min_margin: f64,
    pub danger_flags: Vec<String>,
    pub all_human_band: bool,
}

impl BenchmarkReport {
    /// Computes an aggregate 0.0..=100.0 human-likeness score from B1-B5 margins.
    /// Each available benchmark contributes equally; breaches (`margin < 0`) incur penalties.
    pub fn human_likeness_score(&self) -> f64 {
        if self.insufficient_data {
            return 0.0;
        }

        let mut sub_scores = Vec::new();

        // B1: combine the positive raw-skew signal with an actual log-space fit.
        let b1_shape = if (0.15..=2.0).contains(&self.b1_log_skewness) {
            let dist_from_ideal = (self.b1_log_skewness - 0.95).abs();
            (100.0 - dist_from_ideal * 35.0).clamp(55.0, 100.0)
        } else {
            (40.0 - (self.b1_log_skewness - 0.95).abs() * 25.0).clamp(0.0, 40.0)
        };
        let b1_fit = ((B1_LOG_NORMALITY_Z_LIMIT - self.b1_log_normality_z)
            / B1_LOG_NORMALITY_Z_LIMIT
            * 100.0)
            .clamp(0.0, 100.0);
        sub_scores.push((b1_shape + b1_fit) * 0.5);

        // B2: floors and ceilings both matter. Excessive variance is not human evidence.
        let b2_sf_low = ((self.b2_sigma_flight_ms - B2_SIGMA_FLIGHT_MIN_MS)
            / B2_SIGMA_FLIGHT_SAFE_RANGE_MS)
            .clamp(0.0, 1.0);
        let b2_sf_high = ((B2_SIGMA_FLIGHT_MAX_MS - self.b2_sigma_flight_ms)
            / B2_SIGMA_FLIGHT_MAX_MS)
            .clamp(0.0, 1.0);
        let b2_cv_low = ((self.b2_cv - B2_CV_MIN) / B2_CV_SAFE_RANGE).clamp(0.0, 1.0);
        let b2_cv_high = ((B2_CV_MAX - self.b2_cv) / B2_CV_MAX).clamp(0.0, 1.0);
        let b2_sd = ((self.b2_sigma_dwell_ms - B2_SIGMA_DWELL_MIN_MS)
            / B2_SIGMA_DWELL_SAFE_RANGE_MS)
            .clamp(0.0, 1.0);
        let b2_dwell_min =
            ((self.b2_min_dwell_ms - B2_DWELL_MIN_MS) / B2_DWELL_SAFE_RANGE_MS).clamp(0.0, 1.0);
        sub_scores.push(
            ((b2_sf_low + b2_sf_high + b2_cv_low + b2_cv_high + b2_sd + b2_dwell_min) / 6.0)
                * 100.0,
        );

        // B3: lag-1 ACF, long-lag ACF, and spectral concentration.
        let b3_r1 = if (0.05..=0.45).contains(&self.b3_lag1_acf) {
            (100.0 - (self.b3_lag1_acf - 0.25).abs() * 120.0).clamp(0.0, 100.0)
        } else {
            (35.0 - (self.b3_lag1_acf - 0.25).abs() * 80.0).clamp(0.0, 35.0)
        };
        let b3_per = ((B3_PERIODIC_ACF_LIMIT - self.b3_max_periodic_acf) / B3_PERIODIC_ACF_LIMIT)
            .clamp(0.0, 1.0)
            * 100.0;
        let b3_spectral = ((B3_SPECTRAL_PEAK_LIMIT - self.b3_spectral_peak_power)
            / B3_SPECTRAL_PEAK_LIMIT)
            .clamp(0.0, 1.0)
            * 100.0;
        sub_scores.push(0.4 * b3_r1 + 0.3 * b3_per + 0.3 * b3_spectral);

        // B4: the fixed 16-bin histogram cannot exceed 4 bits.
        let b4_interval = if (B4_INTERVAL_ENTROPY_MIN..=B4_INTERVAL_ENTROPY_MAX)
            .contains(&self.b4_interval_entropy_bits)
        {
            (100.0
                - (self.b4_interval_entropy_bits - 3.1).abs()
                    * (100.0 / (B4_INTERVAL_ENTROPY_MAX - B4_INTERVAL_ENTROPY_MIN)))
                .clamp(55.0, 100.0)
        } else {
            (40.0
                - (self.b4_interval_entropy_bits - 3.1).abs()
                    * (100.0 / (B4_INTERVAL_ENTROPY_MAX - B4_INTERVAL_ENTROPY_MIN)))
                .clamp(0.0, 40.0)
        };
        let mut b4_score = b4_interval;
        if self.b4_action_entropy > 1.0e-12 {
            let action_score =
                ((self.b4_action_entropy - B4_ACTION_ENTROPY_MIN) / 0.7 * 100.0).clamp(0.0, 100.0);
            b4_score = (b4_score + action_score) * 0.5;
        }
        sub_scores.push(b4_score);

        // B5: distance effect and the mild negative dwell-flight coupling are separate signals.
        let mut b5_scores = Vec::new();
        if let Some(rho) = self.b5_distance_spearman {
            let b5 = if rho >= 0.15 {
                (65.0 + ((rho - 0.15) / 0.55) * 35.0).clamp(65.0, 100.0)
            } else {
                ((rho + 0.2) / 0.35 * 45.0).clamp(0.0, 45.0)
            };
            b5_scores.push(b5);
        }
        if let Some(corr) = self.b5_dwell_flight_corr {
            let lower = ((corr - B5_DWELL_FLIGHT_CORR_MIN) / 0.45).clamp(0.0, 1.0);
            let upper = ((B5_DWELL_FLIGHT_CORR_MAX - corr) / 0.45).clamp(0.0, 1.0);
            b5_scores.push(((lower.min(upper)) * 100.0).clamp(0.0, 100.0));
        }
        if !b5_scores.is_empty() {
            sub_scores.push(b5_scores.iter().sum::<f64>() / b5_scores.len() as f64);
        }

        if sub_scores.is_empty() {
            return 0.0;
        }
        let avg = sub_scores.iter().sum::<f64>() / sub_scores.len() as f64;
        if self.min_margin < 0.0 {
            (avg * 0.65).clamp(0.0, 100.0)
        } else {
            avg.clamp(0.0, 100.0)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrityReport {
    pub periodic_collapse: bool,
    pub fixed_035_artifact: bool,
    pub fixed_interval_fraction: f64,
    pub action_entropy: f64,
    pub entropy_collapse: bool,
    pub missing_stale_rate: f64,
    pub max_lock_step_jitter: f64,
    pub model_divergence: bool,
    pub trip: bool,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct IntegrityCritic {
    pub periodic_tolerance: f64,
    pub minimum_samples: usize,
    pub jitter_limit: f64,
}

impl Default for IntegrityCritic {
    fn default() -> Self {
        Self {
            periodic_tolerance: 0.005,
            minimum_samples: 8,
            jitter_limit: 0.05,
        }
    }
}

impl IntegrityCritic {
    pub fn analyze(&self, telemetry: &IntegrityTelemetry) -> IntegrityReport {
        let intervals: Vec<f64> = telemetry
            .intervals
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .collect();
        let lock_jitter: Vec<f64> = telemetry
            .lock_jitter
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .collect();
        let step_jitter: Vec<f64> = telemetry
            .step_jitter
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .collect();
        let model_non_finite = telemetry.model_values.iter().any(|v| !v.is_finite());
        let model_overflow = telemetry
            .model_values
            .iter()
            .filter(|v| v.is_finite())
            .any(|v| v.abs() > 1.0e6);

        let periodic_fraction = if intervals.is_empty() {
            0.0
        } else {
            let near_035 = intervals
                .iter()
                .filter(|&&v| (v - 0.35).abs() <= self.periodic_tolerance)
                .count();
            near_035 as f64 / intervals.len() as f64
        };

        let periodic_collapse =
            intervals.len() >= self.minimum_samples && coefficient_of_variation(&intervals) <= 0.02;
        let fixed_035_artifact =
            intervals.len() >= self.minimum_samples && periodic_fraction >= 0.9;

        let action_entropy = shannon_entropy(&telemetry.actions);
        let entropy_collapse =
            telemetry.actions.len() >= self.minimum_samples && action_entropy <= 1.0e-12;

        let unavailable = telemetry
            .feeder_statuses
            .iter()
            .filter(|s| {
                matches!(
                    s.to_ascii_uppercase().as_str(),
                    "MISSING" | "STALE" | "INVALID"
                )
            })
            .count();
        let missing_stale_rate = unavailable as f64 / telemetry.feeder_statuses.len().max(1) as f64;

        let max_lock_step_jitter = lock_jitter
            .iter()
            .chain(step_jitter.iter())
            .copied()
            .fold(0.0_f64, f64::max);

        let model_divergence = model_non_finite || model_overflow;

        let mut reasons = Vec::new();
        if fixed_035_artifact || periodic_collapse {
            reasons.push("cadence periodicity collapse".to_string());
        }
        if entropy_collapse {
            reasons.push("action entropy collapse".to_string());
        }
        if missing_stale_rate > 0.2 {
            reasons.push("state feeder unavailable or stale".to_string());
        }
        if max_lock_step_jitter > self.jitter_limit {
            reasons.push("lock or step jitter exceeded limit".to_string());
        }
        if model_divergence {
            reasons.push("model NaN or divergence".to_string());
        }

        IntegrityReport {
            periodic_collapse,
            fixed_035_artifact,
            fixed_interval_fraction: periodic_fraction,
            action_entropy,
            entropy_collapse,
            missing_stale_rate,
            max_lock_step_jitter,
            model_divergence,
            trip: !reasons.is_empty(),
            reasons,
        }
    }

    /// Evaluates B1-B5 keystroke dynamics benchmarks and computes the minimum normalized
    /// distance (`min_margin`) from any detector's threshold boundary.
    pub fn analyze_benchmarks(&self, telemetry: &IntegrityTelemetry) -> BenchmarkReport {
        const MAX_BENCHMARK_WINDOW: usize = 512;
        let raw_intervals = if telemetry.intervals.len() > MAX_BENCHMARK_WINDOW {
            &telemetry.intervals[telemetry.intervals.len() - MAX_BENCHMARK_WINDOW..]
        } else {
            &telemetry.intervals[..]
        };
        let raw_dwells = if telemetry.dwells_ms.len() > MAX_BENCHMARK_WINDOW {
            &telemetry.dwells_ms[telemetry.dwells_ms.len() - MAX_BENCHMARK_WINDOW..]
        } else {
            &telemetry.dwells_ms[..]
        };
        let raw_distances = if telemetry.key_distances.len() > MAX_BENCHMARK_WINDOW {
            &telemetry.key_distances[telemetry.key_distances.len() - MAX_BENCHMARK_WINDOW..]
        } else {
            &telemetry.key_distances[..]
        };
        let intervals: Vec<f64> = raw_intervals
            .iter()
            .copied()
            .filter(|v| v.is_finite() && *v > 0.0)
            .collect();
        let dwells: Vec<f64> = raw_dwells
            .iter()
            .copied()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .collect();

        let n = intervals.len();
        let flights_ms: Vec<f64> = intervals.iter().map(|v| v * 1000.0).collect();

        let b1_log_skewness = raw_skewness(&flights_ms);
        let (b1_log_space_skewness, b1_log_normality_z) = log_normal_fit_metrics(&flights_ms);
        let b2_sigma_flight_ms = std_dev(&flights_ms);
        let b2_sigma_dwell_ms = if dwells.len() >= 2 {
            std_dev(&dwells)
        } else {
            0.0
        };
        let b2_min_dwell_ms = dwells.iter().copied().fold(f64::INFINITY, f64::min);
        let b2_min_dwell_ms = if b2_min_dwell_ms.is_finite() {
            b2_min_dwell_ms
        } else {
            0.0
        };
        let b2_cv = coefficient_of_variation(&intervals);

        let b3_lag1_acf = autocorrelation(&intervals, 1);
        let max_lag = n / 2;
        let mut b3_max_periodic_acf = 0.0_f64;
        for lag in 2..=max_lag {
            b3_max_periodic_acf = b3_max_periodic_acf.max(autocorrelation(&intervals, lag).abs());
        }
        let b3_spectral_peak_power = normalized_spectral_peak_power(&intervals);

        let b4_interval_entropy_bits = binned_entropy_bits(&flights_ms);
        let b4_action_entropy = shannon_entropy(&telemetry.actions);
        let action_distinct = distinct_action_count(&telemetry.actions);

        // Phase 25 (RT-18): Paired tuple filtering prevents NaN/0 entries from shifting indices.
        let b5_distance_spearman = if raw_distances.len() == raw_intervals.len() {
            let paired: Vec<(f64, f64)> = raw_distances
                .iter()
                .zip(raw_intervals.iter())
                .filter_map(|(&dist, &iv)| {
                    if dist.is_finite() && iv.is_finite() && iv > 0.0 {
                        Some((dist, iv * 1000.0))
                    } else {
                        None
                    }
                })
                .collect();
            if paired.len() >= 12 {
                let xs: Vec<f64> = paired.iter().map(|&(d, _)| d).collect();
                let ys: Vec<f64> = paired.iter().map(|&(_, f)| f).collect();
                let mut sorted = xs.clone();
                sorted.sort_by(|a, b| a.total_cmp(b));
                sorted.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
                if sorted.len() >= 3 {
                    Some(spearman_correlation(&xs, &ys))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let b5_dwell_flight_corr = if raw_dwells.len() == raw_intervals.len() {
            let paired: Vec<(f64, f64)> = raw_dwells
                .iter()
                .zip(raw_intervals.iter())
                .filter_map(|(&dw, &iv)| {
                    if dw.is_finite() && dw >= 0.0 && iv.is_finite() && iv > 0.0 {
                        Some((dw, iv * 1000.0))
                    } else {
                        None
                    }
                })
                .collect();
            if paired.len() >= 12 {
                let xs: Vec<f64> = paired.iter().map(|&(d, _)| d).collect();
                let ys: Vec<f64> = paired.iter().map(|&(_, f)| f).collect();
                Some(pearson_correlation(&xs, &ys))
            } else {
                None
            }
        } else {
            None
        };

        let mut danger_flags = Vec::new();
        let mut margins = Vec::new();
        let insufficient_data = n < self.minimum_samples;

        if insufficient_data {
            danger_flags.push(format!(
                "insufficient_data(n={n},required={})",
                self.minimum_samples
            ));
        } else {
            // B1: positive raw skew plus an actual normal fit after ln(flight_ms).
            let m_b1_low = (b1_log_skewness - 0.15) / 0.85;
            let m_b1_high = (2.0 - b1_log_skewness) / 0.85;
            let m_b1_fit =
                (B1_LOG_NORMALITY_Z_LIMIT - b1_log_normality_z) / B1_LOG_NORMALITY_Z_LIMIT;
            let m_b1 = m_b1_low.min(m_b1_high).min(m_b1_fit);
            margins.push(m_b1);
            if m_b1 < 0.15 || b1_log_normality_z > B1_LOG_NORMALITY_Z_LIMIT {
                danger_flags.push(format!(
                    "B1_shape(raw_skew={b1_log_skewness:.2},log_fit_z={b1_log_normality_z:.2})"
                ));
            }

            // B2: variance floor and ceiling, plus a strict dwell minimum.
            let mut b2_margins = vec![
                (b2_sigma_flight_ms - B2_SIGMA_FLIGHT_MIN_MS) / B2_SIGMA_FLIGHT_SAFE_RANGE_MS,
                (B2_SIGMA_FLIGHT_MAX_MS - b2_sigma_flight_ms) / B2_SIGMA_FLIGHT_MAX_MS,
                (b2_cv - B2_CV_MIN) / B2_CV_SAFE_RANGE,
                (B2_CV_MAX - b2_cv) / B2_CV_MAX,
            ];
            if dwells.len() >= self.minimum_samples {
                b2_margins.push(
                    (b2_sigma_dwell_ms - B2_SIGMA_DWELL_MIN_MS) / B2_SIGMA_DWELL_SAFE_RANGE_MS,
                );
                b2_margins.push(
                    (b2_min_dwell_ms - B2_DWELL_MIN_MS - f64::EPSILON) / B2_DWELL_SAFE_RANGE_MS,
                );
            }
            let m_b2 = b2_margins.into_iter().fold(f64::INFINITY, f64::min);
            margins.push(m_b2);
            if m_b2 < 0.15
                || b2_cv > B2_CV_MAX
                || b2_sigma_flight_ms > B2_SIGMA_FLIGHT_MAX_MS
                || (dwells.len() >= self.minimum_samples && b2_min_dwell_ms <= B2_DWELL_MIN_MS)
            {
                danger_flags.push(format!(
                    "B2_variance(sf={b2_sigma_flight_ms:.1},cv={b2_cv:.3},sd={b2_sigma_dwell_ms:.1},min_dwell={b2_min_dwell_ms:.1})"
                ));
            }

            // B3: lag-1 ACF, all available long-lag ACFs, and a normalized DFT peak.
            if n >= 10 {
                let m_b3_low = (b3_lag1_acf - 0.05) / 0.20;
                let m_b3_high = (0.45 - b3_lag1_acf) / 0.20;
                let m_b3_per =
                    (B3_PERIODIC_ACF_LIMIT - b3_max_periodic_acf) / B3_PERIODIC_ACF_LIMIT;
                let m_b3_spectral =
                    (B3_SPECTRAL_PEAK_LIMIT - b3_spectral_peak_power) / B3_SPECTRAL_PEAK_LIMIT;
                let m_b3 = m_b3_low.min(m_b3_high).min(m_b3_per).min(m_b3_spectral);
                margins.push(m_b3);
                if m_b3 < 0.15 {
                    danger_flags.push(format!(
                        "B3_periodicity(r1={b3_lag1_acf:.2},per={b3_max_periodic_acf:.2},spec={b3_spectral_peak_power:.2})"
                    ));
                }
            }

            // B4: fixed logarithmic interval bins, whose mathematical upper bound is 4 bits.
            if n >= 10 {
                let m_b4_low = (b4_interval_entropy_bits - B4_INTERVAL_ENTROPY_MIN) / 1.0;
                let m_b4_high = (B4_INTERVAL_ENTROPY_MAX - b4_interval_entropy_bits) / 1.0;
                let m_b4 = m_b4_low.min(m_b4_high);
                margins.push(m_b4);
                if m_b4 < 0.15 {
                    danger_flags.push(format!("B4_entropy({b4_interval_entropy_bits:.2}bits)"));
                }
            }

            if action_distinct >= 2 && telemetry.actions.len() >= self.minimum_samples {
                let m_b4_action = (b4_action_entropy - B4_ACTION_ENTROPY_MIN) / 0.7;
                margins.push(m_b4_action);
                if m_b4_action < 0.15 {
                    danger_flags.push(format!(
                        "B4_action_entropy({b4_action_entropy:.3}nats,keys={action_distinct})"
                    ));
                }
            }

            // B5: distance Spearman >= 0.15 when available.
            if let Some(rho) = b5_distance_spearman {
                let m_b5 = (rho - 0.15) / 0.45;
                margins.push(m_b5);
                if m_b5 < 0.15 {
                    danger_flags.push(format!("B5_distance_rho({rho:.2})"));
                }
            }

            // B5: dwell-flight correlation must remain mildly negative.
            if let Some(corr) = b5_dwell_flight_corr {
                let m_b5_low = (corr - B5_DWELL_FLIGHT_CORR_MIN) / 0.45;
                let m_b5_high = (B5_DWELL_FLIGHT_CORR_MAX - corr) / 0.45;
                let m_b5 = m_b5_low.min(m_b5_high);
                margins.push(m_b5);
                if m_b5 < 0.15 {
                    danger_flags.push(format!("B5_dwell_flight_corr({corr:.2})"));
                }
            }
        }

        let min_margin = if insufficient_data {
            -1.0
        } else {
            margins.into_iter().fold(1.0_f64, f64::min)
        };
        let all_human_band = !insufficient_data && min_margin >= 0.0;

        BenchmarkReport {
            sample_count: n,
            insufficient_data,
            b1_log_skewness,
            b1_log_space_skewness,
            b1_log_normality_z,
            b2_sigma_flight_ms,
            b2_sigma_dwell_ms,
            b2_min_dwell_ms,
            b2_cv,
            b3_lag1_acf,
            b3_max_periodic_acf,
            b3_spectral_peak_power,
            b4_interval_entropy_bits,
            b4_action_entropy,
            b5_distance_spearman,
            b5_dwell_flight_corr,
            min_margin,
            danger_flags,
            all_human_band,
        }
    }
}

#[derive(Debug, Default)]
struct BreakerInner {
    tripped: bool,
    reason: String,
}

/// One-way fail-closed trip state requiring explicit operator reset.
#[derive(Clone, Debug, Default)]
pub struct CircuitBreaker {
    inner: Arc<Mutex<BreakerInner>>,
}

impl CircuitBreaker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_tripped(&self) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).tripped
    }

    pub fn reason(&self) -> String {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reason
            .clone()
    }

    pub fn margin(&self) -> f64 {
        if self.is_tripped() {
            0.0
        } else {
            1.0
        }
    }

    pub fn trip(&self, reason: impl Into<String>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.tripped = true;
        guard.reason = reason.into();
    }

    pub fn reset(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.tripped = false;
        guard.reason.clear();
    }
}

fn coefficient_of_variation(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 1.0;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    if mean == 0.0 {
        return if values.iter().all(|&v| v == 0.0) {
            0.0
        } else {
            1.0
        };
    }
    let variance = values.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
    variance.sqrt() / mean.abs()
}

fn shannon_entropy(actions: &[String]) -> f64 {
    if actions.len() < 2 {
        return 0.0;
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for action in actions {
        *counts.entry(action.as_str()).or_insert(0) += 1;
    }
    let total = actions.len() as f64;
    counts
        .values()
        .map(|&count| {
            let p = count as f64 / total;
            -p * p.ln()
        })
        .sum()
}

fn std_dev(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let var = values.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
    var.sqrt()
}

/// Computes population skewness of positive flight times. This is retained as a supplementary
/// positive-skew signal; log-normality itself is checked by `log_normal_fit_metrics`.
fn raw_skewness(values: &[f64]) -> f64 {
    if values.len() < 3 {
        return 0.0;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let sd = std_dev(values);
    if sd <= 1e-9 {
        return 0.0;
    }
    let n = values.len() as f64;
    values
        .iter()
        .map(|&v| ((v - mean) / sd).powi(3))
        .sum::<f64>()
        / n
}

/// Returns `(skewness(ln(x)), sqrt(n) * KS(ln(x), fitted Normal))`.
///
/// The fitted mean and standard deviation are estimated from the same sample, so the statistic is
/// intentionally described as Lilliefors-style rather than as a textbook fixed-parameter KS test.
fn log_normal_fit_metrics(values: &[f64]) -> (f64, f64) {
    if values.len() < 4 || values.iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return (0.0, 0.0);
    }
    let logs: Vec<f64> = values.iter().map(|v| v.ln()).collect();
    let log_skewness = raw_skewness(&logs);
    let mean = logs.iter().sum::<f64>() / logs.len() as f64;
    let sd = std_dev(&logs);
    if sd <= 1.0e-9 {
        return (log_skewness, 10.0);
    }

    let mut sorted = logs;
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n = sorted.len() as f64;
    let mut ks = 0.0_f64;
    for (idx, value) in sorted.iter().enumerate() {
        let cdf = standard_normal_cdf((*value - mean) / sd);
        let upper = (idx as f64 + 1.0) / n - cdf;
        let lower = cdf - idx as f64 / n;
        ks = ks.max(upper.max(lower));
    }
    (log_skewness, (ks * n.sqrt()).max(0.0))
}

fn standard_normal_cdf(z: f64) -> f64 {
    // Abramowitz-Stegun 7.1.26 approximation; max error is below 7.5e-8.
    let sign = if z < 0.0 { -1.0 } else { 1.0 };
    let x = z.abs() / 2.0_f64.sqrt();
    let t = 1.0 / (1.0 + 0.3275911 * x);
    let a1 = 0.254829592;
    let a2 = -0.284496736;
    let a3 = 1.421413741;
    let a4 = -1.453152027;
    let a5 = 1.061405429;
    let erf = 1.0 - (((((a5 * t + a4) * t) + a3) * t + a2) * t + a1) * t * (-x * x).exp();
    0.5 * (1.0 + sign * erf)
}

fn autocorrelation(values: &[f64], lag: usize) -> f64 {
    if values.len() <= lag + 1 {
        return 0.0;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let denom: f64 = values.iter().map(|&v| (v - mean).powi(2)).sum();
    if denom <= 1e-12 {
        return 1.0; // constant series has perfect self-correlation
    }
    let mut num = 0.0;
    for i in 0..(values.len() - lag) {
        num += (values[i] - mean) * (values[i + lag] - mean);
    }
    (num / denom).clamp(-1.0, 1.0)
}

fn normalized_spectral_peak_power(values: &[f64]) -> f64 {
    if values.len() < 8 {
        return 0.0;
    }
    let n = values.len();
    let mean = values.iter().sum::<f64>() / n as f64;
    let centered: Vec<f64> = values.iter().map(|v| *v - mean).collect();
    let total_variance = centered.iter().map(|v| v * v).sum::<f64>();
    if total_variance <= 1.0e-12 {
        return 1.0;
    }

    let max_k = n / 2;
    let mut peak = 0.0_f64;
    let mut total_power = 0.0_f64;
    for k in 1..=max_k {
        let mut real = 0.0;
        let mut imag = 0.0;
        for (i, value) in centered.iter().enumerate() {
            let angle = 2.0 * std::f64::consts::PI * k as f64 * i as f64 / n as f64;
            real += value * angle.cos();
            imag -= value * angle.sin();
        }
        let power = real * real + imag * imag;
        total_power += power;
        peak = peak.max(power);
    }
    if total_power <= 1.0e-12 {
        0.0
    } else {
        (peak / total_power).clamp(0.0, 1.0)
    }
}

fn binned_entropy_bits(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let ratio = (FIXED_INTERVAL_MAX_MS / FIXED_INTERVAL_MIN_MS).ln();
    let mut bins = vec![0usize; FIXED_INTERVAL_BIN_COUNT];
    for &value in values {
        let idx = if value <= FIXED_INTERVAL_MIN_MS {
            0
        } else if value >= FIXED_INTERVAL_MAX_MS {
            FIXED_INTERVAL_BIN_COUNT - 1
        } else {
            let fraction = ((value / FIXED_INTERVAL_MIN_MS).ln() / ratio).clamp(0.0, 1.0);
            (fraction * FIXED_INTERVAL_BIN_COUNT as f64).floor() as usize
        };
        bins[idx.min(FIXED_INTERVAL_BIN_COUNT - 1)] += 1;
    }
    let n = values.len() as f64;
    bins.into_iter()
        .filter(|&c| c > 0)
        .map(|c| {
            let p = c as f64 / n;
            -p * p.log2()
        })
        .sum()
}

fn distinct_action_count(actions: &[String]) -> usize {
    let mut counts: HashMap<&str, ()> = HashMap::new();
    for action in actions {
        counts.entry(action.as_str()).or_insert(());
    }
    counts.len()
}

fn average_ranks(values: &[f64]) -> Vec<f64> {
    let mut indexed: Vec<(usize, f64)> = values.iter().copied().enumerate().collect();
    indexed.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut ranks = vec![0.0; values.len()];
    let mut i = 0;
    while i < indexed.len() {
        let mut j = i + 1;
        while j < indexed.len() && (indexed[j].1 - indexed[i].1).abs() < 1e-9 {
            j += 1;
        }
        let avg_rank = (i + j - 1) as f64 / 2.0 + 1.0;
        for k in i..j {
            ranks[indexed[k].0] = avg_rank;
        }
        i = j;
    }
    ranks
}

fn pearson_correlation(xs: &[f64], ys: &[f64]) -> f64 {
    if xs.len() != ys.len() || xs.len() < 2 {
        return 0.0;
    }
    let mx = xs.iter().sum::<f64>() / xs.len() as f64;
    let my = ys.iter().sum::<f64>() / ys.len() as f64;
    let mut num = 0.0;
    let mut dx2 = 0.0;
    let mut dy2 = 0.0;
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let dx = x - mx;
        let dy = y - my;
        num += dx * dy;
        dx2 += dx * dx;
        dy2 += dy * dy;
    }
    let denom = (dx2 * dy2).sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        (num / denom).clamp(-1.0, 1.0)
    }
}

fn spearman_correlation(xs: &[f64], ys: &[f64]) -> f64 {
    if xs.len() != ys.len() || xs.len() < 2 {
        return 0.0;
    }
    let rx = average_ranks(xs);
    let ry = average_ranks(ys);
    pearson_correlation(&rx, &ry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trips_on_fixed_035_mechanical_cadence() {
        let critic = IntegrityCritic::default();
        let report = critic.analyze(&IntegrityTelemetry {
            intervals: vec![0.35; 10],
            actions: vec!["BATTERY".into(), "REST".into(), "WAIT".into()],
            ..Default::default()
        });
        assert!(report.trip);
        assert!(report.fixed_035_artifact);
        assert!(report.periodic_collapse);
    }

    #[test]
    fn trips_on_single_action_entropy_collapse() {
        let critic = IntegrityCritic::default();
        let report = critic.analyze(&IntegrityTelemetry {
            intervals: vec![0.21, 0.44, 0.31, 0.58, 0.27, 0.49, 0.36, 0.62],
            actions: vec!["BATTERY".into(); 10],
            ..Default::default()
        });
        assert!(report.trip);
        assert!(report.entropy_collapse);
    }

    #[test]
    fn breaker_stays_tripped_until_explicit_reset() {
        let breaker = CircuitBreaker::new();
        assert!(!breaker.is_tripped());
        breaker.trip("cadence periodicity collapse");
        assert!(breaker.is_tripped());
        assert_eq!(breaker.margin(), 0.0);
        breaker.reset();
        assert!(!breaker.is_tripped());
        assert_eq!(breaker.margin(), 1.0);
    }

    #[test]
    fn benchmark_flags_constant_bot_cadence() {
        let critic = IntegrityCritic::default();
        let report = critic.analyze_benchmarks(&IntegrityTelemetry {
            intervals: vec![0.35; 20],
            dwells_ms: vec![50.0; 20],
            actions: vec!["d".into(), "UP".into(), "w".into(), "SPACE".into()]
                .into_iter()
                .cycle()
                .take(20)
                .collect(),
            ..Default::default()
        });
        assert!(!report.all_human_band);
        assert!(report.min_margin < 0.0);
        assert!(!report.danger_flags.is_empty());
    }

    #[test]
    fn benchmark_marks_short_windows_as_insufficient() {
        let report = IntegrityCritic::default().analyze_benchmarks(&IntegrityTelemetry {
            intervals: vec![0.30; 7],
            ..Default::default()
        });
        assert!(report.insufficient_data);
        assert!(!report.all_human_band);
        assert_eq!(report.min_margin, -1.0);
        assert_eq!(report.human_likeness_score(), 0.0);
        assert!(report
            .danger_flags
            .iter()
            .any(|flag| flag.starts_with("insufficient_data")));
    }

    #[test]
    fn benchmark_uses_log_space_fit_for_b1() {
        let z_values = [
            -1.8, -1.45, -1.15, -0.90, -0.65, -0.40, -0.20, 0.0, 0.20, 0.40, 0.65, 0.90, 1.15,
            1.45, 1.8,
        ];
        let lognormal_intervals: Vec<f64> = z_values
            .iter()
            .map(|z| 0.32_f64 * (0.42_f64 * *z).exp())
            .collect();
        let log_uniform_intervals: Vec<f64> = (0..15)
            .map(|i| 0.08 * (2.20 / 0.08_f64).powf(i as f64 / 14.0))
            .collect();
        let fitted = IntegrityCritic::default().analyze_benchmarks(&IntegrityTelemetry {
            intervals: lognormal_intervals,
            ..Default::default()
        });
        let non_normal = IntegrityCritic::default().analyze_benchmarks(&IntegrityTelemetry {
            intervals: log_uniform_intervals,
            ..Default::default()
        });
        assert!(fitted.b1_log_normality_z < 1.5);
        assert!(non_normal.b1_log_normality_z > fitted.b1_log_normality_z);
    }

    #[test]
    fn benchmark_penalizes_excessive_variance_and_short_dwell() {
        let intervals = vec![0.12; 15].into_iter().chain([2.8]).collect::<Vec<_>>();
        let dwells = vec![15.0]
            .into_iter()
            .chain(std::iter::repeat_n(52.0, 15))
            .collect::<Vec<_>>();
        let report = IntegrityCritic::default().analyze_benchmarks(&IntegrityTelemetry {
            intervals,
            dwells_ms: dwells,
            ..Default::default()
        });
        assert!(report.b2_sigma_flight_ms > 450.0 || report.b2_cv > 0.85);
        assert!(report.b2_min_dwell_ms <= 20.0);
        assert!(report
            .danger_flags
            .iter()
            .any(|flag| flag.starts_with("B2_")));
        assert!(report.min_margin < 0.0);
    }

    #[test]
    fn benchmark_detects_long_periodicity_with_spectral_peak() {
        let intervals: Vec<f64> = (0..64)
            .map(|i| {
                let phase = i % 12;
                if phase < 6 {
                    0.24
                } else {
                    0.42
                }
            })
            .collect();
        let report = IntegrityCritic::default().analyze_benchmarks(&IntegrityTelemetry {
            intervals,
            ..Default::default()
        });
        assert!(report.b3_spectral_peak_power > 0.45 || report.b3_max_periodic_acf > 0.55);
        assert!(report
            .danger_flags
            .iter()
            .any(|flag| flag.starts_with("B3_")));
    }

    #[test]
    fn benchmark_uses_fixed_log_bins_and_action_entropy() {
        let intervals: Vec<f64> = (0..16)
            .map(|i| 0.040 * (2500.0_f64 / 40.0_f64).powf((i as f64 + 0.5) / 16.0))
            .collect();
        let actions = (0..16)
            .map(|i| if i % 2 == 0 { "a".into() } else { "b".into() })
            .collect();
        let report = IntegrityCritic::default().analyze_benchmarks(&IntegrityTelemetry {
            intervals,
            actions,
            ..Default::default()
        });
        assert!(report.b4_interval_entropy_bits <= 4.0 + 1.0e-9);
        assert!(report.b4_interval_entropy_bits > 3.5);
        assert!(report.b4_action_entropy > 0.3);
    }

    #[test]
    fn benchmark_wires_dwell_flight_correlation_into_margin() {
        let n = 16;
        let report = IntegrityCritic::default().analyze_benchmarks(&IntegrityTelemetry {
            intervals: (0..n).map(|i| 0.10 + i as f64 * 0.018).collect(),
            dwells_ms: (0..n).map(|i| 30.0 + i as f64 * 4.0).collect(),
            key_distances: vec![1.0; n],
            ..Default::default()
        });
        assert!(report.b5_dwell_flight_corr.unwrap_or(0.0) > -0.05);
        assert!(report
            .danger_flags
            .iter()
            .any(|flag| flag.starts_with("B5_dwell_flight_corr")));
        assert!(report.min_margin < 0.0);
    }

    #[test]
    fn benchmark_passes_lognormal_human_distribution() {
        let critic = IntegrityCritic::default();
        // Realistic right-skewed human-like intervals (seconds) with mild AR(1) tempo drift
        let mut seed: u64 = 0x517c_c1b7_2722_0a95;
        let mut tempo = 0.0_f64;
        let mut intervals = Vec::with_capacity(64);
        let mut dwells_ms = Vec::with_capacity(64);
        for _ in 0..64 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let u1 = (((seed >> 11) as f64) + 0.5) / ((1u64 << 53) as f64);
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let u2 = (((seed >> 11) as f64) + 0.5) / ((1u64 << 53) as f64);
            let z = (-2.0 * u1.max(1e-12).ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let u3 = (((seed >> 11) as f64) + 0.5) / ((1u64 << 53) as f64);
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let u4 = (((seed >> 11) as f64) + 0.5) / ((1u64 << 53) as f64);
            let z2 = (-2.0 * u3.max(1e-12).ln()).sqrt() * (2.0 * std::f64::consts::PI * u4).cos();
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let u5 = (((seed >> 11) as f64) + 0.5) / ((1u64 << 53) as f64);
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let u6 = (((seed >> 11) as f64) + 0.5) / ((1u64 << 53) as f64);
            let z3 = (-2.0 * u5.max(1e-12).ln()).sqrt() * (2.0 * std::f64::consts::PI * u6).cos();
            tempo = 0.50 * tempo + 0.50 * z;
            intervals.push((0.34 * (0.42 * tempo + 0.30 * z2).exp()).clamp(0.08, 2.20));
            dwells_ms.push((58.0 - 6.0 * tempo + 9.0 * z3).clamp(28.0, 140.0));
        }
        let actions: Vec<String> = vec!["d".into(), "UP".into(), "w".into(), "SPACE".into()]
            .into_iter()
            .cycle()
            .take(intervals.len())
            .collect();
        let report = critic.analyze_benchmarks(&IntegrityTelemetry {
            intervals,
            dwells_ms,
            actions,
            ..Default::default()
        });
        assert!(
            report.all_human_band,
            "expected human band pass, got flags={:?}, min_margin={:.3}",
            report.danger_flags, report.min_margin
        );
    }
}
