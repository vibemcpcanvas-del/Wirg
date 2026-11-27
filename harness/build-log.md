# Build Log

Source of truth for observed implementation progress and verification evidence. Append-only.

## Phase Summary

| Phase | Status | Branch | Started | Completed | Evidence | Blockers |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Phase 00 — Repository Foundation | `Complete` | `main` | 2026-11-27 | 2026-11-27 | `python3 scripts/verify_workspace.py --strict --json` (`ok: true`, 0 errors, 0 warnings), `git diff --check` (exit 0), `7월 22일.py` SHA-256 `6A0F5E9F1A1D41C31517FF4EC27B535E3B92E8777987485A1147F95FA434ACB6` | None |
| Phase 01 — Baseline Audit, Safe Mocking & Characterization Tests | Complete | phase-01-baseline-audit-mocking | 2026-11-27 | 2026-11-27 | 17 pytest tests passed; strict workspace checks passed with 0 errors/warnings; git diff --check exit 0; baseline SHA-256 unchanged | None |
| Phase 02 — Modular Refactoring & Safety Hardening | `Complete` | phase-02-modular-refactoring | 2026-11-27 | 2026-11-27 | pytest 37 passed; strict JSON and strict workspace verification passed with 0 errors/warnings; git diff --check exit 0 | None |
| Phase 03 — Two-Track Statistical Hardening | `Complete` | phase-03-two-track-statistical-hardening | 2026-11-27 | 2026-11-27 | pytest 55 passed; both CLI help commands exit 0; isolated non-live sim/fit/audit/replay smoke exit 0 with inspected JSON and disjoint sessions; final strict verifier and diff-check results recorded below | None |
| Phase 04 — User Keymap and Delivery | `Complete` | phase-04-user-keymap-and-delivery | 2026-11-27 | 2026-11-27 | 82 pytest tests passed, CLI help exited 0, custom-keymap sim/fit/audit/replay smoke exited 0 with temporary directory removed, strict verifiers passed with 0 errors and warnings, git diff --check exited 0 | None |

## Activity Log

<!-- Append timestamped entries with observed command evidence only. -->

### 2026-11-27 — Phase 00: Repository Foundation
- Ran `python3 C:\Users\ROCmAdmin\tes\bootstrap_codex_workspace.py --target C:\Users\ROCmAdmin\tes\projects\adaptive_runner` (wrote 16 harness/git-hook files).
- Staged byte-identical baseline copy of `C:\Users\ROCmAdmin\Downloads\7월 22일.py` at `7월 22일.py` (`SHA256`: `6A0F5E9F1A1D41C31517FF4EC27B535E3B92E8777987485A1147F95FA434ACB6`).
- Tailored `AGENTS.md` (32 lines, within 100-line budget), `GOALS.md`, `PLANS.md`, `.gitignore`, and `harness/build/phase-00-repository-foundation.md` for the Adaptive Runner project without compiling or altering application source code.
- Executed `python3 scripts/verify_workspace.py --strict --json` -> exit `0` (`ok: true`, `error_count: 0`, `warning_count: 0`, `findings: []`).
- Executed `git diff --check` -> exit `0`.

### 2026-11-27 — Phase 01: Baseline Audit, Safe Mocking & Characterization Tests
- Added the Phase 01 contract, updated phase tracking, and added a deterministic authority protocol harness plus source-extracted characterization and audit tests. The staged baseline script was not modified.
- Ran python3 -m pytest tests/ -v -> exit 0, 17 passed (pytest 9.2.0, Python 3.13.15). pynput was absent (importlib.util.find_spec returned None). The suite passed because it parses or extracts bounded definitions instead of importing the baseline module.
- Ran python3 scripts/verify_workspace.py --strict --json -> exit 0, ok true, error_count 0, warning_count 0, findings empty.
- Ran python3 scripts/verify_workspace.py --strict -> exit 0, PASS (errors=0, warnings=0).
- Ran git diff --check -> exit 0. Git emitted only working-copy LF-to-CRLF notices for text files.
- Checked 7월 22일.py -> SHA-256 6A0F5E9F1A1D41C31517FF4EC27B535E3B92E8777987485A1147F95FA434ACB6; git diff --exit-code -- 7월 22일.py returned 0.

