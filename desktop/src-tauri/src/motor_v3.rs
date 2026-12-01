//! Adaptive Runner v3.0 Phase A — Principled Bayesian Motor & Closed-Loop Control Core.
//!
//! Zero external crate dependencies beyond `std` + `serde`:
//! - `BiomechPriors`: Zatsiorsky-Latash 5x5 finger enslaving matrix & transition-class priors.
//! - `CognitiveMotorState`: Cross-modal 3-timescale continuous-time OU + online Kalman filter.
//! - `MotorPolicy` & `EmpiricalBayesBctPolicy`: Bayesian Context Tree (depth <= 4) +
//!   3-tier hierarchical NIW bivariate `(log H, log DD)` inverse-CDF left-truncated sampler.
//! - `ClosedLoopPointerController`: 100-120 ms delayed Smith predictor + 2D ZOH 4-state E-LQG +
//!   signal-dependent motor noise + AIF 1st-order finger click + sub-pixel accumulator.
//! - `EventTimelineScheduler` + `FingerOccupancy` + 256-bit atomic `PressedKeyLedger`:
//!   True physical key rollover (`UD < 0`) with Fail-Closed zero-stuck-key guarantee.

use crate::authority::ControlAuthority;
use crate::motor::{physical_key_spec, HandZone, PhysicalKeySpec, PointerStep};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::f64::consts::{PI, SQRT_2};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering as AtomicOrdering};

/// Internal deterministic PRNG trait so hot-path motor synthesis has zero external crate overhead.
pub trait MotorRng {
    fn next_unit(&mut self) -> f64;
    fn next_gaussian(&mut self) -> f64 {
        let u1 = self.next_unit().max(1e-12);
        let u2 = self.next_unit();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }
}

/// SplitMix64 deterministic PRNG for reproducible tests and zero-allocation runtime sampling.
#[derive(Debug, Clone)]
pub struct SplitMixRng {
    state: u64,
}

impl SplitMixRng {
    pub fn new(seed: u64) -> Self {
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
}

impl MotorRng for SplitMixRng {
    fn next_unit(&mut self) -> f64 {
        let bits = self.next_u64() >> 11;
        ((bits as f64) + 0.5) / ((1u64 << 53) as f64)
    }
}

/// Standard normal CDF approximation (Abramowitz & Stegun 7.1.26, max error < 1.5e-7).
pub fn normal_cdf(x: f64) -> f64 {
    0.5 * (1.0 + erf_approx(x / SQRT_2))
}

fn erf_approx(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let y = 1.0
        - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
            + 0.254829592)
            * t
            * (-ax * ax).exp();
    sign * y
}

/// Standard normal inverse CDF (Acklam's rational approximation, relative error < 1.15e-9).
pub fn normal_inv_cdf(p: f64) -> f64 {
    let p = p.clamp(1e-12, 1.0 - 1e-12);
    const A: [f64; 6] = [
        -3.969683028665376e+01,
        2.209460984245205e+02,
        -2.759285104469687e+02,
        1.383577518672690e+02,
        -3.066479806614716e+01,
        2.506628277459239e+00,
    ];
    const B: [f64; 5] = [
        -5.447609879822406e+01,
        1.615858368580409e+02,
        -1.556989798598866e+02,
        6.680131188771972e+01,
        -1.328068155288572e+01,
    ];
    const C: [f64; 6] = [
        -7.784894002430293e-03,
        -3.223964580411365e-01,
        -2.400758277161838e+00,
        -2.549732539343734e+00,
        4.374664141464968e+00,
        2.938163982698783e+00,
    ];
    const D: [f64; 4] = [
        7.784695709041462e-03,
        3.224671290700398e-01,
        2.445134137142996e+00,
        3.754408661907416e+00,
    ];
    const P_LOW: f64 = 0.02425;
    const P_HIGH: f64 = 1.0 - P_LOW;

    if p < P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= P_HIGH {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    }
}

/// Biomechanical transition categories derived from Feit et al. (CHI 2016) & Dhakal et al. (CHI 2018).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionClass {
    CrossHand,
    SameHandDiffFinger,
    SameFinger,
    KeyRepeat,
}

/// Principled biomechanical priors (isolated from runtime heuristics).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BiomechPriors {
    /// NIW prior pseudo-count kappa_0 (continuous shrinkage weight w_n = n / (n + kappa_0)).
    pub kappa_0: f64,
    /// NIW prior degrees of freedom nu_0.
    pub nu_0: f64,
    /// Global log-space prior mean [ln(H_s), ln(DD_s)] in seconds.
    pub mu_0_log_h_dd: [f64; 2],
    /// Global 2x2 NIW prior scale matrix Psi_0.
    pub psi_0_2x2: [[f64; 2]; 2],
    /// Zatsiorsky-Latash 5x5 within-hand finger enslaving matrix (Thumb..Pinky = 0..4).
    pub enslaving_matrix_5x5: [[f64; 5]; 5],
    /// Transition-class prior means in log(seconds): [ln(H_s), ln(DD_s)].
    pub class_mu_cross_hand: [f64; 2],
    pub class_mu_same_hand_diff: [f64; 2],
    pub class_mu_same_finger: [f64; 2],
    pub class_mu_key_repeat: [f64; 2],
}

impl Default for BiomechPriors {
    fn default() -> Self {
        Self {
            kappa_0: 20.0,
            nu_0: 8.0,
            // ~116ms hold, ~212ms DD in log(seconds)
            mu_0_log_h_dd: [-2.15, -1.55],
            psi_0_2x2: [[0.28, -0.14], [-0.14, 0.65]],
            enslaving_matrix_5x5: [
                [1.00, 0.14, 0.06, 0.03, 0.02],
                [0.14, 1.00, 0.22, 0.09, 0.04],
                [0.06, 0.22, 1.00, 0.28, 0.11],
                [0.03, 0.09, 0.28, 1.00, 0.34],
                [0.02, 0.04, 0.11, 0.42, 1.00],
            ],
            // Cross-hand: faster DD (~150ms), mild negative H-DD rollover structure
            class_mu_cross_hand: [-2.18, -1.89],
            // Same hand different finger: ~185ms
            class_mu_same_hand_diff: [-2.14, -1.68],
            // Same finger different key: ~223ms
            class_mu_same_finger: [-2.10, -1.50],
            // Key repeat: ~176ms
            class_mu_key_repeat: [-2.22, -1.73],
        }
    }
}

