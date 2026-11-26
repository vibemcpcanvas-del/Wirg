# Phase 01: Baseline Audit, Safe Mocking & Characterization Tests

- **Status:** `Complete`
- **Branch:** `phase-01-baseline-audit-mocking`
- **Canonical baseline:** `7월 22일.py` as staged, unchanged in this phase
- **Approval:** Explicitly authorized by the user for Phase 01

## Objective
Characterize the staged prototype, make its side-effect boundaries auditable through isolated mocks, and record proven, disproven, and untested claims before any modular refactor. The reverse-engineered research baseline is the behavioral reference, not a correctness guarantee.

## Scope and Boundaries
- Add tests and test-only mock harnesses. Do not edit `7월 22일.py`, trigger live input capture/injection, invoke Win32 APIs, or create/run Tk windows or event loops.
- Parse or execute only bounded definitions from the baseline under injected fakes. Test collection must not import the baseline module or require `pynput`.
- Model the observer output as 20 samples at a nominal 10 Hz, each with 17 values: 11 tracked-key indicators, 4 mouse values, and 2 OS metadata values. Keep platform observation and action dispatch at abstract mock boundaries.

## Static Audit Anchors
- `DualStreamFusionNet` (baseline lines 140–165): 14-value state MLP, 20x17 time-series LSTM at 10 Hz, 128-value fusion, and 10 action outputs.
- `DualStreamOnlineAgent` (168–235): replay-free one-step TD(0), single-transition updates, SmoothL1 loss, gradient norm clip 1.0, reward clipping in the main loop to `[-10.0, 10.0]`, hard target sync every 500 updates, and epsilon decay from 0.99 toward 0.05.
- `GameEnv` (69–135), `on_human_input`, `resume_bot`, and `main_loop` (339–405): intervention score/risk adjustment, `V(s) = score - 0.5 * risk_score`, authority gating, 4.0-second restartable debounce, and 0.5-second post-handoff dispatch delay.
- `time_series_observer_loop` (43–63, 241–333) and overlay (411–448): inspect only the abstract 17-value observation schema and dispatch boundaries. No real sensor or GUI execution.

## Authority Protocol Contract
The test-only deterministic harness models `Disarmed(active=False) -> Armed(active=True) -> HumanTakeoverDebounce (4.0 s quiet timer) -> HandOffCooldown (0.5 s) -> Armed`, with `ShutdownCheckpoint` terminal and reachable from every nonterminal state.

- Only `Armed` authorizes agent dispatch. Dispatch is rejected in every other state.
- Human input from `Armed` immediately revokes authority and starts a 4.0-second monotonic quiet-period timer. Further input during debounce resets the deadline.
- Timer expiry enters `HandOffCooldown` while authority remains disabled. Agent authority returns only after the full 0.5-second cooldown.
- Shutdown from any nonterminal state revokes authority, cancels pending timers, writes the mock checkpoint once, and is terminal. No transition out of shutdown is legal.
- Timer advancement is deterministic and test-controlled. No background timer thread, OS input, device, or GUI is used by the harness.

## Phase 01 Audit Claims
Tests must reproduce the following observations without silently repairing the baseline:
- `online_learn` is called irrespective of `active`, so a selected action can receive TD credit while agent dispatch is disarmed.
- `simulating` is shared across input and action threads without synchronization, and `execute_action_internally` holds `env.lock` across a sleep.
- Listener/timer paths call Tk methods through `root.after`, creating cross-thread Tk access.
- `torch.load` has no `weights_only=True` argument or checkpoint schema validation.
- `update_raw_state` accepts only length 14 but is not wired to the control path; model-facing 14-value inputs lack explicit validation.

The mock protocol is a safety specification for subsequent phases. Its tests do not establish that the current baseline conforms. Record any baseline mismatch as disproven or fail-closed, and identify behavior that cannot be established statically as untested.

## Verification and Acceptance
- Run `pytest`.
- Run `python3 scripts/verify_workspace.py --strict --json` and `python3 scripts/verify_workspace.py --strict`.
- Run `git diff --check`.
- Record directly observed command results and a 1:1 Proven vs Unproven/Fail-Closed table for each required claim in `harness/build-log.md`.
- Confirm `7월 22일.py` remains byte-identical to the Phase 00 baseline and report the observed digest. Do not commit or push.