#### 1:1 Proven vs Unproven / Fail-Closed Audit

| Required claim | Proven / observed verification result | Unproven or fail-closed result |
| :--- | :--- | :--- |
| Dual-stream network and online TD(0) characterization | The network and learner test passed. Extracted code accepts 14 state values and 20x17 observations, outputs 10 actions, and uses SmoothL1, clip norm 1.0, epsilon 0.99 to minimum 0.05, and a 500-step target sync. | Full baseline startup and 500-step training were not run. Target synchronization was checked statically, not through 500 training updates. |
| Environment, intervention, shaping, debounce, and handoff delay | Extracted GameEnv, on_human_input, and resume_bot passed with fake time and keyboard. Tests observe score -20, risk +69, score minus 0.5 times risk_score, a restartable 4.0-second timer, and a 0.5-second post-handoff delay. | Live simultaneous human/agent activity was not executed. Runtime race outcomes remain untested and fail-closed. |
| Abstract time-series schema and dispatch boundary | Static checks and MockObservation tests passed for 11 key values + 4 mouse values + 2 metadata values, 20 steps at 0.1 seconds, and a 14-value state. Action dispatch reached only RecordingKeyboard. | Real OS/device observations and live action dispatch were not run. |
| Authority typestate and safety invariants | Eight mock protocol tests passed. Only Armed dispatches, human input revokes authority, the quiet timer restarts, cooldown blocks dispatch, and shutdown checkpoints once from every nonterminal state. | The prototype has no explicit typestate. resume_bot sets active true while the 0.5-second timestamp gate remains in effect, so equivalence to a distinct HandOffCooldown state is fail-closed pending refactor. |
| active=False online-learning credit mismatch | Static control-flow test and extracted learner test passed. main_loop calls online_learn outside its active dispatch block, and an update occurs with mocked env.active false. | The live loop and resulting model behavior were not run. |
| simulating / env.lock sleep race | Static audit passed. Input callbacks read shared simulating outside a protecting lock, while execute_action_internally sleeps inside env.lock. | A real thread interleaving was not exercised. Race manifestation and timing remain untested and fail-closed. |
| Cross-thread Tk calls | Static callback-path test passed for listener/timer callbacks reaching root.after. Scheduling behavior was exercised only through MockTkScheduler. | No Tk window, event loop, or live thread interaction was started. Toolkit runtime behavior remains untested. |
| torch.load safety and checkpoint schema | Static audit passed. torch.load has no weights_only keyword and its result flows directly to load_state_dict without schema validation. | No persisted checkpoint, malformed file, or untrusted payload was loaded. |
| update_raw_state wiring and 14-D validation | Extracted environment test confirmed 14 values update state and 13 values are ignored. Static audit found no call site for update_raw_state and no explicit dimensional check in model forward. | No live state producer exists in the tested path. Malformed inputs reaching a running model were not exercised. |

#### Verification After the Evidence Record

- Re-ran python3 scripts/verify_workspace.py --strict --json -> exit 0, ok true, error_count 0, warning_count 0, findings empty.
- Re-ran python3 scripts/verify_workspace.py --strict -> exit 0, PASS (errors=0, warnings=0).
- Re-ran git diff --check -> exit 0. Git emitted only working-copy LF-to-CRLF notices for text files.