impl BiomechPriors {
    /// Maps 10-finger ID (`0..=9` from `motor::physical_key_spec`) to anatomical within-hand index
    /// `0=Thumb, 1=Index, 2=Middle, 3=Ring, 4=Pinky`.
    pub fn anatomical_finger_slot(finger_id: u8) -> usize {
        match finger_id {
            4 | 5 => 0, // Left/Right Thumb
            3 | 6 => 1, // Left/Right Index
            2 | 7 => 2, // Left/Right Middle
            1 | 8 => 3, // Left/Right Ring
            _ => 4,     // Left/Right Pinky (0 | 9)
        }
    }

    /// Returns Zatsiorsky-Latash enslaving coupling in `[0.0, 1.0]` for two keys.
    pub fn enslaving_coupling(&self, prev: Option<PhysicalKeySpec>, next: Option<PhysicalKeySpec>) -> f64 {
        let (Some(p), Some(n)) = (prev, next) else {
            return 0.0;
        };
        if p.hand != n.hand || p.hand == HandZone::EitherThumb || n.hand == HandZone::EitherThumb {
            return 0.0;
        }
        let s1 = Self::anatomical_finger_slot(p.finger_id);
        let s2 = Self::anatomical_finger_slot(n.finger_id);
        self.enslaving_matrix_5x5[s1][s2]
    }

    /// Anatomical finger independence prior weight (1.0 - mean off-diagonal enslaving) normalized.
    /// Replaces v2.6.7's hardcoded `1.24 / 1.08 / 0.90` magic numbers with anatomy-derived prior.
    pub fn finger_independence_prior(&self, finger_id: u8) -> f64 {
        let slot = Self::anatomical_finger_slot(finger_id);
        let row = self.enslaving_matrix_5x5[slot];
        let max_neighbor_enslaving: f64 = row
            .iter()
            .enumerate()
            .filter(|(idx, _)| *idx != slot)
            .map(|(_, v)| *v)
            .fold(0.0_f64, f64::max);
        (1.0 - max_neighbor_enslaving).clamp(0.45, 1.0)
    }

    pub fn class_prior_mean(&self, cls: TransitionClass) -> [f64; 2] {
        match cls {
            TransitionClass::CrossHand => self.class_mu_cross_hand,
            TransitionClass::SameHandDiffFinger => self.class_mu_same_hand_diff,
            TransitionClass::SameFinger => self.class_mu_same_finger,
            TransitionClass::KeyRepeat => self.class_mu_key_repeat,
        }
    }
}

/// Sufficient statistics node for conjugate Normal-Inverse-Wishart (NIW) updates.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NiwSufficientStats {
    pub n: u64,
    pub x_bar: [f64; 2],
    pub scatter_2x2: [[f64; 2]; 2],
}

impl NiwSufficientStats {
    /// O(1) online Welford-style bivariate sufficient statistic update.
    pub fn observe(&mut self, y: [f64; 2]) {
        if !y[0].is_finite() || !y[1].is_finite() {
            return;
        }
        self.n += 1;
        let nf = self.n as f64;
        let d0 = y[0] - self.x_bar[0];
        let d1 = y[1] - self.x_bar[1];
        self.x_bar[0] += d0 / nf;
        self.x_bar[1] += d1 / nf;
        let d0_new = y[0] - self.x_bar[0];
        let d1_new = y[1] - self.x_bar[1];
        self.scatter_2x2[0][0] += d0 * d0_new;
        self.scatter_2x2[0][1] += d0 * d1_new;
        self.scatter_2x2[1][0] += d1 * d0_new;
        self.scatter_2x2[1][1] += d1 * d1_new;
    }

    /// Computes exact closed-form NIW posterior predictive mean and 2x2 scale covariance.
    pub fn posterior_predictive(
        &self,
        mu_0: [f64; 2],
        kappa_0: f64,
        nu_0: f64,
        psi_0: [[f64; 2]; 2],
    ) -> ([f64; 2], [[f64; 2]; 2], f64) {
        let nf = self.n as f64;
        let kappa_n = kappa_0 + nf;
        let nu_n = nu_0 + nf;
        let w_n = if kappa_n > 0.0 { nf / kappa_n } else { 0.0 };

        let mu_n = [
            (1.0 - w_n) * mu_0[0] + w_n * self.x_bar[0],
            (1.0 - w_n) * mu_0[1] + w_n * self.x_bar[1],
        ];

        let diff0 = self.x_bar[0] - mu_0[0];
        let diff1 = self.x_bar[1] - mu_0[1];
        let bridge = if kappa_n > 0.0 {
            (kappa_0 * nf) / kappa_n
        } else {
            0.0
        };

        let psi_n = [
            [
                psi_0[0][0] + self.scatter_2x2[0][0] + bridge * diff0 * diff0,
                psi_0[0][1] + self.scatter_2x2[0][1] + bridge * diff0 * diff1,
            ],
            [
                psi_0[1][0] + self.scatter_2x2[1][0] + bridge * diff1 * diff0,
                psi_0[1][1] + self.scatter_2x2[1][1] + bridge * diff1 * diff1,
            ],
        ];

        let dof = (nu_n - 1.0).max(2.0);
        let scale = (kappa_n + 1.0) / (kappa_n * dof);
        let cov = [
            [(psi_n[0][0] * scale).max(1e-4), psi_n[0][1] * scale],
            [psi_n[1][0] * scale, (psi_n[1][1] * scale).max(1e-4)],
        ];
        (mu_n, cov, dof)
    }
}

/// Sparse Bayesian Context Tree (depth <= 4) for variable-order key selection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BctTransitionTree {
    pub max_depth: usize,
    pub prior_beta: f64,
    pub dirichlet_alpha: f64,
    /// Map from suffix context (e.g., "" or "a>s>d") to next-key counts.
    pub counts: HashMap<String, HashMap<String, u32>>,
}

impl Default for BctTransitionTree {
    fn default() -> Self {
        Self {
            max_depth: 4,
            prior_beta: 0.5,
            dirichlet_alpha: 0.5,
            counts: HashMap::new(),
        }
    }
}

impl BctTransitionTree {
    fn context_key(history: &[String], depth: usize) -> String {
        if depth == 0 || history.is_empty() {
            return String::new();
        }
        let start = history.len().saturating_sub(depth);
        history[start..].join(">")
    }

    pub fn observe(&mut self, history: &[String], next_key: &str) {
        const MAX_BCT_CONTEXTS: usize = 4096;
        let key_lower = next_key.to_ascii_lowercase();
        let max_d = self.max_depth.min(history.len());
        for d in 0..=max_d {
            let ctx = Self::context_key(history, d);
            if d >= 2 && self.counts.len() >= MAX_BCT_CONTEXTS && !self.counts.contains_key(&ctx) {
                continue;
            }
            let entry = self.counts.entry(ctx).or_default();
            let count = entry.entry(key_lower.clone()).or_insert(0);
            *count = count.saturating_add(1);
        }
    }

