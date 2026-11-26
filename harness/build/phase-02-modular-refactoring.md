# Phase 02: Modular Refactoring & Safety Hardening

- **Status:** `Complete`
- **Branch:** `phase-02-modular-refactoring` (branched from `phase-01-baseline-audit-mocking`)
- **Baseline:** `7월 22일.py`, characterized in Phase 01
- **Approval:** Explicitly authorized by the user for Phase 02

## Objective
Split the prototype into independently testable environment/learning logic, authority protocol, injectable sensor/controller adapters, presentation boundary, and thin entrypoint. Preserve the behavioral baseline while enforcing explicit authority, fail-closed input/checkpoint validation, and thread ownership.

## Invariants and Acceptance
- Preserve 14-state / 20x17-sequence / 10-action network, replay-free online TD(0), SmoothL1, gradient clip 1.0, target sync every 500 updates, epsilon 0.99 to 0.05, value shaping `score - 0.5 * risk_score`, intervention penalty `(-20, +69)`, reward clip `[-10, 10]`, four-second quiet debounce, half-second handoff cooldown, 17 observation values, and 10 Hz sampling.
- Model explicit Disarmed, Armed, HumanTakeoverDebounce, HandOffCooldown, and terminal ShutdownCheckpoint states. Invalid transitions reject safely. Only an authorized Armed step may dispatch an action or call `online_learn`.
- Validate exactly 14 finite numeric state values at environment and model boundaries. Reject malformed model shapes and non-finite values. Load only `weights_only=True` checkpoints after key/shape validation and surface failures. Shutdown saves once.
- Protect authority, environment, sensor, and simulation state with documented lock ownership/order. Never sleep while holding `env.lock`. Presentation runtime calls, including existence checks, execute only on its UI thread. Background callbacks communicate by a thread-safe queue.
- Inject state feeder, sensor/controller, clock/sleeper, and presentation ports. Automated tests use fakes and have no OS, device, optional-input-package, or GUI side effects.
- Keep `7월 22일.py` as a side-effect-free compatibility entrypoint. Do not commit or push.

## Red -> Green -> Refactor -> Verify
1. **Red:** Add focused tests for finite 14-D validation, architecture and update constants, legal/illegal authority transitions, dispatch/learning gating, shutdown save-once, checkpoint schema/load failures, sensor observation shape, simulation synchronization, and queued UI scheduling.
2. **Green:** Implement the smallest coherent module batches for environment, learning, authority, adapters, presentation, application composition, and entrypoint.
3. **Refactor:** Remove duplicated prototype logic and stale defect assertions while retaining behavior characterization. Document lock discipline and thread ownership at the relevant boundaries.
4. **Verify:** Run `python3 -m pytest tests/ -v`, `python3 scripts/verify_workspace.py --strict --json`, `python3 scripts/verify_workspace.py --strict`, and `git diff --check`. Inspect final diff and branch. Append observed outputs and a one-to-one Proven vs Unproven / Fail-Closed table to `harness/build-log.md`.

## Learning Credit Rule
TD(0) credit is assigned only to a previously dispatched action when the next observation remains in an authorized Armed step. The 0.35-second pacing delay does not create a transition for an action that was never sent.

## Unproven Runtime Scope
Do not start live keyboard/mouse listeners, OS injection, Tk windows, or GUI event loops during automated verification. Hardware and GUI behavior can only be reported as unproven unless separately exercised in an authorized runtime environment.
