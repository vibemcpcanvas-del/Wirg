//! Built-in biomechanical motor timing engine and Fail-Closed Integrity Monitor.
//!
//! Operates strictly in memory (zero `.arlog` file writes) and feeds live
//! `MonitorSample` snapshots for the UI `Monitor Graph`.

use std::collections::VecDeque;

use wirg_abi::{MonotonicMs, RuleMapping};

/// Maximum number of recent samples retained in memory for the live Monitor Graph.
pub const MAX_MONITOR_SAMPLES: usize = 128;

/// Minimum sliding window size before evaluating robotic periodicity anomalies.
pub const INTEGRITY_WINDOW_MIN: usize = 8;

/// Minimum human-like key hold duration in milliseconds.
pub const MIN_HOLD_MS: u64 = 45;

/// Maximum human-like key hold duration in milliseconds.
pub const MAX_HOLD_MS: u64 = 115;

/// Integrity verdict for generated cadence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrityVerdict {
    /// Cadence exhibits natural human-like variance.
    Healthy,
    /// Zero-variance / robotic periodicity detected; caller must trip circuit breaker.
    Anomaly,
}

/// Single in-memory cadence sample for the live `Monitor Graph`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorSample {
    /// Monotonic timestamp when the sample was emitted.
    pub timestamp: MonotonicMs,
    /// Inter-dispatch interval in milliseconds.
    pub interval_ms: u64,
    /// Key hold duration in milliseconds.
    pub hold_ms: u64,
    /// Coefficient of variation in per-mille (e.g., `120` = `0.120`).
    pub cv_milli: u64,
}

/// Built-in deterministic humanistic cadence generator and integrity circuit monitor.
#[derive(Debug, Clone)]
pub struct HumanisticMotor {
    rng_state: u64,
    samples: VecDeque<MonitorSample>,
    recent_intervals: VecDeque<u64>,
}

impl HumanisticMotor {
    /// Creates a new motor instance seeded deterministically (default seed `0x9E37_79B9_7F4A_7C15`).
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        let safe_seed = if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        };
        Self {
            rng_state: safe_seed,
            samples: VecDeque::new(),
            recent_intervals: VecDeque::new(),
        }
    }

    /// Generates the next `(interval_ms, hold_ms)` using triangular human-like jitter,
    /// records an in-memory `MonitorSample`, and evaluates rhythm integrity.
    pub fn next_step(
        &mut self,
        rule: &RuleMapping,
        now: MonotonicMs,
    ) -> (u64, u64, IntegrityVerdict) {
        let interval_ms = self.sample_triangular(rule.min_interval_ms, rule.max_interval_ms);
        let hold_ms = self.sample_triangular(MIN_HOLD_MS, MAX_HOLD_MS);

        if self.recent_intervals.len() == INTEGRITY_WINDOW_MIN {
            self.recent_intervals.pop_front();
        }
        self.recent_intervals.push_back(interval_ms);

        let (cv_milli, verdict) = self.evaluate_integrity(rule);

        if self.samples.len() == MAX_MONITOR_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(MonitorSample {
            timestamp: now,
            interval_ms,
            hold_ms,
            cv_milli,
        });

        (interval_ms, hold_ms, verdict)
    }

    /// Returns the in-memory `Monitor Graph` samples (never written to `.arlog` files).
    #[must_use]
    pub fn monitor_samples(&self) -> &VecDeque<MonitorSample> {
        &self.samples
    }

    /// Clears transient cadence history (e.g., on `emergency_kill`).
    pub fn reset_history(&mut self) {
        self.recent_intervals.clear();
    }

    fn next_u64(&mut self) -> u64 {
        self.rng_state = self.rng_state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng_state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn sample_triangular(&mut self, min_v: u64, max_v: u64) -> u64 {
        if max_v <= min_v {
            return min_v;
        }
        let span = max_v - min_v + 1;
        let u1 = self.next_u64() % span;
        let u2 = self.next_u64() % span;
        min_v + (u1 + u2) / 2
    }

    fn evaluate_integrity(&self, rule: &RuleMapping) -> (u64, IntegrityVerdict) {
        if self.recent_intervals.len() < INTEGRITY_WINDOW_MIN {
            return (0, IntegrityVerdict::Healthy);
        }

        let n = self.recent_intervals.len() as u128;
        let sum: u128 = self.recent_intervals.iter().map(|&v| u128::from(v)).sum();
        let mean = sum / n;
        if mean == 0 {
            return (0, IntegrityVerdict::Anomaly);
        }

        let var_sum: u128 = self
            .recent_intervals
            .iter()
            .map(|&v| {
                let d = u128::from(v).abs_diff(mean);
                d * d
            })
            .sum();
        let std_dev = integer_sqrt(var_sum / n);
        let cv_milli = u64::try_from((std_dev * 1_000) / mean).unwrap_or(u64::MAX);

        // If the rule explicitly permits a jitter range (>= 20ms) yet all recent samples
        // collapsed to zero variance, trip Fail-Closed.
        let expects_jitter = rule.max_interval_ms.saturating_sub(rule.min_interval_ms) >= 20;
        if expects_jitter && cv_milli == 0 {
            (cv_milli, IntegrityVerdict::Anomaly)
        } else {
            (cv_milli, IntegrityVerdict::Healthy)
        }
    }
}

fn integer_sqrt(value: u128) -> u128 {
    if value < 2 {
        return value;
    }
    let mut x = value / 2;
    let mut y = (x + value / x) / 2;
    while y < x {
        x = y;
        y = (x + value / x) / 2;
    }
    x
}
