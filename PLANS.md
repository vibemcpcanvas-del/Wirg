# PLANS.md

Living execution plan (ExecPlan) for phased, human-gated development of the `7월 22일.py` Adaptive Runner project.

## Phase Roadmap
1. **Phase 00 — Repository Foundation** (`harness/build/phase-00-repository-foundation.md`)
   - Objective: Lock down workspace harness, `.codex/config.toml`, `.codex/rules/default.rules`, deterministic verification script, pre-commit gate, and staged baseline `7월 22일.py`.
   - Status: `Complete`
2. **Phase 01 — Baseline Audit, Safe Mocking & Characterization Tests** *(Add phase file only after Phase 00 passes and Phase 01 is approved)*
   - Objective: Audit `7월 22일.py` concurrency, Tk cross-thread calls, `torch.load` handling, and OS-hook guards; establish isolated mock-backed characterization tests via Red -> Green -> Refactor -> Verify.
3. **Phase 02 — Modular Refactoring & Safety Hardening** *(Add phase file only after Phase 01 passes)*
   - Objective: Separate environment, Dual-Stream DQN agent, OS sensor/controller adapters, and overlay UI into testable modules with fail-closed invariants.
