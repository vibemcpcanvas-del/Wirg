# Phase 13: Adaptive Runner v3.0 Phase A — Principled Bayesian Motor & Closed-Loop Control Core

- **Owner Roles:** PM (Scope & Quality Gates) / PI (Architecture & Mathematical Contracts) / PL (Rust & Python Implementation)
- **Baseline:** `adaptive-runner-v2.6.7`
- **Target Release:** `adaptive-runner-v3.0.0-phase-a`
- **Core Objective:** Eliminate hardcoded motor heuristics and runtime post-hoc statistical nudging (`mutate_timing()`), replacing them with a pure-Rust, zero-new-dependency Phase A foundation ready for Phase B ONNX MTPP plug-in.

## 1. Baseline Defect Audit (v2.6.7)
1. **Hardcoded Multiplicative Key Selection (`motor.rs:699–792`)**: Fixed magic numbers (`1.24`, `1.15`, `1.08`, `0.90`, `0.78`, `1.18`, `0.56`, `0.26`, `1.16`, `0.88`, `0.12`). Additionally, `finger_id` mapping in `choose_human_weighted_key()` (`4 | 7` labeled as index fingers) conflicted with `key_hand_and_finger()` (`3 | 6` = index, `4 | 5` = thumbs), and `self.rng.next_f64()` referenced a non-existent `Rng` method (should be `next_unit()`).
2. **Decoupled Action & Timing**: `choose_human_weighted_key()` and `sample_key_timing()` sampled independently, breaking co-articulation and $(H_i, DD_i)$ joint correlation.
3. **Runtime Post-Hoc Nudging (`mutate_timing()`)**: 8-iteration self-critic mutation loop against `IntegrityCritic` B1–B5 bands caused boundary pile-up and meta-signatures.
4. **Open-Loop Pointer Trajectory**: Fixed Fitts's Law (`50 + 145 * ID`) + quadratic Bezier + Flash & Hogan minimum-jerk without 100–120 ms perceptual delay or closed-loop submovements.
5. **Fake Rollover & Low-Dimensional `.arprof v1`**: Blocking `down → sleep → up` enforced $UD \ge 0$, and `.arprof v1` stored only marginal means and global SDs.

## 2. Phase A Architectural Deliverables
1. **PR 1 — Static Magic-Number Audit & `.arprof v2` (`scripts/audit_magic_numbers.py`, `desktop/src-tauri/src/habit_profiler.rs`)**:
   - Automated static scanner blocking unapproved magic-number heuristics in `motor.rs` / `motor_v3.rs`.
   - `ArProfV2` schema (schema_version `"3.0.0"`, hierarchical NIW sufficient statistics, BCT transition tree, 3-timescale OU drift params, 2D E-LQG pointer physics params, pure-Rust SHA-256 integrity digest) + automatic v1→v2 migration.
2. **PR 2 — `MotorPolicy` Trait, Empirical Bayes NIW/BCT & 3-Timescale Cognitive State (`desktop/src-tauri/src/motor_v3.rs`, `desktop/src-tauri/src/motor.rs`)**:
   - `MotorPolicy` trait with `EmpiricalBayesBctPolicy` (BCT depth $D \le 4$ + 3-tier NIW Global → TransitionClass → Digraph + inverse-CDF left-truncated bivariate $(\log H_i, \log DD_i)$ sampler).
   - `CognitiveMotorState`: 3-timescale continuous-time OU ($\tau = [15, 120, 1800]\text{ s}$) + online Kalman filter with bounded stationary covariance, shared across keyboard and pointer.
   - Zatsiorsky-Latash 5×5 finger enslaving matrix prior cleanly isolated in `BiomechPriors`.
   - Strangler Fig facade on `HumanMotorEngine` preserving all existing Tauri IPC commands and public API signatures.
3. **PR 3 — Asynchronous True Rollover Timeline & Fail-Closed Ledger (`desktop/src-tauri/src/motor_v3.rs`, `desktop/src-tauri/src/runner.rs`)**:
   - `EventTimelineScheduler` (`BinaryHeap<Reverse<TimelineEvent>>`) decoupling `KeyDown` and `KeyUp` for true physical rollover ($UD < 0$) while preserving all 6 keystroke features $(H_1, H_2, DD, UD, DU, UU)$ algebraically.
   - 10-finger `FingerOccupancy` co-articulation FSM (blocks same-finger overlap, permits cross-hand & bounded adjacent-finger rollover).
   - 256-bit atomic `PressedKeyLedger` wired to `ControlAuthority::generation()` epoch fencing for guaranteed zero-stuck-key emergency release.
4. **PR 4 — Delayed Closed-Loop 2D E-LQG Pointer & Offline ISOC (`desktop/src-tauri/src/motor_v3.rs`, `scripts/calibrate_pointer_isoc.py`)**:
   - 100–120 ms perceptual delay compensated via Smith predictor forward rollout ring buffer + 2D ZOH 4-state E-LQG + signal-dependent motor noise + AIF 1st-order finger click dynamics + sub-pixel residual accumulator (exact integer sum invariant preserved).
   - Offline Python NumPy/SciPy ISOC/MWD parameter identification script (`scripts/calibrate_pointer_isoc.py`).
5. **PR 5 — Permanent Removal of `mutate_timing()` & Zero-Leakage Offline CI Gate (`desktop/src-tauri/src/motor.rs`, `scripts/eval_v3_gate.py`)**:
   - `mutate_timing()` runtime nudging permanently removed; `integrity.rs` operates strictly as passive read-only telemetry.
   - Offline evaluation gate (`scripts/eval_v3_gate.py`) implementing chronological 70/15/15 split with purge gap, non-linear C2ST, 6D/4D Sliced Wasserstein ($SW_2$, $L=256$), Stationary Block Bootstrap ($b_{\text{opt}} \propto N^{1/3}$), Ljung-Box $Q(m)$, and 2-sample spectral $L_2$ equivalence test.

## 3. Verification Gates
- `python3 scripts/verify_workspace.py --strict` → PASS (0 errors)
- `python3 -m unittest discover -s tests -p "test_phase12_tauri_v2_contract.py"` → 7/7 OK
- `python3 -m unittest discover -s tests -p "test_phase13_motor_v3_phase_a.py"` → All PASS
- `python3 scripts/audit_magic_numbers.py` → PASS (0 forbidden heuristics)
- `python3 scripts/eval_v3_gate.py --self-check` → PASS (v3.0 Phase A outperforms v2.6.7 baseline across C2ST, $SW_2$, rollover fidelity, Fitts $R^2$, and 1,000-trial chaos preemption)
- Local Windows/Linux Rust target gate: `cargo test` inside `desktop/src-tauri/` (to be executed on a Rust-equipped host; VM sandbox runs static Rust structural/syntax audit + NumPy/SciPy numerical parity suite).