### 2026-11-27 — Phase 02: Modular Refactoring & Safety Hardening
- Confirmed the current branch is phase-02-modular-refactoring and phase-01-baseline-audit-mocking is an ancestor of HEAD. Changes remain uncommitted and unpushed.
- Split the entrypoint into environment, learning, authority, adapter, application, configuration, and presentation modules. Replaced Phase 01 source-defect assertions with production regression tests while retaining the Phase 01 deterministic specification harness.
- Ran python3 -m pytest tests/ -v -> exit 0, 37 passed (pytest 9.2.0, Python 3.13.15).
- Ran python3 scripts/verify_workspace.py --strict --json -> exit 0, ok true, error_count 0, warning_count 0, findings empty.
- Ran python3 scripts/verify_workspace.py --strict -> exit 0, PASS (errors=0, warnings=0).
- Ran git diff --check -> exit 0. Git reported only LF-to-CRLF working-copy notices for 7월 22일.py, PLANS.md, and tests/test_runner_baseline_and_defects.py.

#### 1:1 Proven vs Unproven / Fail-Closed

| Required claim | Proven / observed verification result | Unproven or fail-closed result |
| :--- | :--- | :--- |
| Dual-stream model and online TD(0) baseline | Regression tests verify 14 state inputs, 20x17 sequence input, 10 outputs, SmoothL1, clip norm 1.0, epsilon 0.99 with decay 0.99 to floor 0.05, replay-free update, and target synchronization on update 500. | No long-running training session was run. Target synchronization was exercised at the boundary update inside a production Armed-step authorization. |
| Environment shaping and action timing | Tests verify score +0.1, risk decay 0.05, V(s), intervention score -20 and risk +69, reward clipping to both bounds, 0.35-second action pacing, and 0.5-second handoff deadline. | No connected game or live scoring source was available to validate runtime state semantics. |
| Observation schema and cadence | The injected sensor test verifies 17 fields. Constants and application scheduling specify 11 keys, 4 mouse values, 2 metadata flags, 20 samples, and 10 Hz. | Live keyboard, mouse, and Windows metadata sampling were not started. Physical sampling cadence remains unverified. |
| Authority typestates and dispatch/learning gate | Production authority tests cover Disarmed, Armed, debounce, cooldown, terminal shutdown, invalid transitions, debounce restart, late timer polling, manual disarm, and shutdown from every nonterminal state. Both controller dispatch and online learning require a current Armed-step token. | Real pynput callback races were not exercised. Controlled thread tests verify serialized takeover against an in-flight authorized step. |
| Shared state and simulation synchronization | Concurrency tests exercise the authority lock and SimulationGate. Environment mutations use env.lock, and environment methods do not sleep or call adapters. | No physical input/action interleaving was run. Real device timing remains unverified. |
| Presentation thread ownership | A worker-thread test posts through the queue and confirms only the owner thread can drain. Static regression checks keep root.winfo_exists calls inside the UI poll method. | No Tk window or GUI event loop was created. Platform-specific GUI behavior remains unproven. |
| Checkpoint validation and shutdown save | Tests confirm torch.load uses weights_only=True, valid state-dict round-trip, schema rejection before mutation, atomic save cleanup, one shutdown save, and terminal shutdown after save failure. | The existing user checkpoint file was not available for compatibility testing. |
| State and model input validation | Tests reject wrong dimensions, nonnumeric values, NaN, infinity, conversion overflow, and invalid feeder data before dispatch or learning. | No external game state producer exists in this repository. The default feeder exposes the environment vector, while external state ingestion requires an injected feeder. |
| Injectable adapters and entrypoint isolation | Tests use injected state, sensor, controller, and presentation ports without starting OS or GUI hooks. The compatibility entrypoint imports without starting the runtime. | Live pynput listeners and controller injection were not run. The input package and device behavior remain unverified. |

#### Verification After the Evidence Record

- Re-ran python3 scripts/verify_workspace.py --strict --json -> exit 0, ok true, error_count 0, warning_count 0, findings empty.
- Re-ran git diff --check -> exit 0. Git reported only working-copy LF-to-CRLF notices for modified text files.