    /// Computes exact BCT posterior predictive probability distribution over `candidates`
    /// blended recursively across depths `0..=max_depth` with biomechanical Dirichlet prior.
    pub fn predict_distribution(
        &self,
        history: &[String],
        candidates: &[String],
        priors: &BiomechPriors,
    ) -> Vec<f64> {
        let m = candidates.len();
        if m == 0 {
            return Vec::new();
        }
        if m == 1 {
            return vec![1.0];
        }

        let prev_spec = history.last().and_then(|k| physical_key_spec(k));
        let mut bio_prior = Vec::with_capacity(m);
        let mut bio_sum = 0.0;
        let prev_key_lower = history.last().map(|s| s.to_ascii_lowercase());
        for cand in candidates {
            let spec = physical_key_spec(cand);
            let indep = spec
                .map(|s| priors.finger_independence_prior(s.finger_id))
                .unwrap_or(0.8);
            let coupling = priors.enslaving_coupling(prev_spec, spec);
            let is_same_key = prev_key_lower.as_deref() == Some(cand.to_ascii_lowercase().as_str());
            let refractory = if is_same_key {
                // Physical key-switch recovery cost (DD_min = prev_hold + debounce)
                0.28
            } else {
                (1.0 - 0.45 * coupling).clamp(0.40, 1.0)
            };
            let p = (indep * refractory).max(0.04);
            bio_prior.push(p);
            bio_sum += p;
        }
        for p in &mut bio_prior {
            *p /= bio_sum;
        }

        let max_d = self.max_depth.min(history.len());
        let alpha_total = self.dirichlet_alpha * (m as f64);

        // Start from deepest context and fold upward using BCT beta mixture.
        let mut probs = vec![0.0; m];
        let mut initialized = false;
        for d in (0..=max_d).rev() {
            let ctx = Self::context_key(history, d);
            let node_counts = self.counts.get(&ctx);
            let total_c: f64 = node_counts
                .map(|map| {
                    candidates
                        .iter()
                        .map(|c| *map.get(&c.to_ascii_lowercase()).unwrap_or(&0) as f64)
                        .sum()
                })
                .unwrap_or(0.0);

            let mut local_p = Vec::with_capacity(m);
            for (idx, cand) in candidates.iter().enumerate() {
                let c = node_counts
                    .and_then(|map| map.get(&cand.to_ascii_lowercase()))
                    .copied()
                    .unwrap_or(0) as f64;
                let alpha_k = alpha_total * bio_prior[idx];
                local_p.push((c + alpha_k) / (total_c + alpha_total));
            }

            if !initialized {
                probs = local_p;
                initialized = true;
            } else {
                // Depth weighting: if deeper node has observations, blend with prior_beta.
                let w_local = if total_c > 0.0 {
                    self.prior_beta
                } else {
                    0.85
                };
                for idx in 0..m {
                    probs[idx] = w_local * local_p[idx] + (1.0 - w_local) * probs[idx];
                }
            }
        }

        let sum: f64 = probs.iter().sum();
        if sum > 0.0 {
            for p in &mut probs {
                *p /= sum;
            }
        }
        probs
    }
}

/// Cross-modal 3-timescale continuous-time OU + Kalman cognitive-motor latent state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CognitiveDriftParams {
    pub timescales_s: [f64; 3],
    pub stationary_std_log: [f64; 3],
    pub obs_noise_std_log: f64,
    pub cross_modal_fatigue_gain_pointer: f64,
}

