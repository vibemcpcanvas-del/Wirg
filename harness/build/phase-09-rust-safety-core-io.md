# Phase 09 — Rust Safety Core & Win32 High-Precision I/O Engine

**Status:** `In Progress` (Core modules implemented in `desktop/src-tauri/src/`; local `cargo test` required on a Rust/Windows host)

## Objective

Port the fail-closed safety invariants (`ControlAuthority`, `ArmedStep`, `IntegrityCritic`, `CircuitBreaker`) and mockable OS sensor/controller boundary (`SensorAdapter`, `ControllerAdapter`, `AuthorizedWindowController`, `precise_sleep`) into Rust, and wire runtime control + cadence-guard IPC commands into the Tauri v2 backend and Modern Black UI.

## Contract

- `authority.rs`: 5-state `ControlAuthority` (`Disarmed`, `Armed`, `HumanTakeoverDebounce`, `HandoffCooldown`, `ShutdownCheckpoint`) with RAII `ArmedStep` tokens invalidated on `Drop` or generation change.
- `integrity.rs`: `IntegrityCritic` detecting fixed-0.35s cadence artifacts, periodicity collapse (`CV <= 0.02`), action-entropy collapse, stale/missing state rate, lock/step jitter breach, and model NaN/divergence, paired with a one-way `CircuitBreaker`.
- `win32_io.rs`: Mockable `SensorAdapter` / `ControllerAdapter` traits, `VirtualSandboxAdapter` for safe default operation and unit tests, `AuthorizedWindowController` enforcing explicit confirmation + exact foreground title + screen bounds, and hybrid sleep/spin `precise_sleep`.
- `commands.rs` & `App.tsx`: `start_runner`, `pause_runner`, `trigger_human_override`, `evaluate_cadence_guard`, and `get_runtime_snapshot` wired to the Modern Black UI so `Run`, `Pause`, and `Adapters & Observers` reflect real Rust authority & breaker state.
