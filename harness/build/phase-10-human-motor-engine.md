# Phase 10 — Human-Like Motor Engine (Calibration, Contextual Timing & Pointer Curves)

**Status:** `In Progress` (Core engine implemented in `desktop/src-tauri/src/motor.rs` and wired into `commands.rs`; local `cargo test` required on a Rust host)

## Objective

Replace the legacy i.i.d. uniform sampler over 28 hardcoded synthetic samples (`native_backend.py`) with a contextual human motor-control engine in Rust: user-recorded habit calibration, AR(1) autocorrelated tempo drift, physical QWERTY key-distance flight time, key rollover, and Flash & Hogan minimum-jerk curved pointer trajectories.

## Contract

- `HabitCalibration::fit` accepts user-recorded `KeystrokeSample` rows and computes global, per-key dwell, and digraph (`prev_key > next_key`) timing statistics.
- `HumanMotorEngine::sample_key_timing` applies AR(1) tempo drift, physical QWERTY distance scaling, optional duration bounds, and key rollover, and passes `IntegrityCritic` without triggering periodicity or fixed-0.35s collapse.
- `HumanMotorEngine::generate_mouse_trajectory` produces Flash & Hogan minimum-jerk 5th-order polynomial steps along a curved quadratic Bézier arc whose integer `(dx, dy)` deltas sum identically to `(target_dx, target_dy)` with zero drift.
- `commands.rs` upgrades `preview_input_queue` to use `HumanMotorEngine` and adds `record_habit_calibration` and `preview_mouse_trajectory` IPC commands.
