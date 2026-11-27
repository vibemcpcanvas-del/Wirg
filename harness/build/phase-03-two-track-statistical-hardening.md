# Phase 03: Two-Track Statistical Hardening

- **Status:** `Complete`
- **Branch:** `phase-03-two-track-statistical-hardening` (branched from `phase-02-modular-refactoring`)
- **Baseline:** Modular runner and behavioral invariants from Phase 02
- **Approval:** Explicitly authorized by the user for Phase 03

## Contract

Add an offline research and replay CLI around two independently testable statistical tracks. The behavior track fits empirical action timing and movement features. The integrity track detects behavioral collapse and validates window-level separation on labeled traces. Preserve the Phase 02 authority, state validation, checkpoint, and GUI/OS adapter boundaries. Keep live hooks and GUI startup outside automated verification.

## Invariants and Acceptance

- Preserve the baseline model and environment dimensions, 10 Hz observation cadence, action timing, authorized Armed-step dispatch and learning, human takeover, and fail-closed shutdown behavior. Human overrides do not synthesize task reward.
- Record bounded, JSONL-serializable telemetry with monotonic event attribution. Runner-generated Win32 events retain input markers. External state observations require 14 finite values and reject missing, stale, future, or invalid data before dispatch or learning.
- Fit seeded empirical distributions for dwell, inter-action interval, velocity, and jerk. Keep sampling reproducible. Held-out evaluation requires explicit non-empty session identifiers and rejects overlap with the model's training sessions. Group splitting supports session or participant boundaries.
- Calculate KS statistics, quantile errors, and bootstrap intervals for behavior distributions. Integrity metrics cover fixed/periodic cadence, action entropy, unavailable state, lock/step jitter, and model divergence. Windowed distinguishability reports AUROC, average precision, Brier score, and false-alarm rate. Average precision groups equal-score thresholds so tied samples do not depend on input ordering.
- Keep circuit-breaker trips fail-closed until an operator arms or toggles the runner. Validate versioned checkpoint state in isolated models before shadow application, preserve optimizer and RNG state, roll back invalid training state, and retain legacy weights-only loading compatibility.
- Provide `sim`, `fit`, `audit`, and `replay` offline entrypoints through `python -m adaptive_runner` and the compatibility script. `audit` requires a fitted model whose training sessions are separate from its audit trace. Keep `live` gated by explicit confirmation, an exact authorized window title, a model, and Windows.
- Automated tests mock operating-system and GUI boundaries. The Phase 03 suite plus regressions passes with `python -B -m pytest tests/ -v -p no:cacheprovider`. Both CLI help entrypoints exit zero. Run a real non-live `sim` / `fit` / `audit` / `replay` chain in a disposable directory outside the repository, inspect generated artifacts and exit codes, and remove the directory.

## Red -> Green -> Refactor -> Verify

1. **Red:** Add focused coverage for atomic authority toggles, tagged event attribution, telemetry-derived features, stale external state, Win32 API prototypes and adapters, empirical model evaluation, integrity metrics, checkpoint shadow validation, CLI chaining, and truthful held-out evaluation.
2. **Green:** Implement offline CLI modes, empirical behavior sampling, integrity analysis and calibration, state/telemetry adapters, tagged Win32 sensor/controller boundaries, and versioned checkpoint recovery. Reject overlapping held-out sessions and calculate tie-grouped average precision.
3. **Refactor:** Preserve Phase 02 application contracts, keep optional OS hooks behind explicit adapters, and make fitting distinct from audit evaluation so training samples are not presented as held out. The compatibility script forwards CLI arguments without starting live input or GUI hooks on import.
4. **Verify:** Run the full pytest suite, both CLI help commands, and the real non-live mode chain. Then run `python -B scripts/verify_workspace.py --strict --json`, `python -B scripts/verify_workspace.py --strict`, and `git diff --check`. Record only observed results in `harness/build-log.md`.

## Unproven Live Scope

No live keyboard/mouse hooks, Win32 input injection, external state source, Tk window, or GUI event loop was started. Hardware timing, focus races, Windows hook delivery, and platform GUI behavior remain unverified. Simulator and internal labeled-trace metrics demonstrate software behavior only. Real human/mechanical data, independent population-level calibration, and compatibility with an existing user checkpoint were not exercised.
