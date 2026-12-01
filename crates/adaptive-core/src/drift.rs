//! Natural-log (`ln`) Population Stability Index (PSI) drift monitor for human cadence telemetry.
//!
//! Thresholds:
//! - `psi_ln < 0.10`: `DriftStatus::Stable`
//! - `0.10 <= psi_ln < 0.25`: `DriftStatus::Warn`
//! - `psi_ln >= 0.25`: `DriftStatus::HaltDrift`
//!
//! Always uses natural logarithm (`f64::ln`), never `log10`, and reserves a dedicated bin
//! for non-finite or out-of-range measurements so anomalies are never silently dropped.

use serde::{Deserialize, Serialize};

const EPSILON: f64 = 1e-6;
/// Fixed millisecond bin upper edges (9 physiological bins + 1 dedicated anomaly bin = 10 bins).
const MS_BIN_EDGES: [f64; 8] = [30.0, 60.0, 90.0, 130.0, 190.0, 280.0, 450.0, 800.0];
const NUM_BINS: usize = 10;
const ANOMALY_BIN: usize = 9;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DriftStatus {
    InsufficientData,
    Stable,
    Warn,
    HaltDrift,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DriftReport {
    pub psi_ln: f64,
    pub status: DriftStatus,
    pub baseline_n: usize,
    pub candidate_n: usize,
    pub recommendation: String,
}

fn bin_index_ms(val: f64) -> usize {
    if !val.is_finite() || val <= 0.0 || val > 5000.0 {
        return ANOMALY_BIN;
    }
    for (idx, &edge) in MS_BIN_EDGES.iter().enumerate() {
        if val < edge {
            return idx;
        }
    }
    8
}

/// Computes natural-log (`ln`) PSI between baseline and candidate millisecond timing distributions.
pub fn compute_timing_psi_ln(baseline_ms: &[f64], candidate_ms: &[f64]) -> DriftReport {
    if baseline_ms.len() < 10 || candidate_ms.len() < 10 {
        return DriftReport {
            psi_ln: 0.0,
            status: DriftStatus::InsufficientData,
            baseline_n: baseline_ms.len(),
            candidate_n: candidate_ms.len(),
            recommendation: "Collect at least 20 verified human keystrokes to evaluate drift.".into(),
        };
    }

    let mut base_counts = [0usize; NUM_BINS];
    let mut cand_counts = [0usize; NUM_BINS];

    for &v in baseline_ms {
        base_counts[bin_index_ms(v)] += 1;
    }
    for &v in candidate_ms {
        cand_counts[bin_index_ms(v)] += 1;
    }

    let active_bins = (0..NUM_BINS)
        .filter(|&b| base_counts[b] > 0 || cand_counts[b] > 0)
        .count() as f64;
    let alpha = 0.5_f64;
    let denom_base = (baseline_ms.len() as f64) + alpha * active_bins;
    let denom_cand = (candidate_ms.len() as f64) + alpha * active_bins;

    let mut psi = 0.0_f64;
    for b in 0..NUM_BINS {
        if base_counts[b] == 0 && cand_counts[b] == 0 {
            continue;
        }
        let p = ((base_counts[b] as f64 + alpha) / denom_base).max(EPSILON);
        let q = ((cand_counts[b] as f64 + alpha) / denom_cand).max(EPSILON);
        psi += (q - p) * (q / p).ln();
    }

    let psi_rounded = (psi * 1_000_000.0).round() / 1_000_000.0;
    let (status, recommendation) = if psi_rounded >= 0.25 {
        (
            DriftStatus::HaltDrift,
            "Significant cadence drift detected (PSI >= 0.25). Run Auto-Calibrate or Rollback.",
        )
    } else if psi_rounded >= 0.10 {
        (
            DriftStatus::Warn,
            "Moderate cadence shift detected (0.10 <= PSI < 0.25). Consider running Auto-Calibrate.",
        )
    } else {
        (
            DriftStatus::Stable,
            "Cadence distribution is stable (PSI < 0.10).",
        )
    };

    DriftReport {
        psi_ln: psi_rounded,
        status,
        baseline_n: baseline_ms.len(),
        candidate_n: candidate_ms.len(),
        recommendation: recommendation.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_distributions_have_zero_psi_and_stable_status() {
        let base = vec![75.0; 20];
        let rep = compute_timing_psi_ln(&base, &base);
        assert_eq!(rep.psi_ln, 0.0);
        assert_eq!(rep.status, DriftStatus::Stable);
    }

    #[test]
    fn severe_shift_triggers_halt_drift() {
        let base = vec![70.0; 30];
        let shifted = vec![320.0; 30];
        let rep = compute_timing_psi_ln(&base, &shifted);
        assert!(rep.psi_ln >= 0.25, "expected PSI >= 0.25, got {}", rep.psi_ln);
        assert_eq!(rep.status, DriftStatus::HaltDrift);
    }

    #[test]
    fn non_finite_values_route_to_anomaly_bin_and_trigger_drift() {
        let base = vec![80.0; 20];
        let mut noisy = vec![80.0; 15];
        noisy.extend_from_slice(&[f64::NAN, f64::INFINITY, -5.0, 9000.0, f64::NEG_INFINITY]);
        let rep = compute_timing_psi_ln(&base, &noisy);
        assert!(rep.psi_ln.is_finite() && rep.psi_ln >= 0.25);
        assert_eq!(rep.status, DriftStatus::HaltDrift);
    }

    #[test]
    fn small_samples_return_insufficient_data() {
        let rep = compute_timing_psi_ln(&[80.0; 5], &[80.0; 5]);
        assert_eq!(rep.status, DriftStatus::InsufficientData);
    }

    #[test]
    fn single_outlier_in_matching_sample_does_not_false_trigger_halt() {
        let base = vec![90.0; 20];
        let mut cand = vec![90.0; 19];
        cand.push(400.0);
        let rep = compute_timing_psi_ln(&base, &cand);
        assert_ne!(
            rep.status,
            DriftStatus::HaltDrift,
            "single outlier should not false-trigger HaltDrift: {rep:?}"
        );
    }
}