impl Default for CognitiveDriftParams {
    fn default() -> Self {
        Self {
            timescales_s: [15.0, 120.0, 1800.0],
            stationary_std_log: [0.07, 0.08, 0.11],
            obs_noise_std_log: 0.20,
            cross_modal_fatigue_gain_pointer: 0.35,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CognitiveMotorState {
    pub z: [f64; 3], // [z_fast, z_med, z_fatigue]
    pub cov_diag: [f64; 3],
    pub session_elapsed_s: f64,
    pub params: CognitiveDriftParams,
}

impl CognitiveMotorState {
    pub fn new(params: CognitiveDriftParams) -> Self {
        let cov_diag = [
            params.stationary_std_log[0].powi(2),
            params.stationary_std_log[1].powi(2),
            params.stationary_std_log[2].powi(2),
        ];
        Self {
            z: [0.0; 3],
            cov_diag,
            session_elapsed_s: 0.0,
            params,
        }
    }

    /// Exact continuous-time OU transition for arbitrary irregular `dt_s > 0` with bounded variance.
    pub fn propagate(&mut self, dt_s: f64, rng: &mut impl MotorRng) {
        let dt = dt_s.clamp(1e-4, 3600.0);
        self.session_elapsed_s += dt;
        for j in 0..3 {
            let tau = self.params.timescales_s[j].max(1.0);
            let f = (-dt / tau).exp();
            let sigma_inf_sq = self.params.stationary_std_log[j].powi(2);
            let q = (sigma_inf_sq * (1.0 - f * f)).max(0.0);
            self.z[j] = f * self.z[j] + q.sqrt() * rng.next_gaussian();
            // Hard safety bound at +/- 4 stationary SDs so long sessions never diverge.
            let bound = 4.0 * self.params.stationary_std_log[j];
            self.z[j] = self.z[j].clamp(-bound, bound);
            self.cov_diag[j] = f * f * self.cov_diag[j] + q;
        }
    }

    /// O(1) online Kalman credit-assignment update from an observed log-DD residual.
    pub fn update_from_residual(&mut self, residual_log_dd: f64) {
        if !residual_log_dd.is_finite() {
            return;
        }
        let r_obs = self.params.obs_noise_std_log.powi(2).max(1e-4);
        let s_innov = self.cov_diag[0] + self.cov_diag[1] + self.cov_diag[2] + r_obs;
        let pred = self.total_log_shift();
        let innov = (residual_log_dd - pred).clamp(-1.5, 1.5);
        for j in 0..3 {
            let k_j = self.cov_diag[j] / s_innov;
            self.z[j] += k_j * innov;
            let bound = 4.0 * self.params.stationary_std_log[j];
            self.z[j] = self.z[j].clamp(-bound, bound);
            self.cov_diag[j] = ((1.0 - k_j) * self.cov_diag[j]).max(1e-6);
        }
    }

    pub fn total_log_shift(&self) -> f64 {
        self.z[0] + self.z[1] + self.z[2]
    }

    /// Cross-modal fatigue modulation factor for pointer signal-dependent noise.
    pub fn pointer_noise_scale(&self) -> f64 {
        (self.params.cross_modal_fatigue_gain_pointer * self.z[2])
            .clamp(-0.5, 0.8)
            .exp()
    }
}

/// 10-finger co-articulation state machine enforcing anatomical exclusivity & rollover bounds.
#[derive(Debug, Clone, Default)]
pub struct FingerOccupancy {
    /// Timestamp (ms) when each finger `0..10` becomes free.
    free_at_ms: [f64; 10],
    last_key: Option<String>,
    last_down_ms: f64,
    last_up_ms: f64,
}

impl FingerOccupancy {
    pub fn classify_transition(prev_key: Option<&str>, next_key: &str) -> TransitionClass {
        let Some(prev) = prev_key else {
            return TransitionClass::CrossHand;
        };
        if prev.eq_ignore_ascii_case(next_key) {
            return TransitionClass::KeyRepeat;
        }
        match (physical_key_spec(prev), physical_key_spec(next_key)) {
            (Some(p), Some(n)) => {
                if p.hand != n.hand || p.hand == HandZone::EitherThumb || n.hand == HandZone::EitherThumb {
                    TransitionClass::CrossHand
                } else if p.finger_id == n.finger_id {
                    TransitionClass::SameFinger
                } else {
                    TransitionClass::SameHandDiffFinger
                }
            }
            _ => TransitionClass::CrossHand,
        }
    }

    /// Computes physical lower bound `DD_min` (ms) without post-hoc clamping pile-up.
    pub fn min_dd_ms(&self, next_key: &str, priors: &BiomechPriors) -> f64 {
        let Some(prev_key) = self.last_key.as_deref() else {
            return 12.0;
        };
        let cls = Self::classify_transition(Some(prev_key), next_key);
        let prev_hold = (self.last_up_ms - self.last_down_ms).max(20.0);
        let prev_spec = physical_key_spec(prev_key);
        let next_spec = physical_key_spec(next_key);
        match cls {
            TransitionClass::KeyRepeat => {
                // Physical key switch debounce requires release before re-press.
                prev_hold + 22.0
            }
            TransitionClass::SameFinger => {
                let dist_u = prev_spec
                    .zip(next_spec)
                    .map(|(p, n)| ((n.x_u - p.x_u).powi(2) + (n.y_u - p.y_u).powi(2)).sqrt())
                    .unwrap_or(1.0);
                let move_ms = 28.0 + 18.0 * dist_u;
                let finger_wait = next_spec
                    .map(|s| {
                        let idx = (s.finger_id as usize).min(self.free_at_ms.len() - 1);
                        (self.free_at_ms[idx] - self.last_down_ms).max(0.0)
                    })
                    .unwrap_or(prev_hold);
                finger_wait.max(prev_hold) + move_ms
            }
            TransitionClass::SameHandDiffFinger => {
                let enslave = priors.enslaving_coupling(prev_spec, next_spec);
                let max_overlap_ratio = (0.45 * (1.0 - enslave)).clamp(0.05, 0.45);
                let min_from_overlap = prev_hold * (1.0 - max_overlap_ratio);
                (16.0 + 20.0 * enslave).max(min_from_overlap)
            }
            TransitionClass::CrossHand => {
                // Cross-hand true rollover allowed; preserve scan-code ordering (>= 12 ms).
                12.0_f64.max(prev_hold - 100.0)
            }
        }
    }

    pub fn record_scheduled(&mut self, key: &str, down_ms: f64, up_ms: f64) {
        if let Some(spec) = physical_key_spec(key) {
            let idx = (spec.finger_id as usize).min(9);
            if up_ms > self.free_at_ms[idx] {
                self.free_at_ms[idx] = up_ms;
            }
        }
        self.last_key = Some(key.to_ascii_lowercase());
        self.last_down_ms = down_ms;
        self.last_up_ms = up_ms;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    PureRustEmpiricalBayes,
    OnnxTract,
    OnnxOrt,
}

/// Joint action-timing proposal on the 3-DOF positive basis `(key, H_ms, DD_ms)`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionTimingProposal {
    pub key: String,
    pub finger_id: u8,
    pub dd_ms: f64,
    pub hold_ms: f64,
    pub transition_class: TransitionClass,
    pub backend: BackendKind,
}

/// Pluggable motor policy trait (Phase A Pure Rust EB+BCT, Phase B ONNX MTPP plug-in).
pub trait MotorPolicy: Send {
    fn backend_kind(&self) -> BackendKind;

    fn propose_joint(
        &mut self,
        candidates: &[String],
        finger_state: &FingerOccupancy,
        cog_state: &CognitiveMotorState,
        rng: &mut dyn MotorRng,
    ) -> Option<ActionTimingProposal>;

    fn propose_timing_for_key(
        &mut self,
        key: &str,
        finger_state: &FingerOccupancy,
        cog_state: &CognitiveMotorState,
        rng: &mut dyn MotorRng,
    ) -> ActionTimingProposal;

    fn observe_committed(&mut self, key: &str, hold_ms: f64, dd_ms: f64);
}

/// Pure-Rust Phase A Empirical Bayes (3-tier NIW) + BCT (depth <= 4) joint policy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmpiricalBayesBctPolicy {
    pub priors: BiomechPriors,
    pub class_niw: HashMap<TransitionClass, NiwSufficientStats>,
    pub digraph_niw: HashMap<String, NiwSufficientStats>,
    pub bct: BctTransitionTree,
    history: VecDeque<String>,
}

impl Default for EmpiricalBayesBctPolicy {
    fn default() -> Self {
        Self {
            priors: BiomechPriors::default(),
            class_niw: HashMap::new(),
            digraph_niw: HashMap::new(),
            bct: BctTransitionTree::default(),
            history: VecDeque::with_capacity(16),
        }
    }
}

impl EmpiricalBayesBctPolicy {
    fn sample_bivariate_truncated(
        &self,
        key: &str,
        cls: TransitionClass,
        dd_min_ms: f64,
        cog_state: &CognitiveMotorState,
        rng: &mut dyn MotorRng,
    ) -> (f64, f64) {
        let class_prior_mu = self.priors.class_prior_mean(cls);
        let class_stats = self.class_niw.get(&cls).cloned().unwrap_or_default();
        let (class_mu, class_cov, _) = class_stats.posterior_predictive(
            class_prior_mu,
            self.priors.kappa_0,
            self.priors.nu_0,
            self.priors.psi_0_2x2,
        );

        let digraph_key = self
            .history
            .back()
            .map(|prev| format!("{}>{}", prev, key.to_ascii_lowercase()));
        let (mut mu, cov) = if let Some(dg) = digraph_key.as_deref().and_then(|k| self.digraph_niw.get(k)) {
            let psi_from_class = [
                [class_cov[0][0] * (self.priors.nu_0 - 1.0), class_cov[0][1] * (self.priors.nu_0 - 1.0)],
                [class_cov[1][0] * (self.priors.nu_0 - 1.0), class_cov[1][1] * (self.priors.nu_0 - 1.0)],
            ];
            let (m, c, _) = dg.posterior_predictive(
                class_mu,
                self.priors.kappa_0 * 0.5,
                self.priors.nu_0,
                psi_from_class,
            );
            (m, c)
        } else {
            (class_mu, class_cov)
        };

        // Inject shared cross-modal cognitive-motor drift in log space.
        let drift = cog_state.total_log_shift();
        mu[0] -= 0.12 * drift;
        mu[1] += drift;

        let s_h = cov[0][0].max(1e-4).sqrt().clamp(0.06, 0.55);
        let s_dd = cov[1][1].max(1e-4).sqrt().clamp(0.08, 0.65);
        let mut rho = (cov[0][1] / (s_h * s_dd)).clamp(-0.85, 0.85);
        if self.class_niw.get(&cls).map(|s| s.n).unwrap_or(0) < 10 {
            // Mild negative dwell-flight motor coupling in cold-start transitions.
            rho = rho.min(-0.32);
        }

        // Inverse-CDF left-truncated sampling for log(DD_s) >= log(dd_min_s) (no boundary pile-up).
        let dd_min_s = (dd_min_ms / 1000.0).max(0.012);
        let a = (dd_min_s.ln() - mu[1]) / s_dd;
        let cdf_a = normal_cdf(a).min(0.999999);
        let u1 = cdf_a + rng.next_unit() * (1.0 - cdf_a);
        let eps1 = normal_inv_cdf(u1).clamp(-3.5, 4.0);
        let log_dd_s = mu[1] + s_dd * eps1;

        let eps2 = rng.next_gaussian().clamp(-3.5, 3.5);
        let log_h_s = mu[0] + s_h * (rho * eps1 + (1.0 - rho * rho).max(0.0).sqrt() * eps2);

        let hold_ms = (log_h_s.exp() * 1000.0).clamp(20.0, 650.0);
        let dd_ms = (log_dd_s.exp() * 1000.0).max(dd_min_ms).min(3500.0);
        (hold_ms, dd_ms)
    }
    /// Advances context history for synthetic generation without Polya-urn self-reinforcement
    /// of BCT counts (BCT counts learn exclusively from real human `.arlog` observations).
    pub fn record_synthetic_step(&mut self, key: &str) {
        let key_lower = key.to_ascii_lowercase();
        if self.history.len() >= 16 {
            self.history.pop_front();
        }
        self.history.push_back(key_lower);
    }
}

impl MotorPolicy for EmpiricalBayesBctPolicy {
    fn backend_kind(&self) -> BackendKind {
        BackendKind::PureRustEmpiricalBayes
    }

    fn propose_joint(
        &mut self,
        candidates: &[String],
        finger_state: &FingerOccupancy,
        cog_state: &CognitiveMotorState,
        rng: &mut dyn MotorRng,
    ) -> Option<ActionTimingProposal> {
        if candidates.is_empty() {
            return None;
        }
        let hist_vec: Vec<String> = self.history.iter().cloned().collect();
        let probs = self.bct.predict_distribution(&hist_vec, candidates, &self.priors);
        let mut draw = rng.next_unit();
        let mut chosen_idx = candidates.len() - 1;
        for (idx, p) in probs.iter().enumerate() {
            if draw <= *p {
                chosen_idx = idx;
                break;
            }
            draw -= *p;
        }
        let chosen = &candidates[chosen_idx];
        Some(self.propose_timing_for_key(chosen, finger_state, cog_state, rng))
    }

    fn propose_timing_for_key(
        &mut self,
        key: &str,
        finger_state: &FingerOccupancy,
        cog_state: &CognitiveMotorState,
        rng: &mut dyn MotorRng,
    ) -> ActionTimingProposal {
        let prev = self.history.back().map(String::as_str);
        let cls = FingerOccupancy::classify_transition(prev, key);
        let dd_min_ms = finger_state.min_dd_ms(key, &self.priors);
        let (hold_ms, dd_ms) = self.sample_bivariate_truncated(key, cls, dd_min_ms, cog_state, rng);
        let finger_id = physical_key_spec(key).map(|s| s.finger_id).unwrap_or(3);
        ActionTimingProposal {
            key: key.to_string(),
            finger_id,
            dd_ms,
            hold_ms,
            transition_class: cls,
            backend: BackendKind::PureRustEmpiricalBayes,
        }
    }

    fn observe_committed(&mut self, key: &str, hold_ms: f64, dd_ms: f64) {
        let key_lower = key.to_ascii_lowercase();
        let hist_vec: Vec<String> = self.history.iter().cloned().collect();
        self.bct.observe(&hist_vec, &key_lower);

        let cls = FingerOccupancy::classify_transition(self.history.back().map(String::as_str), &key_lower);
        let y = [
            (hold_ms.clamp(15.0, 1500.0) / 1000.0).ln(),
            (dd_ms.clamp(12.0, 4000.0) / 1000.0).ln(),
        ];
        self.class_niw.entry(cls).or_default().observe(y);
        if let Some(prev) = self.history.back() {
            let dg = format!("{prev}>{key_lower}");
            self.digraph_niw.entry(dg).or_default().observe(y);
        }

        if self.history.len() >= 16 {
            self.history.pop_front();
        }
        self.history.push_back(key_lower);
    }
}

/// Physical parameters for the 2D delayed closed-loop E-LQG + AIF click controller.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PointerPhysicsParams {
    pub dt_s: f64,
    pub cursor_stiffness_k: f64,
    pub arm_damping_d: f64,
    pub muscle_tau1_s: f64,
    pub muscle_tau2_s: f64,
    pub perceptual_delay_ms: f64,
    pub signal_dep_noise_sigma_u: f64,
    pub const_motor_noise_sigma_c: f64,
    pub obs_noise_pos_sigma_p: f64,
    pub obs_noise_vel_sigma_v: f64,
    pub effort_weight_r: f64,
    pub finger_click_stiffness_k: f64,
    pub click_threshold_alpha_c: f64,
}

impl Default for PointerPhysicsParams {
    fn default() -> Self {
        Self {
            dt_s: 0.008, // 125 Hz
            cursor_stiffness_k: 0.0,
            arm_damping_d: 6.8,
            muscle_tau1_s: 0.040,
            muscle_tau2_s: 0.040,
            perceptual_delay_ms: 108.0,
            signal_dep_noise_sigma_u: 0.26,
            const_motor_noise_sigma_c: 0.018,
            obs_noise_pos_sigma_p: 0.0045,
            obs_noise_vel_sigma_v: 0.045,
            effort_weight_r: 1.8e-5,
            finger_click_stiffness_k: 14.5,
            click_threshold_alpha_c: 0.05,
        }
    }
}

/// 2D delayed closed-loop E-LQG pointer controller with Smith predictor rollout buffer
/// and sub-pixel residual accumulator (exact integer displacement invariant).
#[derive(Debug, Clone)]
pub struct ClosedLoopPointerController {
    pub phys: PointerPhysicsParams,
    a_mat: [[f64; 4]; 4],
    b_vec: [f64; 4],
    delay_ticks: usize,
}

impl ClosedLoopPointerController {
    pub fn new(phys: PointerPhysicsParams) -> Self {
        let (a_mat, b_vec) = Self::discretize_zoh(&phys);
        let delay_ticks = ((phys.perceptual_delay_ms / (phys.dt_s * 1000.0)).round() as usize).clamp(1, 24);
        Self {
            phys,
            a_mat,
            b_vec,
            delay_ticks,
        }
    }

