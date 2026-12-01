# Adaptive Runner v3.4.0 — VM Session Handoff & Recovery State

This document captures the exact verified state of the development & QA VM session so the entire workspace, toolchain, and backlog can be resumed from scratch on any fresh VM or CI runner without losing context.

## 1. Verified Project State (`v3.4.0`)
- **Base Commit (`main`)**: `337b21f` (`origin/phase-07-12-tauri-v2`, v2.4.1)
- **Current Feature Branch**: `phase-21-25-v3.4.0`
- **Completed Phases**:
  - **Phase 13–16 (Motor v3)**: `motor_v3.rs`, `motor_onnx.rs`, `adaptive_runner/train_mtpp.py`, `scripts/calibrate_pointer_isoc.py`, `scripts/eval_v3_gate.py`, `scripts/export_mtpp_artifact.py`, `scripts/self_calibrate_v3.py`.
  - **Phase 17–20 (Hub v3.3)**: `provenance.rs`, `arlog_store.rs`, `habit_profiler.rs`, `hub_contract.rs`, `rt_affinity.rs`, `security_io.rs`, `docs/openapi-v3.3.json`, `HubControlStrip.tsx`, `CadenceMonitorPanel.tsx`, `RibbonMenu.tsx`.
  - **Phase 21–25 (Red-Team v3.4 Hardening, RT-01–RT-31)**:
    - Monotonic clock (`monotonic_secs()` / `monotonic_ms()`), `ProvenanceBarrier` (`DRAINING_WATCHDOG_MS = 1500`), isolated `SAFETY_SIGNAL_TX` + `ATOMIC_EMERGENCY_SHUTDOWN`, `catch_unwind` on FFI callbacks, `RIDEV_DEVNOTIFY` + `WM_INPUT_DEVICE_CHANGE`.
    - Coalesced 4 Hz `collector://state` emitter, `state_seq` monotonic snapshot fencing (`lastSnapshotSeqRef`), `async fn` + `spawn_blocking` commands, strict CSP in `tauri.conf.json`, 8 MiB vision frame cap + loopback-only URL.
    - BCT 4,096 context cap, smooth `<= 6px/step` E-LQG closure, ONNX 60s Half-Open recovery probe, `SerialPortTransport` atomic `alive` latch & non-reentrant `fail_link()`.
    - Fail-Closed empty `artifact_sha256` rejection, `np.isfinite` check in `from_armtpp_bytes`, string/escape-aware JSON extraction in `llm_chat.py`, `tests/test_phase21_25_v3_4.py`.
- **Master Audit Report**: `docs/architecture-redesign-v3.4-final.md` (12 Red-Team rounds, `RT-01`–`RT-31`, 60 metrics & 78 `file:line` anchors verified 1:1).

## 2. Verified Gate & Build Results
- **Rust (`cargo test`)**: **109/109 PASS** (99 unit tests + 10 E2E integration tests, 0 failures; `rustc 1.100.1` / `cargo 1.100.1`).
  - Remaining Linux-only warnings: 7 pre-existing `#[cfg(target_os = "windows")]` cross-platform warnings in `runner.rs` and `win32_io.rs`, plus 1 optional dependency `rdev` manifest warning. Zero warnings in Phase 21–25 code.
- **Frontend (`npm run build`)**: **PASS** (`tsc && vite build`, `vite v6.4.6`, 1,583 modules transformed, 0 errors, `140` packages).
- **Unified Gate (`python3 scripts/run_all_v3_gates.py --with-cargo --with-frontend`)**: **15/15 PASS** (13 Python/contract/statistical gates + Frontend Build + Rust Cargo Test).

## 3. One-Command Fresh VM Recovery
Run the bootstrap script from the repository root on any Debian/Ubuntu Linux VM:

```bash
bash scripts/bootstrap_linux_vm.sh
```

Optional flags:
- `--with-win-target`: Also installs `x86_64-pc-windows-gnu` for Windows cross-compilation checks.
- `--skip-gates`: Installs system libraries, Rust/Cargo, and `desktop/node_modules` without running the full 15-gate suite.

### Known VM Environment Notes
- **`/tmp` mounted `noexec`**: Always set `TMPDIR="$HOME/tmp"` before running `rustup` or `cargo test` if `/tmp` is `noexec`. `bootstrap_linux_vm.sh` handles this automatically.
- **Secrets**: `.env` is ignored by `.gitignore` and is never committed or bundled.

## 4. Next Backlog (Linux ↔ Windows Parity & Autonomous QA)
1. **Windows Cross-Compilation Check**: Install `x86_64-pc-windows-gnu` and run `cargo check --target x86_64-pc-windows-gnu` so every `#[cfg(target_os = "windows")]` block is type-checked on Linux.
2. **Zero-Warning Cross-Platform Cleanup**: Gate or refactor the 7 Linux `cfg(windows)` warnings in `runner.rs` and `win32_io.rs`.
3. **Platform-Neutral State Machines**: Move remaining business logic inside `#[cfg(target_os = "windows")]` (`handle_raw_input_event`, `process_human_input`, raw-input device change handling) behind platform-neutral traits so Linux tests and Windows runtime execute identical logic.
4. **Cargo Workspace Split (Optional)**: Split pure core modules into `crates/adaptive-core` so core unit/E2E tests compile without GTK/WebKit2GTK on Linux.
5. **Windows CI Verification**: Trigger `.github/workflows/ci-tauri-v2.yml` and `.github/workflows/ci-motor-v3-gate.yml` on `windows-latest` once pushed to GitHub.
