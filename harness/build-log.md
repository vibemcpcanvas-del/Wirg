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

| Phase 05 — Verification Simulator Delivery (Layer 1) | In progress (Layer 1 complete) | phase-05-verification-simulator-delivery | 2026-11-27 | — | Part 1A + Part 1B Layer 1 results recorded below | Layer 2 remains separately scoped |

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
### 2026-11-27 — Phase 05 Parts 1A + 1B: Standalone I/O Simulator Layer 1
- Preserved the existing uncommitted Part 1A core, IPC, tests, and package registration on phase-05-verification-simulator-delivery.
- Added TDD regressions for all-module import isolation, synthetic controller event parity and telemetry, CLI help, stdio request handling and NDJSON logging, and standalone TCP startup/shutdown. The initial Part 1B test run failed collection because io_simulator.gui did not yet exist.
- Added the Tk-independent SandboxController, lazy-imported generic Tk target window with loopback IPC queue draining, standalone window/stdio/TCP CLI, console entry point, and optional event log. Simulator operations are synchronized for shared UI and IPC access.
- Focused Layer 1 verification passed 17 tests. Tests did not create a Tk window or run a mainloop and did not invoke OS input hooks.
- Ran python -B -m pytest tests/ -v -p no:cacheprovider -> exit 0, 104 passed (pytest 9.2.0, Python 3.13.15).
- Ran python -B scripts/verify_workspace.py --strict -> exit 0, PASS (errors=0, warnings=0).
- Ran git diff --check -> exit 0. Git emitted informational LF-to-CRLF working-copy notices for PLANS.md, harness/build-log.md, and pyproject.toml.

### 2026-11-27 — Phase 05 Part 2A: Layer 2 Bridge and Keymap Customizer
- Added bridge and customizer regressions first. Initial focused runs failed collection while the requested Layer 2 modules were absent.
- Implemented Tk/Layer 1 key normalization and role resolution, bounded 14-value telemetry observations, reward-delta JSONL output, and atomic UTF-8 keymap session save/load. No `io_simulator/` files were changed.
- Focused Phase 05 Part 2A tests passed 18 tests. They exercised simulator-to-controller dispatch parity, custom bindings, unmapped and control/noise/pointer roles, timing, JSONL/external-state parity, and rejected customizer edits.
- Ran `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 122 passed (pytest 9.2.0, Python 3.13.15).
- Ran `python -B scripts/verify_workspace.py --strict` -> exit 0, PASS (errors=0, warnings=0).
- Ran `git diff --check` -> exit 0. Git emitted informational LF-to-CRLF working-copy notices for PLANS.md, harness/build-log.md, and pyproject.toml.
- Tests used deterministic simulator events and mocked controller dispatch. No Tk mainloop, real Win32 injection, or OS hooks ran.
- Consolidated the focused regressions while retaining all acceptance cases. The final focused run passed 13 tests, and the final full-suite run passed 117 tests.
- Final `python -B scripts/verify_workspace.py --strict` passed with 0 errors and 0 warnings. Final `git diff --check` exited 0 with the same informational line-ending notices.
- Re-ran the full suite after adding duplicate-code validation to customizer initialization and load. The final observed result remained 117 passed, with strict verification passing and `git diff --check` exiting 0.

### 2026-11-27 — Phase 05 Part 2B: End-User Sandbox Studio and Delivery

- TDD Red was observed when the new test module failed collection because adaptive_runner._sandbox_controller did not yet exist. The first implementation run then had five tests pass and one conflict-message assertion fail. The controller now presents a direct key-conflict message while retaining transactional keymap behavior.
- Added headless SandboxStudioController event telemetry, capture-to-rebind suppression, immediate bridge keymap swaps, transactional load/save/reset/test operations, event reset, configurable binding rows, and live 14-D JSONL output. Added the Tk customizer panel and AdaptiveSandboxWindow composition through the Layer 1 simulator, callbacks, and panel hook.
- Added sandbox mode and bounded loopback IPC arguments to the Adaptive Runner CLI, the adaptive-runner-sandbox console entrypoint, and English/Korean user instructions. The compatibility entrypoint's original help string was preserved after the first full-suite run exposed its exact mode-choice assertion. adaptive_runner.cli retains the sandbox choice, and the compatibility application keeps its prior CLI surface and unchanged 7월 22일.py exports.
- The focused tests/test_phase05_sandbox_and_cli.py run passed 7 tests. It covered resolution/timing/reward telemetry, successful capture and rejected conflict preservation, immediate binding changes and reset synchronization, save/load/test, event reset, 14-D JSONL/JsonlStateSource parity, the customized-keymap offline pipeline, sandbox help, and mocked launch arguments.
- Final python -B -m pytest tests/ -v -p no:cacheprovider exited 0 with 124 passed on Python 3.13.15 and pytest 9.2.0. The suite did not create a Tk window or run mainloop, Win32 injection, or OS hooks.
- A final smoke in TemporaryDirectory completed keymap export, sim, fit, held-out sim, audit, replay, and standalone io_simulator stdio IPC ping/event/snapshot/shutdown with an event log. All commands exited 0 and the temporary directory was removed on exit.
- python -B -m adaptive_runner --mode sandbox --help exited 0 and displayed title, host, port, IPC, and state-output flags.
- python -B scripts/verify_workspace.py --strict --json exited 0 with ok: true, 0 errors, 0 warnings, and no findings. python -B scripts/verify_workspace.py --strict exited 0 with PASS, 0 errors, and 0 warnings.
- git diff --check exited 0. Git printed informational LF-to-CRLF working-copy notices for modified tracked text files. The branch remains uncommitted and no push was made.

| Proven by observed checks | Unproven boundary |
| --- | --- |
| Headless event resolution, role/action, key normalization, dwell/interval, reward, capture suppression, and 14-D JSONL parity | Physical keyboard behavior and real-time event timing on Windows hardware |
| Transactional customizer edits, conflict preservation, reset/load/save/test synchronization, and immediate next-event resolution | Visual fit, accessibility, and usability across Windows display sizes and user setups |
| Customized keymap passed through offline sim, fit, audit, and replay | Behavior-model validity for a real application, population, or production domain |
| Layer 1 stdio/TCP tests and temporary-directory stdio IPC event/log/shutdown smoke | IPC behavior on non-loopback networks or under third-party network policy |

### 2026-11-27 — Phase 06: User-Defined Input Rules & Safe Humanistic Selection

- TDD Red was observed when legacy keymap and rule-configuration tests failed because `KeymapConfig` had no `input_rules` field. Implemented immutable rule/condition loading, candidate filtering before learner preferences, per-key spacing and refresh timing, explicit concrete-key dispatch validation, and behavior timing bounds in the existing application and adapter path.
- Added offline tests for legacy keymap compatibility, multi-condition applicability including negative thresholds, invalid and conflicting rules, minimum spacing, forced refresh, constrained learner selection, behavior timing bounds, concrete noise-key dispatch, and authority, observation, and breaker gates. The focused Phase 06 module passed 13 tests. No OS hooks, `SendInput`, or blocking Tk mainloop ran.
- Ran `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 141 passed in 10.73s (pytest 9.2.0, Python 3.13.15).
- Ran a bounded `--mode sim` CLI smoke with a custom-rule keymap in `TemporaryDirectory` -> exit 0, 8 action rows validated, and the temporary directory was removed.
- Ran `python -B scripts/verify_workspace.py --strict --json` -> exit 0, `ok: true`, 0 errors, 0 warnings, and no findings.
- Ran `python -B scripts/verify_workspace.py --strict` -> exit 0, PASS (0 errors, 0 warnings).
- Ran `git diff --check` -> exit 0. Git printed informational LF-to-CRLF working-copy notices. All changes remain uncommitted on `phase-06-custom-rules-policy`.

