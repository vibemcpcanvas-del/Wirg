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