    /// Exact ZOH discretization of the 4-state continuous plant via 5x5 matrix exponential (Taylor order 12).
    fn discretize_zoh(phys: &PointerPhysicsParams) -> ([[f64; 4]; 4], [f64; 4]) {
        let dt = phys.dt_s.clamp(0.002, 0.025);
        let t1 = phys.muscle_tau1_s.max(0.005);
        let t2 = phys.muscle_tau2_s.max(0.005);
        let mut m = [[0.0_f64; 5]; 5];
        m[0][1] = 1.0 * dt;
        m[1][0] = -phys.cursor_stiffness_k * dt;
        m[1][1] = -phys.arm_damping_d * dt;
        m[1][2] = 1.0 * dt;
        m[2][2] = (-1.0 / t2) * dt;
        m[2][3] = (1.0 / t2) * dt;
        m[3][3] = (-1.0 / t1) * dt;
        m[3][4] = (1.0 / t1) * dt;

        let mut exp_m = [[0.0_f64; 5]; 5];
        let mut term = [[0.0_f64; 5]; 5];
        for i in 0..5 {
            exp_m[i][i] = 1.0;
            term[i][i] = 1.0;
        }
        for k in 1..=12 {
            let mut next = [[0.0_f64; 5]; 5];
            for i in 0..5 {
                for j in 0..5 {
                    let mut sum = 0.0;
                    for p in 0..5 {
                        sum += term[i][p] * m[p][j];
                    }
                    next[i][j] = sum / (k as f64);
                    exp_m[i][j] += next[i][j];
                }
            }
            term = next;
        }
        let mut a = [[0.0_f64; 4]; 4];
        let mut b = [0.0_f64; 4];
        for i in 0..4 {
            for j in 0..4 {
                a[i][j] = exp_m[i][j];
            }
            b[i] = exp_m[i][4];
        }
        (a, b)
    }