### 2026-11-27 — Phase 03: Two-Track Statistical Hardening
- Reviewed the Phase 02 contract, goals, verifier rules, existing module boundaries, Phase 03 modules, and all Phase 03 tests on phase-03-two-track-statistical-hardening. Preserved Phase 02 authority, validation, checkpoint, and UI/OS boundaries.
- Corrected held-out evaluation so it requires explicit session identifiers and rejects training-session overlap. The fit command now reports the training sample count without labeling training data as held out. Audit requires a separately fitted model. Simulation session identifiers include the seed so separate deterministic runs can form disjoint training and audit sessions.
- Corrected average precision to aggregate samples at tied score thresholds. Added regression checks for tied-score order independence and held-out session overlap. The focused Phase 03 suite passed 18 tests.
- Ran python -B -m pytest tests/ -v -p no:cacheprovider -> exit 0, 55 passed (pytest 9.2.0, Python 3.13.15).
- Ran python -B -m adaptive_runner --help -> exit 0. Ran python -B "7월 22일.py" --help -> exit 0.
- Ran the non-live CLI chain in a temporary directory outside the repository. Simulated 96 training actions with seed 13, fit the model, simulated 96 held-out actions with seed 14, audited the held-out trace, and replayed it. All five CLI processes exited 0. Inspected the model JSON (schema version 1, 96 training samples), disjoint training/audit sessions (deterministic-sandbox-13 and deterministic-sandbox-14), audit JSON (96 evaluated samples, integrity trip false), and replay JSON (96 source and sampled actions). Confirmed the temporary directory was removed. No live hooks or GUI were started.

#### 1:1 Proven vs Unproven / Fail-Closed

| Required claim | Proven / observed verification result | Unproven or fail-closed result |
| :--- | :--- | :--- |
| Phase 02 model, environment, timing, authority, and reward contracts remain intact | Full regression suite passed, including dual-stream dimensions and TD(0) parameters, environment shaping and timing, Armed-step dispatch/learning authorization, takeover, checkpoint, and reward-source tests. | No long-running training session or connected game was used. Runtime reward semantics depend on an injected external task-reward source. |
| Telemetry and 14-D external state validation | Tests passed for bounded finite telemetry features, JSONL serialization, 17-field sensor observations, and missing, invalid, stale, or future external-state rejection before dispatch or learning. | No real external state source or Windows metadata sampling was exercised. |
| Runner-event attribution and input adapter boundaries | Mocked adapter tests passed for marker propagation, keyboard repeat isolation, callback exception isolation, exact-window controller checks, relative pointer actions, and pointer-safe Win32 ctypes prototypes. | Real hook delivery, event marker behavior under Windows, device timing, foreground changes during dispatch, and OS injection remain unverified. Live use stays gated by confirmation, exact title, and Windows. |
| Empirical behavior model fitting and held-out evaluation | Seeded sampling, group splitting, finite sample checks, bootstrap intervals, KS/quantile metrics, and session-disjoint held-out evaluation passed. The real CLI smoke used separate seed-derived training and audit sessions. | Simulator-generated samples do not establish behavior on real participants or population-level generalization. Evaluation rejects missing or overlapping session IDs. |
| Behavioral integrity and distinguishability metrics | Fixed-cadence and entropy-collapse detection, window scoring, AUROC, average precision, Brier score, and false-alarm calculations passed. Tied-score average precision is invariant to input ordering. | Labeled calibration in tests is synthetic. Thresholds and discrimination performance remain unvalidated against independently collected human and mechanical data. |
| Circuit breaker, jitter, and model-health response | Application tests passed for authority lock-wait telemetry, stale-state trip behavior, operator reset, and fail-closed control. Integrity critic unit tests passed for diagnostic trip conditions. | No live workload established operational thresholds for physical-input timing or model divergence. |
| Versioned checkpoint validation and recovery | Tests passed for safe weights_only=True loading, schema and tensor validation, optimizer/RNG round-trip, atomic candidate rejection, rollback, and legacy state-dict compatibility. | Existing user checkpoint files were unavailable for compatibility testing. |
| CLI entrypoints and offline artifacts | Both help entrypoints exited 0. The isolated sim/fit/audit/replay chain exited 0 in every process, produced parseable artifacts with expected counts, and removed its temporary directory. | No live mode run, Tk window, or GUI event loop was started. Platform-specific live behavior remains unproven. |