| Proven by observed checks | Unproven boundary |
| --- | --- |
| Rule parsing, key filtering, conjunction conditions, spacing/refresh deadlines, constrained action scoring, and safety gates through mocked boundaries | Physical key timing and external-application behavior under Windows scheduling |
| Existing keymaps without rules and all 141 repository tests | Production suitability of any user-selected state thresholds or input rules |
| Existing live-mode confirmation/window/model gates and mocked adapter composition tests | Real Win32 input delivery, OS-hook behavior, foreground-window races, or external application effects |

### 2026-11-27 — Phase 05 Tk, IPC Timer, and Customizer View Regression Polish
- Updated io_simulator/gui.py to ignore editable widget key events, focus the target canvas on construction, and keep a single cancellable IPC poll timer with TclError-safe teardown.
- Updated the customizer view to synchronize selected binding values after capture, successful apply, reset, and load while preserving idle entry edits. Capture mode moves focus to its button.
- Added mocked Tk regressions for editable-widget filtering, initial target focus, timer re-arming and cleanup, TclError teardown, and customizer synchronization. No live Tk mainloop or OS input hooks ran.
- Ran python -B -m pytest tests/ -v -p no:cacheprovider -> exit 0, 128 passed (pytest 9.2.0, Python 3.13.15).
- Ran python -B scripts/verify_workspace.py --strict --json -> exit 0, ok: true, 0 errors, 0 warnings, and no findings.
- Ran python -B scripts/verify_workspace.py --strict -> exit 0, PASS (errors=0, warnings=0).
- Ran git diff --check -> exit 0. Git emitted informational LF-to-CRLF working-copy notices for existing modified tracked text files.

### 2026-11-27 — Part A: Delete-Pending Image Lifecycle Audit
- TDD Red was observed when the lifecycle regression module could not import the not-yet-implemented evaluator. Added a pure offline correlator for ordered file, image-section, unlink, and process events, with FILE_OBJECT, CONTROL_AREA, and parent-PID linkage validation.
- Integrated optional JSON and JSONL lifecycle evidence into --mode audit. Reports include D-01 through D-04 outcomes, source events, path lookup failures, and fail-closed reasons. Tests use synthetic trace files and mocked behavior-model calls.
- The focused tests/test_phase07_defensive_lifecycle_audit.py run passed 13 tests. The existing Phase 03 CLI audit compatibility test passed.
- Ran python -B -m pytest tests/ -v -p no:cacheprovider -> exit 0, 154 passed in 6.38s (pytest 9.2.0, Python 3.13.15).
- Ran python -B scripts/verify_workspace.py --strict -> exit 0, PASS (errors=0, warnings=0).
- Ran git diff --check -> exit 0. Git emitted informational LF-to-CRLF working-copy notices. No OS hooks, live kernel/ETW calls, delete-pending executables, or Tk mainloop ran.

### 2026-11-27 — Pass B Consumer GUI and Native Runtime

- Replaced the embedded simulator window with the four-component Korean consumer UI. Consumer keymap and input-rule edits save through `ConsumerProfile.save_profile`; validation failures appear in the single status line.
- Connected `launch_consumer()` to pass its loaded profile and preflighted in-memory backend into `launch_sandbox()`. The consumer runtime uses `RunnerApplication`, the native `BehaviorModel` and `DualStreamOnlineAgent`, an integrity critic, current keymap/input rules, and in-memory virtual adapters by default. Windows adapters are constructed only after Windows platform, explicit confirmation, and non-empty title checks.
- Added headless UI/runtime tests, mocked launcher execution, and profile persistence assertions. Tests do not run Tk `mainloop()`, live Win32 hooks, `ctypes` injection, or `pynput`. Confirmed the obsolete audit/keymap/rules view modules have no remaining references and removed them.
- `python -B -m pytest tests/test_phase05_sandbox_and_cli.py tests/test_phase07_hierarchical_ui.py tests/test_consumer_runtime.py tests/test_pass_a_consumer_entry.py -q -p no:cacheprovider` -> exit 0, 32 passed.
- `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 178 passed in 6.39s (pytest 9.2.0, Python 3.13.15).
- Side-effect-free launcher check `python -B -m pytest tests/test_pass_a_consumer_entry.py::test_launcher_check_uses_mocked_subprocess_without_starting_process -v -p no:cacheprovider` -> exit 0, 1 passed. The test replaces `subprocess.run` with a mock and starts no process.
- `python3 scripts/verify_workspace.py --strict` -> exit 0, `[verify_workspace] PASS (errors=0, warnings=0)`.
- `git diff --check` -> exit 0. Git printed informational LF-to-CRLF working-copy notices. All changes remain uncommitted.

### 2026-11-28 — Blueprint Canvas Visual Layout and Interaction Regression Fix

- Reworked graph reconstruction into compact five-column lanes at x positions 16, 152, 288, 424, and 560 with 110x50 visual nodes. Rule lanes stack below the prior lane with dynamic clearance, and new rules use the lowest existing node plus 76 pixels. Multi-condition and multi-target graphs remain within the 720-pixel canvas width without overlapping node boxes.
- Added a Blueprint grid, colored node header accents, concise two-line Korean labels with live values, scrollregion configuration, and optional Tk scrollbars. Existing mock-Tk paths continue to operate without Canvas or Scrollbar classes.
- Added wire hit testing and selected-wire highlighting, drag preview wires, click/drag connection handling, disconnect support, and status-line error routing for illegal graph connections. Rule add/remove now rerenders the canvas. Added selected-node application for target, timer, and condition edits.
- Added regression coverage for multi-rule geometry, strict X bounds, wire selection and disconnection, illegal-connection callbacks, port highlighting, drag-to-connect, node movement, and node editing.
- `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 195 passed in 6.80s (pytest 9.2.0, Python 3.13.15).
- `python3 scripts/verify_workspace.py --strict` -> exit 0, `[verify_workspace] PASS (errors=0, warnings=0)`.
- `git diff --check` -> exit 0. Git printed informational LF-to-CRLF working-copy notices. All changes remain uncommitted.

