//! Behavioral-integrity diagnostics and fail-closed circuit breaker.
//! Direct Rust port of `adaptive_runner/integrity_critic.py`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IntegrityTelemetry {
    pub intervals: Vec<f64>,
    pub actions: Vec<String>,
    pub feeder_statuses: Vec<String>,
    pub lock_jitter: Vec<f64>,
    pub step_jitter: Vec<f64>,
    pub model_values: Vec<f64>,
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

        let periodic_collapse = intervals.len() >= self.minimum_samples
            && coefficient_of_variation(&intervals) <= 0.02;
        let fixed_035_artifact =
            intervals.len() >= self.minimum_samples && periodic_fraction >= 0.9;

        let action_entropy = shannon_entropy(&telemetry.actions);
        let entropy_collapse =
            telemetry.actions.len() >= self.minimum_samples && action_entropy <= 1.0e-12;

        let unavailable = telemetry
            .feeder_statuses
            .iter()
            .filter(|s| matches!(s.to_ascii_uppercase().as_str(), "MISSING" | "STALE" | "INVALID"))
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
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tripped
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
}