    fn mat4_vec(&self, s: [f64; 4], u: f64) -> [f64; 4] {
        let mut out = [0.0_f64; 4];
        for i in 0..4 {
            out[i] = self.a_mat[i][0] * s[0]
                + self.a_mat[i][1] * s[1]
                + self.a_mat[i][2] * s[2]
                + self.a_mat[i][3] * s[3]
                + self.b_vec[i] * u;
        }
        out
    }

    /// Generates a closed-loop 2D pointing trajectory whose integer steps sum identically to `(target_dx, target_dy)`.
    pub fn plan_trajectory(
        &self,
        target_dx: i32,
        target_dy: i32,
        target_width_px: f64,
        cog_state: &CognitiveMotorState,
        rng: &mut impl MotorRng,
    ) -> Vec<PointerStep> {
        if target_dx == 0 && target_dy == 0 {
            return Vec::new();
        }
        let dist_px = ((target_dx as f64).powi(2) + (target_dy as f64).powi(2)).sqrt().max(1.0);
        let w_px = if target_width_px.is_finite() {
            target_width_px.clamp(4.0, 400.0)
        } else {
            32.0
        };
        let id = (dist_px / w_px + 1.0).log2().max(0.5);

        // Normalize spatial coordinates by 1000 px so physical constants remain scale-invariant.
        let scale = 1000.0;
        let tx = target_dx as f64 / scale;
        let ty = target_dy as f64 / scale;
        let w_norm = w_px / scale;

        // Signal-dependent noise optimal trade-off: smaller W requires cautious ballistic gain
        // and stronger velocity damping, naturally producing linear Fitts's Law & submovements.
        let caution = (w_norm / 0.032).powf(0.35).clamp(0.55, 1.35);
        let l_gain = [
            78.0 * caution,
            3.8 / caution.sqrt(),
            0.42,
            0.09,
        ];
        let k_obs_p = 0.38;
        let k_obs_v = 0.24;

        let sigma_u_eff = self.phys.signal_dep_noise_sigma_u * cog_state.pointer_noise_scale();
        let dt_ms = (self.phys.dt_s * 1000.0).round().max(4.0) as u32;
        let max_ticks = ((600.0 + 350.0 * id) / (self.phys.dt_s * 1000.0)).round() as usize;
        let max_ticks = max_ticks.clamp(24, 420);

        let mut sx = [-tx, 0.0, 0.0, 0.0];
        let mut sy = [-ty, 0.0, 0.0, 0.0];
        let mut bel_x = sx;
        let mut bel_y = sy;

        let mut obs_buf: VecDeque<([f64; 2], [f64; 2])> = VecDeque::with_capacity(self.delay_ticks + 2);
        let mut cmd_buf: VecDeque<(f64, f64)> = VecDeque::with_capacity(self.delay_ticks + 2);
        for _ in 0..self.delay_ticks {
            obs_buf.push_back(([sx[0], sx[1]], [sy[0], sy[1]]));
            cmd_buf.push_back((0.0, 0.0));
        }

        // Mild anatomical cross-axis motor coupling creates natural subtle curvature without Bezier hardcoding.
        let cross_angle = rng.next_gaussian() * 0.055;
        let mut btn_disp = 0.0_f64;
        let mut steps = Vec::with_capacity(max_ticks);
        let mut emitted_x = 0i32;
        let mut emitted_y = 0i32;

        for tick in 0..max_ticks {
            // 1. Delayed sensory observation
            let (obs_x, obs_y) = obs_buf.pop_front().unwrap_or(([sx[0], sx[1]], [sy[0], sy[1]]));
            let (u_del_x, u_del_y) = cmd_buf.front().copied().unwrap_or((0.0, 0.0));

            // 2. Delayed state belief update
            let pred_x = self.mat4_vec(bel_x, u_del_x);
            let pred_y = self.mat4_vec(bel_y, u_del_y);
            bel_x = pred_x;
            bel_y = pred_y;
            bel_x[0] += k_obs_p * (obs_x[0] - pred_x[0]);
            bel_x[1] += k_obs_v * (obs_x[1] - pred_x[1]);
            bel_y[0] += k_obs_p * (obs_y[0] - pred_y[0]);
            bel_y[1] += k_obs_v * (obs_y[1] - pred_y[1]);

            // 3. Smith predictor forward rollout across efference copy buffer
            let mut cur_bel_x = bel_x;
            let mut cur_bel_y = bel_y;
            for &(ux_hist, uy_hist) in &cmd_buf {
                cur_bel_x = self.mat4_vec(cur_bel_x, ux_hist);
                cur_bel_y = self.mat4_vec(cur_bel_y, uy_hist);
            }

            // 4. Optimal feedback control + signal-dependent noise
            let ux_cmd = -(l_gain[0] * cur_bel_x[0]
                + l_gain[1] * cur_bel_x[1]
                + l_gain[2] * cur_bel_x[2]
                + l_gain[3] * cur_bel_x[3]);
            let uy_cmd = -(l_gain[0] * cur_bel_y[0]
                + l_gain[1] * cur_bel_y[1]
                + l_gain[2] * cur_bel_y[2]
                + l_gain[3] * cur_bel_y[3]);

            let ux_coupled = ux_cmd - cross_angle * uy_cmd;
            let uy_coupled = uy_cmd + cross_angle * ux_cmd;
            let ux_exec = ux_coupled * (1.0 + sigma_u_eff * rng.next_gaussian())
                + self.phys.const_motor_noise_sigma_c * rng.next_gaussian();
            let uy_exec = uy_coupled * (1.0 + sigma_u_eff * rng.next_gaussian())
                + self.phys.const_motor_noise_sigma_c * rng.next_gaussian();

            sx = self.mat4_vec(sx, ux_exec);
            sy = self.mat4_vec(sy, uy_exec);

            // Push new delayed observation & efference copy
            obs_buf.push_back((
                [
                    sx[0] + self.phys.obs_noise_pos_sigma_p * rng.next_gaussian(),
                    sx[1] + self.phys.obs_noise_vel_sigma_v * rng.next_gaussian(),
                ],
                [
                    sy[0] + self.phys.obs_noise_pos_sigma_p * rng.next_gaussian(),
                    sy[1] + self.phys.obs_noise_vel_sigma_v * rng.next_gaussian(),
                ],
            ));
            cmd_buf.pop_front();
            cmd_buf.push_back((ux_cmd, uy_cmd));

            // Sub-pixel accumulator for integer relative mouse steps
            let cur_x = ((tx + sx[0]) * scale).round() as i32;
            let cur_y = ((ty + sy[0]) * scale).round() as i32;
            let dx = cur_x - emitted_x;
            let dy = cur_y - emitted_y;
            emitted_x = cur_x;
            emitted_y = cur_y;
            steps.push(PointerStep { dx, dy, dt_ms });

            // 5. AIF 1st-order finger click initiation when settled inside target radius
            let err_norm = sx[0].hypot(sy[0]);
            let speed_norm = sx[1].hypot(sy[1]);
            if tick >= 6 && err_norm <= (w_norm * 0.5).max(0.004) && speed_norm < 0.28 {
                btn_disp += self.phys.dt_s * (1.0 - self.phys.finger_click_stiffness_k * btn_disp);
                if btn_disp >= self.phys.click_threshold_alpha_c {
                    break;
                }
            } else {
                btn_disp = (btn_disp * 0.85).max(0.0);
            }
        }

        // Exact endpoint closure invariant: sum(dx) == target_dx && sum(dy) == target_dy
        // Phase 24 (RT-12): Spread residual > 6 px across smooth damped micro-steps (zero teleport spikes).
        let mut rem_x = target_dx - emitted_x;
        let mut rem_y = target_dy - emitted_y;
        while rem_x != 0 || rem_y != 0 {
            let step_x = rem_x.clamp(-6, 6);
            let step_y = rem_y.clamp(-6, 6);
            steps.push(PointerStep {
                dx: step_x,
                dy: step_y,
                dt_ms,
            });
            rem_x -= step_x;
            rem_y -= step_y;
        }
        steps
    }
}

/// Fail-Closed 256-bit atomic ledger tracking all currently depressed HID keys & mouse buttons.
#[derive(Debug, Default)]
pub struct PressedKeyLedger {
    bits: [AtomicU64; 4],
    mouse_buttons: AtomicU8,
    emergency_abort: AtomicBool,
}

impl PressedKeyLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mark_key_down(&self, hid_usage: u8) {
        let word = (hid_usage as usize) >> 6;
        let bit = 1u64 << ((hid_usage as usize) & 63);
        self.bits[word].fetch_or(bit, AtomicOrdering::AcqRel);
    }