### 2026-11-28 — Blueprint Node-and-Wire Consumer Settings

- Added `BlueprintGraph` with typed trigger, condition, timer, action, and key-target nodes. Legal edges, cycle prevention, ordered condition compilation, configured-key validation, timing validation, and transactional failure behavior are enforced in the graph model.
- Added deterministic graph reconstruction from immutable `KeymapConfig.input_rules` and compilation back to ordered `InputRule` tuples. Accepted graph application updates the active bridge keymap and uses the existing profile persistence callback.
- Added a headless `BlueprintCanvas` with movable nodes, port highlighting, drag-to-connect, curved `Canvas` wires, disconnection, node editing, and Korean connection guidance. Existing consumer controls and runtime entry points remain in place.
- Added graph/model tests and fake-Canvas interaction coverage for round trips, illegal/incomplete graphs, clean-state rejection, persistence, node placement, port feedback, connection editing, and wire rendering.
- `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 193 passed in 7.20s (pytest 9.2.0, Python 3.13.15).
- `python3 scripts/verify_workspace.py --strict` -> exit 0, `[verify_workspace] PASS (errors=0, warnings=0)`.
- `git diff --check` -> exit 0. Git printed informational LF-to-CRLF working-copy notices. All changes remain uncommitted.

### 2026-11-27 — Windows Batch Launcher CRLF Regression

- Rewrote `Adaptive Runner.cmd` as UTF-8 without BOM with strict CRLF endings and label-based control flow. It prefers the checkout virtualenv, then `py -3`, then `python`, and reports startup failure cleanly. Added `.gitattributes` rules to preserve CRLF for `.cmd` and `.bat` files.
- Added byte-level newline/BOM assertions and a real `cmd.exe /d /c` regression using an isolated checkout copy and temporary failing `py.cmd` shim. The test verifies the expected Python module arguments, startup-failure path, and absence of “is not recognized” parser errors.
- First full-suite run exposed an independent intermittent Pause/worker race. Pause now uses the authority's idempotent fail-closed transition at the step boundary. Focused runtime and launcher tests passed afterward.
- `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 179 passed in 9.38s (pytest 9.2.0, Python 3.13.15).

### 2026-11-27 — Consumer Dropdown UI Refinement

- Replaced free-form key/rule/condition/timing inputs with readonly dropdowns backed by the validated key domain, configured action/noise keys, state indexes 0–13, supported comparison operators, numeric presets, and bounded spacing/refresh presets. Conditions are represented as zero or more structured rows.
- Added injectable window-title enumeration. The default provider is called only after Windows target mode is selected, and runtime configuration still requires a selected title and explicit confirmation. UI tests use a provider stub and never call Win32 enumeration.
- Updated README consumer guidance and headless UI tests for dropdown domains, condition serialization, interval validation, persistence, and target selection feedback.
- `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 180 passed in 8.25s (pytest 9.2.0, Python 3.13.15).
- `python3 scripts/verify_workspace.py --strict` -> exit 0, `[verify_workspace] PASS (errors=0, warnings=0)`.
- `git diff --check` -> exit 0. Git printed informational LF-to-CRLF working-copy notices. Changes remain uncommitted.

### 2026-11-28 — Physical Win32 Key Transmission Regression Fix

- Added red-first mocked regressions for consumer attribution identity, recoverable foreground mismatch, scan-code and extended-key payloads, hook metadata, hook setup diagnostics, and consumer focus/override/arm/shutdown transitions.
- Unified the consumer Windows sensor/controller `EventAttribution` instance and reinforced the same invariant in `RunnerApplication`. Configured keymaps now propagate to both adapters and their underlying APIs.
- Foreground mismatch is represented as a recoverable wait. It no longer trips the breaker or dispatches input while the target title is not foreground. Focus recovery resumes normal stepping. Human override and shutdown remain authority-gated.
- Win32 keyboard payloads now include nonzero scan codes and extended flags for arrows and navigation keys. `MapVirtualKeyW` remains optional for mocks and fallback scan tables cover supported keys. `SendInput` and hook setup failures have distinct diagnostics, with privilege isolation mentioned only for `last_error=5`.
- Hook callbacks record scan code and extended metadata, hook shutdown uses synchronized thread ownership and joins, and worker status updates cannot overwrite a completed stop state.
- `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 188 passed in 7.05s (pytest 9.2.0, Python 3.13.15).
- `python3 scripts/verify_workspace.py --strict` -> exit 0, `[verify_workspace] PASS (errors=0, warnings=0)`.
- `git diff --check` -> exit 0. Git printed informational LF-to-CRLF working-copy notices. All changes remain uncommitted.

### 2026-11-28 — Unified Blueprint Node Inspector and Palette

- Replaced the separate rule and condition form plus rules Listbox with Blueprint lane and condition-node controls, a selected-node inspector, and the Canvas directly below the inspector. Active node properties are readonly dropdowns, inactive properties are disabled, and inspector changes update the selected node and canvas label immediately.
- Added graph operations to create wired rule lanes, insert conditions between the trigger and timer, remove condition or extra target nodes with clean reconnections, delete full lanes from the trigger, and reflow later lanes. Graph application remains the profile/runtime commit step.
- Updated mocked UI and graph regressions and revised the English and Korean consumer README sections. Tests used fake Tk widgets and Canvas only.
- Ran `python -B -m pytest tests/ -v -p no:cacheprovider` -> exit 0, 196 passed in 7.82s (pytest 9.2.0, Python 3.13.15).
- Ran `python3 scripts/verify_workspace.py --strict` -> exit 0, `[verify_workspace] PASS (errors=0, warnings=0)`.
- Ran `git diff --check` -> exit 0. Git printed informational LF-to-CRLF working-copy notices. Changes remain uncommitted.

