# Adaptive Runner v3.3 Task Breakdown (Phase 17–20)

- **Baseline:** `adaptive-runner-v3.2.1-final` (12/12 gates PASS, 105/105 Rust tests PASS)
- **Target Release:** `adaptive-runner-v3.3.0`
- **Design Rule:** Every task unit is independently verifiable, preserves zero-warning Rust builds, and never breaks existing Phase 12–16 gates.

## Phase 17 — Input Provenance & Zero Self-Contamination
- **T1. `EventProvenance` & 4-State Barrier (`desktop/src-tauri/src/provenance.rs`)**
  - Implement `EventProvenance::{HumanPhysical, SyntheticSoftware, SyntheticHid}` and deterministic 4-state collector gate (`Armed → Draining → DisarmedClean → HumanCollectable` with `>= 500 ms` post-synthetic cooldown + residual `KeyUp` drain).
  - Implement `VerifiedHumanInput` newtype so `HabitProfilerService` can only ingest verified human events at compile time.
  - **Gate:** Unit tests proving 0% contamination across `SendInput`, USB HID echo, rapid Arm/Disarm bursts, and delayed `KeyUp` (< 500 ms).
- **T2. `Collector` / `Runner` Telemetry Stream Separation (`lib.rs`, `runner.rs`, `habit_profiler.rs`)**
  - Route `runner://tick` (synthetic output cadence) strictly to passive `CadenceMonitor` and `collector://stats` (verified human samples) strictly to `HabitProfilerService`.
  - Decouple global hook ingestion from `RunnerRuntime::start()` so `Collector` collects in background without arming `Runner`.
  - **Gate:** `Runner` Disarmed + `Collector` Enabled records human samples; `Runner` Armed records 0 training samples in `HabitProfilerService`.

## Phase 18 — Win32 Security I/O & Windows 11 24H2 RT Affinity
- **T3. TOCTOU-Free Protected DACL File Writer (`desktop/src-tauri/src/security_io.rs`)**
  - Integrate Track 2 (`windows-sys` dynamic User SID `D:P(A;;FA;;;{sid})(A;;FA;;;SY)`, `Vec<u64>` alignment, `CREATE_NEW` + `TempFileGuard`, `FlushFileBuffers` + `MoveFileExW` retry) with cross-platform Unix `0600` atomic fallback.
  - Wire into `ArProfV2::atomic_promote` and `runtime.json` persistence.
  - **Gate:** Cross-platform unit tests + Windows `icacls` check (no `(I)` inheritance, User + SYSTEM only).
- **T4. Windows 11 24H2 Timer Throttling Disable & P-Core Pinning (`desktop/src-tauri/src/rt_affinity.rs`)**
  - Integrate Track 3 (`SetProcessInformation(ProcessPowerThrottling)` + `GetSystemCpuSetInformation` dynamic P-core `SetThreadSelectedCpuSets` with `min_eff == max_eff` safe fallback).
  - **Gate:** Unit tests verifying safe fallback on non-hybrid/VM/Linux hosts + zero warnings on Windows.

## Phase 19 — Control Plane Contract & Hub Service Split
- **T5. Unified Control Plane DTOs & OpenAPI 3.1 Spec (`desktop/src-tauri/src/hub_contract.rs`, `docs/openapi-v3.3.json`)**
  - Define single-source DTOs for the 5 independent resources (`Hub`, `Collector`, `Runner`, `Motor`, `Calibration`) with RFC 9457 error envelope and strict `Option<T>` semantics.
  - Export deterministic `docs/openapi-v3.3.json` and validate schema parity via Python contract test.
  - **Gate:** Schema lint + Python/TS contract parity test PASS.
- **T6. Independent `Collector` / `Runner` Tauri Commands (`commands.rs`, `lib.rs`, `desktop/src/ipc/client.ts`)**
  - Add independent IPC commands (`collector_start`, `collector_pause`, `collector_status`, `hub_health`) while preserving backward compatibility for existing Phase 12 commands.
  - **Gate:** `test_phase12_tauri_v2_contract.py` (7/7) + new Phase 19 IPC parity test PASS.

## Phase 20 — Hub UI Tailbone Removal & Unified v3.3 Verification
- **T7. Hub UI Refactor (`desktop/src/App.tsx`, `CadenceMonitorPanel.tsx`)**
  - Replace legacy single Run/Stop tab with independent **Collector (Background Learning)** and **Runner (Automation Execution)** switches/status cards.
  - Clearly separate Synthetic Output telemetry (`runner://tick`) from Verified Human Learning count (`collector://stats`).
  - **Gate:** `npm run build` / TypeScript typecheck (`tsc --noEmit`) PASS.
- **T8. Unified v3.3 Regression & Packaging (`tests/test_phase17_20_v3_3.py`, `scripts/run_all_v3_gates.py`)**
  - Add automated Phase 17–20 contract & provenance replay tests into `run_all_v3_gates.py`.
  - **Gate:** `python scripts/run_all_v3_gates.py --with-cargo` ALL PASS (0 warnings, 0 contamination).