    pub fn mark_key_up(&self, hid_usage: u8) {
        let word = (hid_usage as usize) >> 6;
        let bit = !(1u64 << ((hid_usage as usize) & 63));
        self.bits[word].fetch_and(bit, AtomicOrdering::AcqRel);
    }

    pub fn mark_mouse_button(&self, mask: u8, down: bool) {
        if down {
            self.mouse_buttons.fetch_or(mask, AtomicOrdering::AcqRel);
        } else {
            self.mouse_buttons.fetch_and(!mask, AtomicOrdering::AcqRel);
        }
    }

    pub fn trigger_abort(&self) {
        self.emergency_abort.store(true, AtomicOrdering::SeqCst);
    }

    pub fn clear_abort(&self) {
        self.emergency_abort.store(false, AtomicOrdering::SeqCst);
    }

    pub fn is_aborted(&self) -> bool {
        self.emergency_abort.load(AtomicOrdering::SeqCst)
    }

    /// Atomically drains all pressed HID usages and mouse button masks for guaranteed zero-stuck-key release.
    pub fn atomic_drain_all(&self) -> (Vec<u8>, u8) {
        let mut keys = Vec::new();
        for (word_idx, atom) in self.bits.iter().enumerate() {
            let mut mask = atom.swap(0, AtomicOrdering::AcqRel);
            while mask != 0 {
                let tz = mask.trailing_zeros() as usize;
                keys.push(((word_idx << 6) + tz) as u8);
                mask &= mask - 1;
            }
        }
        let buttons = self.mouse_buttons.swap(0, AtomicOrdering::AcqRel);
        (keys, buttons)
    }