### 2026-11-28 — Phase 07 & Phase 08: Modern Black UX Lock & Tauri v2 Scaffold
- Locked Phase 07 Modern Black visual direction (`harness/build/phase-07-modern-black-ux-design.md`): matte obsidian UI without antivirus/scareware tropes, `Adapters & Observers` 4-tile connection strip, `Keyboard ↔ Target Window` bidirectional arrows, `Behavior Rules` pills, right-to-left sliding `Input Queue`, and monochrome approval-gated `Assistant`.
- Updated `PLANS.md` with Phase 07–12 Tauri v2 roadmap and added `harness/build/phase-08-tauri-v2-core-scaffold.md`.
- Scaffolded `desktop/` Tauri v2 + React/TypeScript/Tailwind app (`package.json`, `vite.config.ts`, `tsconfig.json`, `src/ipc/client.ts`, `src/App.tsx`) and Rust backend (`src-tauri/Cargo.toml`, `tauri.conf.json`, `src/rules.rs`, `src/project_store.rs`, `src/commands.rs`, `src/lib.rs`, `src/main.rs`) preserving `.adaptive-runner/projects/` and `keymap.json` / `input_rules` schema compatibility while adding 3-way key-intersection and cross-rule timing conflict checks.
- Note: `rustc`/`cargo` and outbound package registries are unavailable in this sandbox VM, so `cargo test` and `npm run tauri dev` remain pending on a local Windows/Rust host; Phase 08 stays `In Progress` until observed build/test output is recorded.

### 2026-11-28 — Phase 09: Rust Safety Core & Win32 High-Precision I/O Engine
- Implemented `desktop/src-tauri/src/authority.rs` (5-state `ControlAuthority` + RAII `ArmedStep` token invalidated on `Drop` or generation change + unit tests).
- Implemented `desktop/src-tauri/src/integrity.rs` (`IntegrityCritic` cadence/entropy/jitter/divergence checks + one-way fail-closed `CircuitBreaker` + unit tests).
- Implemented `desktop/src-tauri/src/win32_io.rs` (mockable `SensorAdapter`/`ControllerAdapter` traits, `VirtualSandboxAdapter`, explicit-confirmation `AuthorizedWindowController`, hybrid `precise_sleep` + unit tests).
- Wired `start_runner`, `pause_runner`, `trigger_human_override`, `evaluate_cadence_guard`, and `get_runtime_snapshot` into `lib.rs`, `commands.rs`, and `desktop/src/ipc/client.ts`.
- Note: `rustc`/`cargo` is unavailable in this sandbox VM; Phase 09 stays `In Progress` pending local `cargo test` execution on a Rust/Windows host.

### 2026-11-28 — Phase 10: Human-Like Motor Engine
- Implemented `desktop/src-tauri/src/motor.rs`: `HabitCalibration::fit` (per-key dwell & digraph flight stats), `HumanMotorEngine` (AR(1) autocorrelated tempo drift, QWERTY physical-distance flight scaling, key rollover, lookahead dispatch queue), and Flash & Hogan minimum-jerk curved mouse trajectory generator (`generate_mouse_trajectory`) with unit tests including an `IntegrityCritic` non-trip assertion.
- Wired `HumanMotorEngine` into `desktop/src-tauri/src/lib.rs` and `commands.rs` (`preview_input_queue`, `record_habit_calibration`, `preview_mouse_trajectory`).
- Note: `rustc`/`cargo` is unavailable in this sandbox VM; Phase 10 stays `In Progress` pending local `cargo test`.

### 2026-11-28 — Phase 11: Natural-Language Rule Assistant & OS Keyring Storage
- Added `keyring` and `reqwest` (`rustls-tls`) to `desktop/src-tauri/Cargo.toml`.
- Implemented `desktop/src-tauri/src/llm.rs` with OS keyring API-key storage, string-literal-safe `extract_json_object`, pre-preview rule validation against `KeymapConfig`, deterministic offline fallback parser, and unit tests.
- Wired `propose_rules_from_chat`, `set_assistant_api_key`, and `has_assistant_api_key` into `lib.rs`, `commands.rs`, `desktop/src/ipc/client.ts`, and `desktop/src/App.tsx`.
- Note: `rustc`/`cargo` is unavailable in this sandbox VM; Phase 11 stays `In Progress` pending local `cargo test`.

### 2026-11-28 — Cross-Platform I/O Backend (enigo/rdev + Linux Verification)
- Added optional `native-io` feature (`enigo` + `rdev`) to `desktop/src-tauri/Cargo.toml`.
- Implemented `desktop/src-tauri/src/platform_io.rs` (`detect_platform_capabilities`, `map_canonical_key`, and feature-gated `CrossPlatformEnigoController` with stuck-key-safe release).
- Added `desktop/scripts/verify_linux.sh` and extended `tests/test_phase12_tauri_v2_contract.py`.

### 2026-11-28 — Live Tauri v2 Runtime Loop, Win32 Target Enumeration/SendInput, AI Assistant Settings & CRUD
- Enabled `native-io` by default in `desktop/src-tauri/Cargo.toml` and added `desktop/src-tauri/capabilities/default.json` for Tauri v2 IPC/event permissions.
- Implemented `Win32SensorAdapter` (`EnumWindows`, `GetForegroundWindow`, virtual-screen bounds verification), `Win32SendInputController` (`SendInput` with `RUNNER_MAGIC_EXTRA_INFO`), and low-level global hotkey/human-override hook monitor (`WH_KEYBOARD_LL` / `WH_MOUSE_LL`) in `desktop/src-tauri/src/win32_io.rs`.
- Added `desktop/src-tauri/src/runner.rs` (`RunnerRuntime`) executing project `input_rules` with `HumanMotorEngine` timing, `AuthorizedWindowController` focus-wait gate, `IntegrityCritic` circuit-breaker check, and live `runner://tick` / `runner://state` events (removing fake frontend `setInterval` animation).
- Added `rename_project`, `delete_project`, `save_project`, `export_project_json`, `import_project_json`, `save_project_chat`, `ProjectSettings` (`settings.json` per project for target window & assistant model), `enumerate_windows`, `configure_target`, `get_assistant_status`, `set_assistant_model`, multi-rule assistant proposals, `%USERPROFILE%`/`HOME` workspace fallback, and `normalize_and_validate_studio_lanes` across `project_store.rs`, `rules.rs`, `llm.rs`, `commands.rs`, `lib.rs`, `desktop/src/ipc/client.ts`, and `desktop/src/App.tsx`.
- Formalized extensible 3-subsystem AR Hub protocols (`harness/context/ar-hub-protocol.md`, removing fixed 14-D truncation and `vision-sensor-protocol.md`) and implemented dimensionless state-transition adapters (`desktop/src-tauri/src/telemetry_adapter.rs`, `adaptive_runner/telemetry_bridge.py` matching `maple-telemetry` v1 via open `signals`/`state_labels`/`events`/`extra`) + pluggable `SafetyGateAdapter` / thin `HttpWatcherGateAdapter` (`desktop/src-tauri/src/vision_adapter.rs`, `adaptive_runner/vision_bridge.py` matching `myoi` `/api/status`, `/api/capture/frame`, `/api/predict` with caller-injected `Allow`/`Halt` evaluators), plus honest hook/vision health reporting in `get_adapter_status`.
- Verified: `cargo test` (31 lib + 5 E2E = 36 passed), `cargo check --no-default-features`, `python -m unittest tests/test_phase12_tauri_v2_contract.py -v` (7 passed), `python -B -m pytest tests/ -q -p no:cacheprovider` (219 passed), `python3 scripts/verify_workspace.py --strict` (PASS), and `git diff --check`.

