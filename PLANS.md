# PLANS.md

Living execution plan (ExecPlan) for phased, human-gated development of the `7월 22일.py` Adaptive Runner project.

## Phase Roadmap
1. **Phase 00 — Repository Foundation** (`harness/build/phase-00-repository-foundation.md`)
   - Objective: Lock down workspace harness, `.codex/config.toml`, `.codex/rules/default.rules`, deterministic verification script, pre-commit gate, and staged baseline `7월 22일.py`.
   - Status: `Complete`
2. **Phase 01 — Baseline Audit, Safe Mocking & Characterization Tests**
   - Objective: Audit `7월 22일.py` concurrency, Tk cross-thread calls, `torch.load` handling, and OS-hook guards; establish isolated mock-backed characterization tests via Red -> Green -> Refactor -> Verify.
   - Status: `Complete` on `phase-01-baseline-audit-mocking`; contract: `harness/build/phase-01-baseline-audit-mocking.md`. Baseline remains canonical and unmodified.
3. **Phase 02 — Modular Refactoring & Safety Hardening**
   - Objective: Separate pure environment and learning logic, capability-based OS sensor/controller adapters, presentation, authority, and the entrypoint while preserving the characterized behavioral baseline.
   - Status: `Complete` on `phase-02-modular-refactoring`; contract: `harness/build/phase-02-modular-refactoring.md`.
   - Tracking: modular implementation and regression tests are complete. Observed verification output and the Proven vs Unproven / Fail-Closed table are recorded in `harness/build-log.md`.
4. **Phase 03 — Two-Track Statistical Hardening**
   - Objective: Add an offline CLI, empirical behavior fitting and held-out evaluation, behavioral-integrity diagnostics and calibration, bounded telemetry/state adapters, tagged Win32 adapters, and versioned shadow-validated checkpoint recovery while preserving Phase 02 safety gates.
   - Status: `Complete on phase-03-two-track-statistical-hardening`; contract: `harness/build/phase-03-two-track-statistical-hardening.md`.
   - Tracking: 55 automated tests pass. Both CLI help entrypoints exit 0. The external temporary-directory smoke completed simulation, model fitting, separate-session audit, and replay with valid JSON artifacts and all zero exit codes. Final workspace-verifier and diff-check results are recorded in `harness/build-log.md`.
5. **Phase 04 — User Keymap and Delivery**
   - Objective: Add validated immutable keymaps across CLI, adapters, and sensors, report replayed-trace integrity metrics, and document offline and live-mode boundaries.
   - Status: Complete on phase-04-user-keymap-and-delivery; contract: harness/build/phase-04-user-keymap-and-delivery.md.
6. **Phase 05 — Verification Simulator Delivery**
   - Objective: Deliver a standalone deterministic I/O simulator and IPC layer, an end-user adaptive keymap and verification studio, sandbox CLI integration, and user documentation.
   - Status: Complete on phase-05-verification-simulator-delivery. Parts 1A/1B, 2A, and 2B are verified. Delivery contract and evidence: harness/build/phase-05-verification-simulator-delivery.md and harness/build-log.md.
7. **Phase 06 — User-Defined Input Rules & Safe Humanistic Selection**
   - Objective: Add validated key-selection and per-key timing rules to the existing authorized decision and dispatch path, with conditional applicability and behavior-model timing subordinate to refresh constraints.
   - Status: Complete on `phase-06-custom-rules-policy`. Implementation contract and observed tests, CLI smoke, strict verifier, and diff-check evidence: `harness/build/phase-06-custom-rules-policy.md` and `harness/build-log.md`.
