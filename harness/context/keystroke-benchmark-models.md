# Keystroke Dynamics Multi-Benchmark Models

> Five orthogonal bot-detection benchmarks derived from academic literature.
> The mutation engine must keep all five metrics in their **human band**
> while ensuring no metric converges to any single threshold boundary.

## B1 — Distribution Shape (Log-Normal IKI)

**Sources**: CMU Keystroke Dataset (Killourhy & Maxion 2009), Aalto University large-scale study (Dhakal et al. 2018), KeyRecs DTU dataset.

| Metric | Human Band | Bot Signature |
|---|---|---|
| IKI distribution | Log-normal, positive skew | Dirac delta / near-zero skew |
| Raw-flight skewness | 0.15 – 2.0 | < 0.15 or excessively heavy-tailed |
| Log-space normality | Lilliefors-style `sqrt(N) * KS <= 1.50` | Poor normal fit |

**Detection**: Convert positive flight times to `ln(flight_ms)`, fit mean and standard deviation on
that same window, compute the fitted-normal KS distance, and retain raw-flight skewness as a
separate positive-skew signal. The KS statistic is reported as `sqrt(N) * KS`; it is a
Lilliefors-style diagnostic because the normal parameters are estimated from the window.

## B2 — Variance Floor and Ceiling

**Sources**: Monrose & Rubin (2000) keystroke authenticators, Acien et al. (2021) TypeNet.

| Metric | Human Band | Bot Threshold |
|---|---|---|
| σ_flight | > 8 ms and < 450 ms | < 8 ms or > 450 ms |
| σ_dwell | > 5 ms | < 5 ms |
| CV_intervals | > 0.08 and ≤ 0.85 | ≤ 0.08 or > 0.85 |
| Dwell minimum | > 20 ms | ≤ 20 ms consistently → programmatic |
| Flight cluster | dispersed | 90%+ under 10 ms → immediate bot |

**Detection**: On a window with at least the configured minimum sample count, compute both lower
and upper variance margins. Excessive variability is a failure mode too; a high CV or flight
standard deviation cannot earn a high score merely by clearing the variance floor.

## B3 — Autocorrelation Decay and Spectral Periodicity

**Sources**: Gonzalez & Bhatt (2019) temporal keystroke modeling, rhythm analysis in music cognition (Wing & Kristofferson 1973).

| Metric | Human Band | Bot Signature |
|---|---|---|
| lag-1 autocorrelation R(1) | 0.05 – 0.45 | ≈ 0.0 (pure random) or > 0.85 (locked loop) |
| Periodic peak max R(τ>1) | < 0.55 | > 0.6 (repeating cycle) |
| Normalized non-DC spectral peak | < 0.45 | concentrated repeating frequency |

**Detection**: Compute lag-1 through `N/2` ACF values on the centered IKI series, then compute
the normalized DFT power at every non-DC frequency. A report uses the larger evidence from long-lag
ACF and spectral concentration, so cycles longer than eight samples remain visible.

## B4 — Entropy Analysis

**Sources**: Bergadano et al. (2002) user authentication, production anti-cheat feature pipelines (rolling 60s windows).

| Metric | Human Band | Bot Signature |
|---|---|---|
| Interval entropy H(Δt) | 2.0 – 4.0 bits | < 2.0 or > 4.0 |
| Action entropy H(action) | > 0.3 nats (when ≥2 distinct keys) | ≤ 0.3 → concentrated action stream |

**Detection**: Bin intervals into 16 fixed logarithmic bins spanning 40–2500 ms, with underflow
and overflow assigned to the edge bins. The mathematical upper bound is `log2(16) = 4.0` bits.
When at least two actions are present, action entropy is included in the margin and danger flags.

## B5 — Biomechanical Plausibility

**Sources**: Flash & Hogan (1985) minimum-jerk, Fitts' Law, Salthouse (1986) typing proficiency.

| Metric | Human Band | Violation |
|---|---|---|
| Dwell range | > 20 ms and ≤ 480 ms | Outside range |
| Flight range | 85 – 2800 ms | Outside range |
| Flight ~ QWERTY distance | Spearman ρ ≥ 0.15 | ρ < 0.1 (no distance effect) |
| Dwell-flight correlation | mild negative in [−0.5, −0.05] | 0 or strongly positive |

**Detection**: Compute Spearman ρ(distance, flight) over N≥12 pairs with at least three distinct
distances, and compute Pearson dwell-flight correlation over the same aligned press-to-press window.
Both correlations contribute to `min_margin`, danger flags, and the human-likeness score when their
telemetry is available.

---

## Multi-Benchmark Mutation Strategy

The mutation engine receives a proposed `(dwell_ms, flight_ms)` and the current sliding window history.
For each benchmark B_i it computes a **margin** = distance to the nearest accepted-band boundary /
safe range. Lower and upper boundaries are both represented where a metric has both bounds.

The benchmark report also carries `insufficient_data`. A window shorter than the configured
minimum is diagnostic only: it has `all_human_band = false` and a negative sentinel margin, so an
empty margin list cannot be mistaken for a successful human-band result.

Perturbation intensity is a smooth function of the current minimum margin. As the margin approaches
the boundary, the log-normal perturbation becomes wider; safe samples still receive only gentle
variation. During the first eight samples, a smaller coupled log-normal perturbation is used while
the report is marked insufficient.

When the margin is near a threshold:
1. Identify which direction to push (increase variance, adjust skewness, break autocorrelation pattern, etc.)
2. Apply a **targeted perturbation drawn from a log-normal distribution** (not Gaussian — to maintain B1 compliance)
3. Re-check all five benchmarks with the perturbed sample
4. Keep the dwell and flight perturbations mildly anti-correlated.

**Key invariant**: The perturbation must NEVER push one benchmark into its danger zone while fixing another.
The key invariant is checked by evaluating each candidate against the complete report before accepting it.