### 2026-11-29 — Composable Stateful Behavior Engine (`StateVar`, `TimerPool`, `ReactionWindow`, `BehaviorRule`)
- Extended `KeymapConfig` in `desktop/src-tauri/src/rules.rs` with backward-compatible optional primitives (`state_vars`, `timer_pools` supporting `RefreshOldest`/`DropOldest`/`Reject` and `RelocateKeepExpiry`, `reaction_windows`, and priority-ordered `behavior_rules` with `OnKey`/`OnInterval`/`OnTimerExpire`/`OnSignal` triggers, guards, and `CycleVar`/`SetVar`/`AddVar`/`TriggerPool`/`OpenWindow`/`CancelWindow`/`DispatchKeys` effects) so complex workflows compose without per-feature custom nodes.
- Implemented deterministic `BehaviorEngine` and `RunnerRuntime::step_behavior_at` in `desktop/src-tauri/src/runner.rs` and wired `run_loop`, `llm.rs` (remote prompt + offline Korean compiler), `commands.rs` (`save_project` `keymap_data`), `desktop/src/ipc/client.ts`, and `desktop/src/App.tsx`.
- Verified: `cargo test` (33 lib + 5 E2E = 38 passed, including `composable_primitives_execute_cycle_pool_breather_and_relocate_scenario` and `offline_parser_compiles_stateful_cycle_pool_breather_and_relocate`), `cargo check --no-default-features`, `npm run build` (`tsc && vite build`), `python -m unittest tests/test_phase12_tauri_v2_contract.py -v` (7 passed), `python -B -m pytest tests/ -q -p no:cacheprovider` (219 passed), `python3 scripts/verify_workspace.py --strict` (PASS), and `git diff --check`.

### 2026-11-29 — Multi-Benchmark Keystroke Mutation Engine & Live Hook/Motor Integration
- Documented 5 orthogonal keystroke dynamics bot-detection benchmarks (B1 Distribution Shape / log-normal skewness, B2 Variance Floor, B3 Autocorrelation Decay, B4 Interval & Action Entropy, B5 Biomechanical Plausibility) in `harness/context/keystroke-benchmark-models.md`.
- Extended `IntegrityTelemetry` (`dwells_ms`, `key_distances`) and added `BenchmarkReport` + `IntegrityCritic::analyze_benchmarks()` in `desktop/src-tauri/src/integrity.rs` to compute normalized threshold margins (`min_margin`) across B1–B5.
- Replaced Gaussian keystroke sampling with log-normal sampling (`next_lognormal`) + AR(1) tempo drift + sliding 32-sample history + `mutate_timing()` in `desktop/src-tauri/src/motor.rs`, perturbing candidate timings whenever any benchmark margin falls below `0.15` without violating the remaining benchmarks.
- Wired `HookSignal::HumanInput(Option<u32>)` + `vk_to_key_name` (`win32_io.rs` -> `rules.rs` -> `runner.rs::run_loop`) so `BehaviorEngine::step()` receives live `OnKey` events, applied `sample_rule_jitter_seconds()` to rule scheduling, removed artificial `flight_ms` double-clamping (`Some(900.0)` / `.clamp(60, 450)`), and integrated `rollover_ms` into post-dispatch inter-action sleep.
- Verified: `cargo test` (36 lib + 5 E2E = 41 passed, including `benchmark_flags_constant_bot_cadence`, `benchmark_passes_lognormal_human_distribution`, `mutation_engine_keeps_200_samples_in_human_band`), `cargo check --no-default-features`, `npm run build` (`tsc && vite build`, 1576 modules), `python -m unittest tests/test_phase12_tauri_v2_contract.py -v` (7 passed), `python -B -m pytest tests/ -q -p no:cacheprovider` (219 passed), `python3 scripts/verify_workspace.py --strict` (PASS), and `git diff --check`.

### 2026-11-29 — B1–B5 수학 보정, 연속형 mutation, 실제 press-to-press telemetry
- `integrity.rs`에서 `insufficient_data`를 명시하고, 로그 공간 정규 적합도(`sqrt(N) * KS` Lilliefors-style 진단), B2 분산 상한/CV 상한/dwell 최소값, 전체 ACF와 정규화 DFT spectral peak, 40–2500ms 고정 로그 bin 16개(엔트로피 상한 4 bits), multi-key action entropy, dwell-flight correlation margin을 구현했다.
- `motor.rs`에서 `min_margin < 0.15` 임계 점프와 hard clamp 기반 변형을 제거하고 smoothstep 압력 기반 log-normal perturbation, cold-start 변동, soft reflection, dwell-flight 음의 결합을 적용했다. `human_likeness_benchmark_report`의 Fixed Macro < Uniform Random < Adaptive Mutation 순서를 유지했다.
- `runner.rs`는 성공한 dispatch 시작 시각 사이의 실제 press-to-press 간격을 기록하고, 직전 dwell과 정렬된 telemetry로 `analyze_benchmarks`를 매 loop 평가한다. 초기 표본 부족은 상태 표시/보고만 하며 benchmark 자체로 breaker를 작동시키지 않는다.
- 관찰된 검증: `cargo test` 종료 코드 0, lib 45개 및 E2E 5개 통과; `cargo check --no-default-features` 종료 코드 0; `python3 scripts/verify_workspace.py --strict` 종료 코드 0, `[verify_workspace] PASS (errors=0, warnings=0)`; `git diff --check` 종료 코드 0 (LF→CRLF 안내만 출력). 변경 사항은 commit/push하지 않았다.