#### Final Verification After the Phase 03 Evidence Record

- Ran python -B scripts/verify_workspace.py --strict --json -> exit 0, ok true, error_count 0, warning_count 0, findings empty.
- Ran python -B scripts/verify_workspace.py --strict -> exit 0, PASS (errors=0, warnings=0).
- Ran git diff --check -> exit 0. Git emitted only LF-to-CRLF working-copy notices for modified tracked text files.

### 2026-11-27 — Phase 04: User Keymap and Delivery
- Added focused keymap, adapter, application, CLI, and replay tests before implementation. The first focused run exited 1 during collection because KeymapConfig did not yet exist. After configuration landed, the next focused run reported 6 expected adapter/CLI failures and 16 passing config tests.
- Implemented immutable keymap validation and JSON loading, configurable Win32/Pynput controller and sensor behavior, custom tracked-key features, CLI options, and sampled-action integrity reporting. The focused suite then passed 24 tests.
- The first full-suite run reported 77 passed and 2 compatibility failures. Restored the Pynput adapter fallback spelling and the exact legacy entrypoint export set. A subsequent full-suite run passed 79 tests.
- Added the malformed-keymap CLI and complete live-gate checks. The Phase 04 focused suite passed 26 tests.
- Ran `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 81 passed (pytest 9.2.0, Python 3.13.15).
- Ran `python -B -m adaptive_runner --help` -> exit 0 and displayed both `--keymap` and `--print-default-keymap`.
- Ran the custom-keymap CLI smoke in Python `TemporaryDirectory`: default template export passed, then sim (seed 13, 96 actions), fit (96 training samples), sim (seed 14, 96 actions), audit (96 held-out samples), and replay (96 source and sampled actions) all exited 0. Both input and sampled-action integrity fields were present. The temporary directory was removed. No live mode, OS hooks, Win32 injection, or GUI loop ran.
- Ran `python -B scripts/verify_workspace.py --strict --json` -> exit 0 (`ok: true`, 0 errors, 0 warnings, empty findings).
- Ran `python -B scripts/verify_workspace.py --strict` -> exit 0 (`PASS`, errors=0, warnings=0).
- Ran `git diff --check` -> exit 0. Git emitted informational LF-to-CRLF working-copy notices for modified tracked text files.
- Added a mocked live-composition regression proving one loaded keymap reaches both ctypes API wrappers, both adapters, and RunnerApplication without starting a live runtime. The focused Phase 04 suite passed 27 tests and the full suite then passed 82 tests.
- Re-ran `python -B -m pytest tests/ -v -p no:cacheprovider` after adding that regression -> exit 0, 82 passed (pytest 9.2.0, Python 3.13.15).

#### Keymap Encoding and Export Polish Re-verification

- Added UTF-8 BOM, UTF-16LE BOM, UTF-16BE BOM, invalid-binary, and `--print-default-keymap --output` regression cases. The first focused run showed the expected 5 failures before the implementation change, then all 5 passed.
- Ran `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 87 passed (pytest 9.2.0, Python 3.13.15).
- Ran `python -B scripts/verify_workspace.py --strict --json` -> exit 0 (`ok: true`, 0 errors, 0 warnings, empty findings).
- Ran `python -B scripts/verify_workspace.py --strict` -> exit 0 (`PASS`, errors=0, warnings=0).
- Ran `git diff --check` -> exit 0. Git emitted informational LF-to-CRLF working-copy notices for modified tracked text files.
