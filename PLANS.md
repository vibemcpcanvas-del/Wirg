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
   - Status: `Complete` on `phase-03-two-track-statistical-hardening`; contract: `harness/build/phase-03-two-track-statistical-hardening.md`.
   - Tracking: 55 automated tests pass. Both CLI help entrypoints exit 0. The external temporary-directory smoke completed simulation, model fitting, separate-session audit, and replay with valid JSON artifacts and all zero exit codes. Final workspace-verifier and diff-check results are recorded in `harness/build-log.md`.
5. **Phase 04 — User Keymap and Delivery**
   - Objective: Add validated immutable keymaps across CLI, adapters, and sensors, report replayed-trace integrity metrics, and document offline and live-mode boundaries.
   - Status: `Complete` on `phase-04-user-keymap-and-delivery`; contract: `harness/build/phase-04-user-keymap-and-delivery.md`.
6. **Phase 05 — Verification Simulator Delivery**
   - Objective: Deliver a standalone deterministic I/O simulator and IPC layer, an end-user adaptive keymap and verification studio, sandbox CLI integration, and user documentation.
   - Status: `Complete` on `phase-05-verification-simulator-delivery`. Parts 1A/1B, 2A, and 2B are verified. Delivery contract and evidence: `harness/build/phase-05-verification-simulator-delivery.md` and `harness/build-log.md`.
7. **Phase 06 — User-Defined Input Rules & Safe Humanistic Selection**
   - Objective: Add validated key-selection and per-key timing rules to the existing authorized decision and dispatch path, with conditional applicability and behavior-model timing subordinate to refresh constraints.
   - Status: `Complete` on `phase-06-custom-rules-policy`. Implementation contract and observed tests, CLI smoke, strict verifier, and diff-check evidence: `harness/build/phase-06-custom-rules-policy.md` and `harness/build-log.md`.

## Tauri v2 Consumer Desktop Track (Modern Black)
8. **Phase 07 — UX Design & Modern Black Visual Direction** (`harness/build/phase-07-modern-black-ux-design.md`)
   - Objective: Define an approachable, clutter-free Modern Black desktop UX replacing the legacy Tkinter studio: `Adapters & Observers` live connection tiles, minimalist `Keyboard ↔ Target Window` bidirectional signal view, compact `Behavior Rules` pills, smooth sliding `Input Queue`, and monochrome approval-gated `Assistant` drawer.
   - Status: `Complete` (design locked by stakeholder).
9. **Phase 08 — Tauri v2 App Scaffold & Rust Data Compatibility Layer** (`harness/build/phase-08-tauri-v2-core-scaffold.md`)
   - Objective: Scaffold `desktop/` (Tauri v2 + React/TypeScript/Tailwind Modern Black UI) and implement Rust `rules.rs`, `project_store.rs`, and `commands.rs` with 100% compatibility for `.adaptive-runner/projects/` and `keymap.json` / `input_rules` schemas.
   - Status: `Complete` (verified via Linux & Windows CI `cargo test` and frontend production build).
10. **Phase 09 — Rust Safety Core & Win32 High-Precision I/O Engine** (`harness/build/phase-09-rust-safety-core-io.md`)
    - Objective: Port `ControlAuthority`, `IntegrityCritic`, and `CircuitBreaker` to Rust; implement `windows-rs` focus/bounds observer, human-takeover input hook, and high-precision timer `SendInput` dispatcher behind mockable traits.
    - Status: `Complete` (verified via OS boundary parity tests, `native-io` check, and 4-thread concurrency stress tests).
11. **Phase 10 — Human-Like Motor Engine (Calibration, Contextual Timing & Pointer Curves)** (`harness/build/phase-10-human-motor-engine.md`)
    - Objective: Replace hardcoded calibration samples with in-app user rhythm recording, contextual key-transition timing, key rollover, and minimum-jerk pointer trajectories.
    - Status: `Complete` (extended with Empirical-Bayes neural timing head adaptation and 10k-step soak test).
12. **Phase 11 — Natural-Language Rule Assistant & Optional Advanced Blueprint View** (`harness/build/phase-11-assistant-keyring.md`)
    - Objective: Connect Rust `reqwest` LLM assistant with OS keyring API-key storage (`keyring`), approval-gated rule previews, and an optional collapsible Blueprint graph view.
    - Status: `Complete` (verified via Rust unit tests and OpenAPI↔Rust↔TS contract parity).
13. **Phase 12 — Standalone Windows Installer Packaging & Verification Gate** (`harness/build/phase-12-windows-packaging-and-tests.md`)
    - Objective: Package a Python-free single Windows `.exe` / `.msi` installer via Tauri bundler and complete end-to-end verification against `io_simulator`.
    - Status: `Complete` (NSIS `.exe`, MSI `.msi`, and `SHA256SUMS.txt` published via `Wirg` `v3.4.0-rc.1`).

## v3.4.0 Native Core, Self-Calibration & Wirg Governance Track
14. **Phase 13–25 — Motor v3, Hub v3.3, Red-Team Hardening & Native `adaptive-core` (`M1–M3`)**
    - Objective: Split pure OS/GUI-free `crates/adaptive-core`, port offline self-calibration / atomic `.prev` rollback / FIPS 180-4 SHA-256 / natural-log PSI drift monitor to native Rust, eliminate all Linux & Windows compiler warnings, and add bounded Wirg synchronous idle guard (`scripts/wirg_idle_guard.py`) with Fallback Recursion and 3-state Circuit Breaker.
    - Status: `Complete` (verified via 124/124 Rust tests, 18/18 v3 gates, 7/7 `wirg_idle_guard` tests, and green Linux/Windows CI on `Wirg`).
15. **M4 — Physical Windows QA & Canonical Stable Promotion (`K-10`, `K-14`, `K-11`)**
    - Objective: Execute physical Windows UI/Hub/auto-load verification (`K-10`) and real USB HID / Win32 long-run stability verification (`K-14`) using `Wirg` `v3.4.0-rc.1`, then promote to canonical `adaptive-runner` Stable release (`K-11`, HITL approval required).
    - Status: `In Progress` (`K-15` automated release workflow & `Wirg` `v3.4.0-rc.1` published; awaiting physical Windows QA results).