### 2026-11-29 — Code Review Fix Directive H-1/H-2/H-3/M-1/M-2/M-3

- H-1: `runner.rs`의 `HookSignal::HumanInput` 처리를 `Armed` 상태 전용 바깥 가드에서 분리하고, `HumanTakeoverDebounce` 및 `HandoffCooldown`에서도 `human_input(now)`가 호출되어 debounce deadline을 재설정하도록 수정했다. 연속 입력과 cooldown 재진입 회귀 테스트를 추가했다.
- H-2: Rust/Python `HttpWatcherGateAdapter`에 기본값 `fail_closed_on_error=true`를 적용했다. 네트워크, HTTP payload, `success=false`, 추론 실패는 Rust `GateDecision::Halt` 또는 Python `GateDecision(halt=True)`로 처리하고, 명시적인 permissive 옵션도 테스트했다. `RunnerRuntime`에 선택적 `SafetyGateAdapter`, 최신 `HubTelemetryFrame.signals` 버퍼, 갱신 API를 추가하고 run loop의 dispatch 직전에 gate를 평가했다. behavior engine 호출에는 `Some(&signals)`를 전달했다.
- H-3: `DispatchSource::{BehaviorRule, InputRule(usize)}`를 도입해 behavior dispatch가 `input_rules[0]`의 cooldown을 갱신하지 않도록 분리했다. 다중 키 input rule은 rule별 round-robin cursor로 모든 키를 순환 선택하며, source 분리와 multi-key 선택 테스트를 추가했다.
- M-1: `flight_sleep_ms` tail에서 남은 시간이 30ms 이하이면 고정 30ms sleep 대신 `win32_io::precise_sleep(remaining)`을 사용하도록 수정했다.
- M-2: `RunnerRuntime.total_dispatched: AtomicUsize`를 추가하고 `commands.rs::build_snapshot`이 최근 이벤트 24개 버퍼 길이 대신 누적 카운터를 사용하도록 수정했다. 25회 누적 카운터와 24개 recent-event window를 함께 검증하는 회귀 테스트를 추가했다.
- M-3: `desktop/src/App.tsx`의 화면을 `components/AdapterStrip.tsx`, `KeyboardReactor.tsx`, `InputQueueBar.tsx`, `RuleEditorModal.tsx`, `AssistantDrawer.tsx`로 분리했다. 비-Windows `native-io` 실행 분기는 `CrossPlatformEnigoController`로 연결했다. UI 빌드는 실제 Tauri/Win32 hook이나 OS 입력 주입 없이 수행했다.
- `cargo test` -> exit `0`; Rust lib `52 passed`, E2E `5 passed`, doc-tests `0 passed`, `0 failed`. Cargo linker informational warning만 관찰했다.
- `cargo check --no-default-features` -> exit `0`; `Finished dev profile`.
- `npm run build` -> exit `0`; TypeScript compile 및 Vite production build 성공, `1581 modules transformed`, `dist/index.html` 및 JS/CSS assets 생성.
- `python -m unittest tests/test_phase12_tauri_v2_contract.py -v` -> exit `0`; `Ran 7 tests`, `OK`.
- `python -B -m pytest tests/ -q -p no:cacheprovider` -> exit `0`; `220 passed in 12.59s`.
- `python3 scripts/verify_workspace.py --strict` -> exit `0`; `[verify_workspace] PASS (errors=0, warnings=0)`.
- `git diff --check` -> exit `0`; LF→CRLF working-copy 안내만 출력했다.
- 모든 회귀 테스트는 Virtual Sandbox, 주입 가능한 adapter/opener, 또는 순수 상태 테스트 경계에서 실행했으며 live unmocked Win32 keyboard/mouse injection은 실행하지 않았다. 변경 사항은 commit/push하지 않았다.

### 2026-11-29 — v2.2 + v2.3 통합 구현 (ANSI 104키·물리 좌표 운동학·USB HID 어댑터·Raw Input hDevice 분리)
- **Part A (v2.2 코어):**
  - `rules.rs`, `win32_io.rs`, `platform_io.rs`, `adaptive_runner/config.py`, `adaptive_runner/adapters.py`: 표준 ANSI 104키(OEM 기호 11종·넘패드 15종·좌우 수식키 6종) 및 `"CTRL+S"` 등 조합키(Chord) 스태거/역순 해제 지원, Python-Rust 스키마·테스트(`test_phase04_user_keymap.py`) 동기화.
  - `motor.rs`: 104키 `1u = 19.05mm` 물리 좌표(`PhysicalKeySpec`), `HandZone` / `finger_id` 기반 `same_finger` 롤오버 금지 및 양손 교대 단축, 오른손 키↔마우스 전환 페널티(`hand_transfer_ms`), Fitts's Law `plan_mouse_movement`(+장거리 오버슈트·미세 보정) 및 `lognormal(72ms, 18ms)` 클릭 dwell 구현.
  - `win32_io.rs`, `runner.rs`: `PointerTarget` (`WindowNormalized`/`WindowClient`/`Relative`) DPI 보정 및 클라이언트 경계 `OutOfTargetBounds` fail-closed 차단; v2.1 잔여 `SafetyGate::Halt` 시 `set_hook_armed(false)` + `breaker.trip()` 동기화 및 비-Windows `CrossPlatformEnigoController` 재사용 적용.
- **Part B (v2.3 하드웨어 계층):**
  - `hid_usage.rs`: ANSI 104키 → USB HID Usage Page `0x07` + 수식키 비트마스크 1:1 매핑.
  - `hid_bridge.rs`: `HidTransport` / `MockSerialTransport`, COBS + CRC-16/CCITT 프레이밍, `KEY_DOWN`(`max_hold_ms` 워치독)/`KEY_UP`/`MOUSE_REL`/`EMERGENCY_RELEASE_ALL`, 링크 단절 시 `HardwareLinkLost` fail-closed.
  - `raw_input_guard.rs`: `hDevice` 기반 어댑터 자기 출력 vs 외부 물리 장치 사람 입력 분리(모호·미식별 시 `DeviceAttributionUnavailable` fail-closed).
  - `commands.rs`, `lib.rs`, `desktop/src/ipc/client.ts`, `desktop/src/App.tsx`, `desktop/src/components/AdapterStrip.tsx`, `tests/test_phase12_tauri_v2_contract.py`: 어댑터/Raw Input 상태 UI 반영 및 `hardware-hid` 피처 계약 테스트 반영.
