# Phase 06 — User-Defined Input Rules & Safe Humanistic Selection

**Branch:** `phase-06-custom-rules-policy`  
**Base:** `0ffa7b9f317a5286fca57b863f8e01f9a8098381`  
**Commit policy:** leave changes uncommitted

## Objective

Extend the existing keymap, authorized decision, and controller dispatch path with validated user rules for key selection, state-conditioned applicability, per-key minimum spacing, and periodic refresh. Keep behavior-model timing subordinate to applicable rules and existing safety gates. Preserve legacy keymaps and the `7월 22일.py` compatibility exports.

## Contract

- `KeymapConfig.input_rules` is optional and immutable. Each rule names one or more configured action/noise keys, optional AND-combined conditions on finite state values 0–13, an optional minimum interval, and an optional refresh interval.
- Invalid fields, unsupported keys/operators, out-of-range conditions, invalid intervals, and refresh intervals shorter than minimum spacing fail during keymap loading.
- Inapplicable rules are ignored. Applicable key sets intersect. An empty intersection or incompatible active timing rules raise before dispatch and flow through the existing fail-closed circuit breaker.
- Refresh deadlines force the due key ahead of other action preferences. Minimum-spacing checks exclude a key until its interval elapses. A key with no prior dispatch is eligible immediately and its refresh clock starts at runner construction.
- `WAIT` remains eligible while no refresh is due. Once a refresh is due, only a due key is eligible. Behavior-model dwell and action-delay samples are bounded by configured refresh timing.
- Candidate action indices reach the existing learner before epsilon/Q selection. A concrete selected key travels in `KinematicAction` and is validated against the existing keymap by the adapters.
- Rule evaluation occurs only after the existing authorized-step token and valid-observation checks. Existing breaker, live-mode, adapter authorization, attribution, and integrity handling remain in the dispatch flow.
- Keymaps without rules preserve their established key/action resolution and timing behavior. The compatibility entrypoint and its `__all__` remain unchanged.

## Red → Green → Refactor → Verify

1. **Red** — Added offline tests for legacy keymaps, condition matching, key timing, invalid/conflicting rules, safety gates, concrete key dispatch, and learner filtering. The initial run failed because `KeymapConfig` did not yet expose `input_rules`.
2. **Green** — Added immutable rule/condition configuration, constrained action selection, concrete-key dispatch validation, and timing bounds. The focused test module passed 13 tests.
3. **Refactor** — Kept parsing in `config.py`, candidate filtering in `application.py` and `learning.py`, and key resolution in existing adapters. `environment.py` and the compatibility entrypoint required no changes.
4. **Verify** — Final full-suite, bounded CLI/simulation smoke, strict JSON and text workspace verification, and diff check are recorded in `harness/build-log.md`.

## Acceptance

- No rule can authorize dispatch without existing authorization and a `VALID` observation.
- User rules cannot override authority, live-mode gates, or circuit-breaker state.
- An invalid or conflicting rule cannot dispatch an action. Applicable key and timing constraints govern the selected action and concrete dispatched key.
- Existing keymaps load without `input_rules` and retain their established key bindings.
- Tests use mocked adapters and do not run OS hooks, `SendInput`, or a blocking Tk mainloop.
- Final verification output and uncommitted status are recorded in the build log.
