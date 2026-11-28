# Phase 12 — Standalone Windows Installer Packaging & Verification Gate

**Status:** `In Progress` (Integration test suite, cross-layer Python contract tests, and Windows NSIS/MSI release script added; local Windows `cargo test` + `tauri build` execution pending on target host)

## Objective

Provide automated Rust integration tests (`e2e_safety_and_motor.rs`), Python-Rust cross-layer contract parity tests (`tests/test_phase12_tauri_v2_contract.py`), and a one-command Windows release build script (`desktop/scripts/build_windows_release.ps1`) that runs tests before bundling `.exe`/`.msi` installers.

## Contract

- `desktop/src-tauri/tests/e2e_safety_and_motor.rs` verifies Python JSON compatibility, human-takeover revocation, fail-closed `IntegrityCritic` + `CircuitBreaker`, calibrated `HumanMotorEngine` + exact curved pointer trajectory, and assistant rule validation.
- `tests/test_phase12_tauri_v2_contract.py` verifies manifest consistency, IPC handler registration parity between `client.ts` and `lib.rs`, `KeymapConfig` field parity between Python and Rust, and release-script test gating.
- `desktop/scripts/build_windows_release.ps1` executes `cargo test`, `npm run build`, and `npm run tauri build` in strict order.