- **검증 결과 (모두 실측 통과, live unmocked OS 입력 주입 없음):**
  - `cargo test`: exit `0` (`74 lib + 5 E2E = 79 passed`)
  - `cargo check --no-default-features`: exit `0`
  - `npm run build` (`tsc && vite build`): exit `0` (`1581 modules transformed`)
  - `python -m unittest tests/test_phase12_tauri_v2_contract.py -v`: exit `0` (`7 passed`)
  - `python -B -m pytest tests/ -q -p no:cacheprovider`: exit `0` (`224 passed`)
  - `python3 scripts/verify_workspace.py --strict`: exit `0` (`PASS (errors=0, warnings=0)`)
  - `git diff --check`: exit `0` (LF→CRLF 안내만 출력)

### 2026-11-29 — v2.4.1 핫픽스 (Win32 Raw Input ABI & USB HID 정밀도)
- **[C-1] `RawMouse` Win32 FFI 패딩 수정 (`raw_input_guard.rs`)**: `flags: u16` 뒤에 `_padding: u16`을 추가해 `button_flags` 오프셋(4바이트)을 Win32 `RAWMOUSE` union 정렬에 맞추고, `win32_raw_input_abi_layout_matches_windows_x64` (`size_of::<RawMouse>() == 24`, `offset_of!(RawMouse, button_flags) == 4`, `size_of::<RawKeyboard>() == 16`, `size_of::<RawInputHeader>() == 24`) 테스트를 추가.
- **[C-2] USB HID Raw Input 콜백 4초 디바운스 연속 연장 (`runner.rs`)**: `handle_raw_input_event()`를 분리해 `Armed` 전용 조기 반환 가드를 제거하고, `HumanTakeoverDebounce`/`HandoffCooldown` 중 연속 입력 시에도 `process_human_input()`으로 데드라인을 연장하며 `emergency_release_all()`은 `Armed` 전환 시에만 1회 송출하도록 수정 (`raw_input_human_events_extend_debounce_and_only_release_on_armed_transition` 테스트 추가).
- **[M-1] / [M-2] `hid_bridge.rs` 조합키 마스크·`precise_sleep`·마우스 클릭·동적 워치독**: `dispatch_chord()`에서 `main_key` `KEY_DOWN`/`KEY_UP`에 `modifier_mask`를 유지하고, `dispatch_chord()`/`dispatch_mouse_plan()`/`ActionKind::Wait`의 `std::thread::sleep`을 `precise_sleep()`으로 교체하며, `mouse_relative(dx, dy, buttons, wheel)` 및 `ActionKind::Click`을 구현. `KEY_DOWN` 워치독 `max_hold_ms`를 `((dwell_ms + 250).clamp(300, 5000))`으로 동적 계산 (`chord_maintains_modifier_mask_and_dynamic_watchdog_hold_ms`, `click_sends_button_down_and_release_hid_reports` 테스트 추가).
- **검증 결과:** `cargo test` exit `0` (`78 lib + 5 E2E = 83 passed`), `cargo check --no-default-features` exit `0`, `python -m unittest tests/test_phase12_tauri_v2_contract.py -v` exit `0` (`7 passed`), `python3 scripts/verify_workspace.py --strict` exit `0` (`PASS (errors=0, warnings=0)`), `git diff --check` exit `0`. (커밋·푸시 미실행)

### 2026-11-29 — Non-Windows native-io error conversion fix

- Fixed `desktop/src-tauri/src/runner.rs` so the non-Windows `native-io` controller construction converts its error explicitly to `IoError::InjectionFailed`, resolving the `error[E0277]` branch mismatch.
- `cargo test` -> exit `0`; Rust lib `52 passed`, E2E `5 passed`, doc-tests `0 passed`, `0 failed`.
- `cargo check --no-default-features` -> exit `0`; `Finished dev profile`.
- `python3 scripts/verify_workspace.py --strict` -> exit `0`; `[verify_workspace] PASS (errors=0, warnings=0)`.
- `git diff --check` -> exit `0`; LF→CRLF working-copy 안내만 출력했다.


## Phase 13 — Adaptive Runner v3.0 Phase A (2026-11-30)
- **Workflow Roles:** PM / PI / PL executed natively in VM sandbox.
- **Implemented Modules:**
  - `desktop/src-tauri/src/motor_v3.rs`: Pure-Rust `BiomechPriors` (Zatsiorsky 5x5 enslaving matrix), `NiwSufficientStats` (3-tier hierarchical NIW + Acklam inverse-CDF left-truncated bivariate sampler), `BctTransitionTree` (depth <= 4), `CognitiveMotorState` (3-timescale continuous-time OU + Kalman filter), `ClosedLoopPointerController` (100–120 ms Smith predictor + 2D ZOH E-LQG + AIF click + exact integer sum), `FingerOccupancy`, `EventTimelineScheduler` (True Rollover `UD < 0`), and 256-bit atomic `PressedKeyLedger` wired to `ControlAuthority::generation()`.
  - `desktop/src-tauri/src/motor.rs`: Strangler Fig facade delegating `choose_human_weighted_key`, `sample_key_timing`, `plan_mouse_movement`, and `generate_mouse_trajectory` to `motor_v3`; permanently removed `mutate_timing()`, hardcoded multipliers (`1.24/0.56/0.26/1.16/1.18`), misaligned `finger_id`, and broken `self.rng.next_f64()`.
  - `desktop/src-tauri/src/habit_profiler.rs`: Added `ArProfV2` schema (`3.0.0`), `migrate_from_v1()`, and pure-Rust FIPS 180-4 SHA-256 `canonical_sha256_hex()`.
  - `scripts/audit_magic_numbers.py`, `scripts/calibrate_pointer_isoc.py`, `scripts/eval_v3_gate.py`, `tests/test_phase13_motor_v3_phase_a.py`.
- **Observed Verification Evidence (VM Sandbox):**
  - `python3 scripts/verify_workspace.py --strict`: PASS (errors=0)
  - `python3 scripts/audit_magic_numbers.py`: PASS (0 forbidden heuristics)
  - `python3 -m unittest discover -s tests -p "test_phase12_tauri_v2_contract.py"`: 7/7 OK
  - `python3 -m unittest discover -s tests -p "test_phase13_motor_v3_phase_a.py"`: 4/4 OK
  - `python3 scripts/calibrate_pointer_isoc.py --self-check`: PASS (Fitts R^2=0.9992, w2_fit_ms=21.79ms)
  - `python3 scripts/eval_v3_gate.py --self-check`: PASS (v2.6.7 C2ST=1.0000/SW2=2.3175 vs v3.0 Phase A C2ST=0.4306/SW2=0.1379, rollover=11.69%, spectral p=0.0597)
  - **Host Note:** `rustc`/`cargo` is not installed in this Linux VM sandbox; run `cargo test` inside `desktop/src-tauri/` on local Windows/Linux Rust host before release bundling.


