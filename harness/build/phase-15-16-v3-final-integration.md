# Phase 15–16: Adaptive Runner v3.0 Final — Full Runtime Integration, Self-Calibration Governance & Unified CI Release Gate

- **Baseline:** `adaptive-runner-v3.1.0-phase-b`
- **Target Release:** `adaptive-runner-v3.2.0-final`

## Phase 15 — Full Runtime Integration
1. **`HumanMotorEngine` Live `FailSafeMotorPolicy` Wiring (`motor.rs`)**:
   - Replaces direct `EmpiricalBayesBctPolicy` ownership with `FailSafeMotorPolicy` (`PureRustMtppBackend` primary + `EmpiricalBayesBctPolicy` fail-safe).
   - Exposes `load_neural_artifact(&mut self, bytes: &[u8], manifest: NeuralPolicyManifest)` with pure-Rust FIPS 180-4 SHA-256 digest verification prior to activation.
   - Exposes `set_human_sample_count(u64)` and passive read-only `policy_stats() -> PolicyObservabilityStats`.
2. **`ArProfV2` Atomic Promotion & `.prev` Rollback (`habit_profiler.rs`)**:
   - `ArProfV2::atomic_promote(target, candidate)` verifies `verify_integrity()`, archives the previous profile to `<target>.prev`, writes atomically via temp file + rename, and rejects tampered payloads fail-closed.
3. **Rust E2E Integration Coverage (`tests/e2e_safety_and_motor.rs`)**:
   - Verifies live `HumanMotorEngine` Cold-Start → Warm-Start neural transition + 450 µs circuit breaker fallback, `ArProfV2` v1→v2 migration + SHA-256 tamper rejection + atomic promotion, and True Rollover `EventTimelineScheduler` + `PressedKeyLedger` zero-stuck-key preemption.

## Phase 16 — Offline Self-Calibration & Unified CI Release Gate
1. **Offline Self-Calibration Worker (`scripts/self_calibrate_v3.py`)**:
   - Orchestrates ISOC pointer identification, 16-D FiLM / Rank-4 LoRA adaptation, Gate G8/G9 checks, and atomic SHA-256 signed artifact promotion with `.prev` rollback backup.
2. **GitHub Actions CI Workflow (`.github/workflows/ci-motor-v3-gate.yml`)**:
   - Automates `verify_workspace.py --strict`, `audit_magic_numbers.py`, Python Phases 12–16 unit suites, offline self-calibration & evaluation gates, and `cargo test`.
3. **Single-Command Batch Verification (`scripts/run_all_v3_gates.py`)**:
   - Runs every Python & contract gate in one command (`--with-cargo` optionally runs `cargo test` in `desktop/src-tauri`).