    pub fn active_key_count(&self) -> u32 {
        self.bits
            .iter()
            .map(|a| a.load(AtomicOrdering::Acquire).count_ones())
            .sum()
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum ScheduledAction {
    KeyDown { key: String, hid: u8, finger_id: u8 },
    KeyUp { key: String, hid: u8, finger_id: u8 },
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct TimelineEvent {
    pub due_ns: u64,
    pub seq_id: u64,
    pub epoch: u64,
    pub action: ScheduledAction,
}

impl Ord for TimelineEvent {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap ordering: earliest due_ns first, then KeyUp before KeyDown on exact tie, then seq_id.
        other
            .due_ns
            .cmp(&self.due_ns)
            .then_with(|| {
                let self_is_up = matches!(self.action, ScheduledAction::KeyUp { .. });
                let other_is_up = matches!(other.action, ScheduledAction::KeyUp { .. });
                self_is_up.cmp(&other_is_up)
            })
            .then_with(|| other.seq_id.cmp(&self.seq_id))
    }
}

impl PartialOrd for TimelineEvent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Asynchronous priority-queue event timeline supporting true physical key rollover (`UD < 0`)
/// and `ControlAuthority::generation()` epoch fencing.
#[derive(Debug, Default)]
pub struct EventTimelineScheduler {
    heap: BinaryHeap<TimelineEvent>,
    next_seq: u64,
}

impl EventTimelineScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Schedules independent `KeyDown` at `down_ns` and `KeyUp` at `down_ns + hold_ns`.
    /// When `next_down_ns < prev_up_ns`, true physical key rollover (`UD < 0`) occurs naturally.
    pub fn schedule_keystroke(
        &mut self,
        key: String,
        hid: u8,
        finger_id: u8,
        down_ns: u64,
        hold_ns: u64,
        epoch: u64,
    ) {
        let s1 = self.next_seq;
        self.next_seq += 1;
        let s2 = self.next_seq;
        self.next_seq += 1;

        self.heap.push(TimelineEvent {
            due_ns: down_ns,
            seq_id: s1,
            epoch,
            action: ScheduledAction::KeyDown {
                key: key.clone(),
                hid,
                finger_id,
            },
        });
        self.heap.push(TimelineEvent {
            due_ns: down_ns.saturating_add(hold_ns),
            seq_id: s2,
            epoch,
            action: ScheduledAction::KeyUp {
                key,
                hid,
                finger_id,
            },
        });
    }

    /// Pops the next due event while enforcing `ControlAuthority::generation()` and `PressedKeyLedger` abort fences.
    pub fn pop_authorized(
        &mut self,
        authority: &ControlAuthority,
        ledger: &PressedKeyLedger,
    ) -> Option<TimelineEvent> {
        if ledger.is_aborted() || !authority.is_active() {
            self.heap.clear();
            return None;
        }
        let current_gen = authority.generation();
        while let Some(ev) = self.heap.pop() {
            if ev.epoch == current_gen {
                return Some(ev);
            }
        }
        None
    }

    pub fn len(&self) -> usize {
        self.heap.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    pub fn clear(&mut self) {
        self.heap.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn niw_shrinkage_converges_continuously_from_prior_to_data() {
        let priors = BiomechPriors::default();
        let mut stats = NiwSufficientStats::default();
        let (mu0, _, _) = stats.posterior_predictive(
            priors.class_mu_cross_hand,
            priors.kappa_0,
            priors.nu_0,
            priors.psi_0_2x2,
        );
        assert!((mu0[0] - priors.class_mu_cross_hand[0]).abs() < 1e-9);

        for _ in 0..200 {
            stats.observe([-2.50, -2.10]);
        }
        let (mu_post, _, _) = stats.posterior_predictive(
            priors.class_mu_cross_hand,
            priors.kappa_0,
            priors.nu_0,
            priors.psi_0_2x2,
        );
        assert!((mu_post[0] - (-2.50)).abs() < 0.05);
        assert!((mu_post[1] - (-2.10)).abs() < 0.05);
    }

    #[test]
    fn cognitive_state_remains_bounded_over_long_session() {
        let mut state = CognitiveMotorState::new(CognitiveDriftParams::default());
        let mut rng = SplitMixRng::new(42);
        for _ in 0..10_000 {
            state.propagate(1.5, &mut rng);
        }
        for j in 0..3 {
            let bound = 4.0 * state.params.stationary_std_log[j] + 1e-6;
            assert!(state.z[j].abs() <= bound);
        }
    }

    #[test]
    fn async_timeline_produces_true_rollover_and_zero_stuck_keys_under_chaos() {
        let auth = ControlAuthority::new();
        let ledger = PressedKeyLedger::new();
        let mut rng = SplitMixRng::new(1337);

        for trial in 0..1_000 {
            let _ = auth.arm();
            ledger.clear_abort();
            let epoch = auth.generation();
            let mut sched = EventTimelineScheduler::new();
            // Schedule overlapping cross-hand keystrokes (K1: 0..120ms, K2: 75..185ms -> UD = -45ms).
            sched.schedule_keystroke("a".into(), 0x04, 0, 0, 120_000_000, epoch);
            sched.schedule_keystroke("j".into(), 0x0D, 6, 75_000_000, 110_000_000, epoch);

            let first = sched.pop_authorized(&auth, &ledger).unwrap();
            let second = sched.pop_authorized(&auth, &ledger).unwrap();
            assert!(matches!(first.action, ScheduledAction::KeyDown { hid: 0x04, .. }));
            assert!(matches!(second.action, ScheduledAction::KeyDown { hid: 0x0D, .. }));
            ledger.mark_key_down(0x04);
            ledger.mark_key_down(0x0D);
            assert_eq!(ledger.active_key_count(), 2);

            // Inject random mid-rollover physical interrupt or explicit disarm on every trial.
            if trial % 2 == 0 || rng.next_unit() < 0.5 {
                auth.human_input(10.0 + trial as f64);
                ledger.trigger_abort();
            } else {
                let _ = auth.disarm();
            }
            let (drained, _) = ledger.atomic_drain_all();
            assert_eq!(drained.len(), 2);
            assert_eq!(ledger.active_key_count(), 0);
            assert!(sched.pop_authorized(&auth, &ledger).is_none());
            let _ = auth.disarm();
        }
    }

    #[test]
    fn closed_loop_pointer_preserves_exact_integer_sum_invariant() {
        let ctrl = ClosedLoopPointerController::new(PointerPhysicsParams::default());
        let cog = CognitiveMotorState::new(CognitiveDriftParams::default());
        let mut rng = SplitMixRng::new(2026);
        for (dx, dy, w) in [(420, 180, 24.0), (-310, 95, 16.0), (85, -240, 48.0)] {
            let steps = ctrl.plan_trajectory(dx, dy, w, &cog, &mut rng);
            let sum_x: i32 = steps.iter().map(|s| s.dx).sum();
            let sum_y: i32 = steps.iter().map(|s| s.dy).sum();
            assert_eq!(sum_x, dx);
            assert_eq!(sum_y, dy);
            assert!(!steps.is_empty());
        }
    }
}