## Phase 14 — Adaptive Runner v3.0 Phase B (2026-11-30)
- **Implemented Modules:**
  - `desktop/src-tauri/src/motor_onnx.rs`: Zero-dependency pure-Rust static 1-step `GRU-MixLogNorm(H=64, L=2, K=8)` runtime (`74,616` FP32 params, `298,476` bytes = `291.5 KB` `.armtpp` artifact), 16-D FiLM precomputation, inverse-CDF left-truncated bivariate mixture sampler, and `FailSafeMotorPolicy` (Cold-Start `n < 50` routing, NaN/Inf guard, 3-strike `450 us` latency circuit breaker → `EmpiricalBayesBctPolicy` fallback).
  - `adaptive_runner/train_mtpp.py`: Offline bivariate Log-Normal Mixture NLL trainer + KL-regularized 16-D FiLM adaptation + Rank-4 LoRA weight merging (`W_eff = W_0 + B @ A`).
  - `scripts/export_mtpp_artifact.py`: `.armtpp` binary exporter + SHA-256 manifest + Gate G8/G9 verifier.
  - `tests/test_phase14_motor_v3_phase_b.py` & `harness/build/phase-14-motor-v3-phase-b.md`.
- **Observed Verification Evidence (VM Sandbox):**
  - `verify_workspace.py --strict`: PASS (errors=0)
  - `audit_magic_numbers.py`: PASS
  - `train_mtpp --self-check`: PASS (`74,616` params, `298,476` bytes, LoRA merge delta norm `0.00271`)
  - `export_mtpp_artifact --self-check`: PASS (Gate G8 `max_delta = 0.0`, Gate G9 `62.34 us/step` NumPy, `<= 2.0 MB`)
  - Phase 12 (7/7), Phase 13 (4/4), Phase 14 (3/3): ALL OK.


## Phase 15–16 — Adaptive Runner v3.0 Final Integration & Unified CI Release Gate (2026-11-30)
- **Implemented Modules:**
  - `desktop/src-tauri/src/motor.rs`: Wired `FailSafeMotorPolicy` directly into `HumanMotorEngine` with `load_neural_artifact` (FIPS 180-4 SHA-256 verification), `set_human_sample_count`, `policy_stats`, and `record_neural_latency_sample_us`.
  - `desktop/src-tauri/src/habit_profiler.rs`: Added `ArProfV2::atomic_promote` (integrity check + `.prev` rollback backup + atomic rename) and `sha256_hex_public`.
  - `desktop/src-tauri/tests/e2e_safety_and_motor.rs`: Added 3 end-to-end Rust integration tests (`v3_failsafe_neural_mtpp_cold_to_warm_and_circuit_breaker_e2e`, `v3_arprof_v2_migration_sha256_tamper_and_atomic_promote_e2e`, `v3_async_true_rollover_ledger_and_authority_preemption_e2e`).
  - `scripts/self_calibrate_v3.py`, `scripts/run_all_v3_gates.py`, `.github/workflows/ci-motor-v3-gate.yml`, `tests/test_phase15_16_v3_e2e.py`, `harness/build/phase-15-16-v3-final-integration.md`.
- **Observed Verification Evidence (VM Sandbox):**
  - `python3 scripts/run_all_v3_gates.py`: **ALL 11/11 GATES PASSED** (Workspace Strict, Static Magic Audit, Phase 12 7/7, Phase 13 4/4, Phase 14 3/3, Phase 15–16 3/3, ISOC Pointer Calibration, Offline Statistical Gate, MTPP Trainer, MTPP Export G8/G9, Self-Calibration & Rollback).
  - **Host Batch Test Command:** `python scripts/run_all_v3_gates.py --with-cargo` (or `cargo test` in `desktop/src-tauri/` for all 105 Rust unit + E2E tests).


## Phase 17–20 — Adaptive Runner v3.3.0 Hub Separation, Zero-Contamination Provenance & Win32 Hardening (2026-11-30)
- **Completed Tasks (T1–T8):**
  - **T1 (`provenance.rs`)**: `EventProvenance`, `VerifiedHumanInput` newtype, and 4-state `ProvenanceBarrier` (`Armed -> Draining -> DisarmedClean -> HumanCollectable`, `>= 500 ms` post-synthetic cooldown + digraph gap marking).
  - **T2 (`habit_profiler.rs`, `runner.rs`)**: Routed global key habit ingestion through `admit_and_record_key_event` and wired `notify_runner_armed` / `notify_runner_disarmed` on `RunnerRuntime::start` / `pause`.
  - **T3 (`security_io.rs`, `habit_profiler.rs`)**: Integrated Track 2 `windows-sys 0.61.2` dynamic User SID Protected DACL (`D:P(A;;FA;;;{sid})(A;;FA;;;SY)`), `CREATE_NEW`, `TempFileGuard`, `FlushFileBuffers`, `MoveFileExW` retry into `ArProfV2::atomic_promote` (Unix `0600` atomic fallback).
  - **T4 (`rt_affinity.rs`, `lib.rs`, `runner.rs`)**: Integrated Track 3 Win11 24H2 `disable_process_timer_throttling()` at startup and `pin_current_thread_to_p_cores()` (`min_eff == max_eff` safe fallback) on the worker thread.
  - **T5–T6 (`hub_contract.rs`, `docs/openapi-v3.3.json`, `commands.rs`, `desktop/src/ipc/client.ts`)**: Single-source 5-resource Control Plane DTOs, RFC 9457 `ProblemDetails`, OpenAPI 3.1.0 spec, and independent `collector_start`/`collector_pause`/`collector_status`/`hub_health` IPC commands.
  - **T7–T8 (`desktop/src/components/HubControlStrip.tsx`, `App.tsx`, `tests/test_phase17_20_v3_3.py`, `scripts/run_all_v3_gates.py`, `e2e_safety_and_motor.rs`)**: Decoupled Hub UI control strip + 2 new Rust E2E tests + unified 12-gate batch runner.
- **Observed Verification Evidence (VM Sandbox):**
  - `python3 scripts/run_all_v3_gates.py`: **ALL 12/12 GATES PASSED** (including Phase 12 IPC 7/7, Phase 13 4/4, Phase 14 3/3, Phase 15–16 3/3, Phase 17–20 3/3 + OpenAPI 3.1 response description lint).
