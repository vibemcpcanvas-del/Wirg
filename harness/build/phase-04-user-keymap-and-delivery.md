# Phase 04: User Keymap and Delivery

- **Status:** Complete
- **Branch:** phase-04-user-keymap-and-delivery
- **Baseline:** Phase 03 modular runner and offline statistical CLI
- **Approval:** Explicitly authorized by the user for Phase 04

## Contract

Add immutable JSON-configurable keyboard mappings for action dispatch, noise actions, operator hotkeys, and the 11 keyboard features in the existing 17-value sensor observation. Preserve default bindings and compatibility entrypoints. Extend replay reporting with integrity metrics over sampled actions and provide concise usage and verification-boundary documentation.

## Invariants and Acceptance

- Default action, noise, and tracked-key mappings match the existing configuration. KEYBOARD_DIM remains 11 and TIME_SERIES_DIM remains 17.
- Accept only supported key names and string values. Require all non-WAIT/non-NOISE actions, non-empty noise bindings, and exactly 11 tracked keys. Reject equal control hotkeys and controls overlapping actions or noise keys.
- Win32 and Pynput controllers dispatch configured action/noise keys. Both sensor adapters use configured controls, debounce held/repeated hotkeys, and project configured tracked keys into the unchanged observation schema.
- The CLI accepts --keymap for every mode and prints an editable default JSON template. Live mode retains --confirm-live, --authorized-window, --model, and Windows gates.
- Replay preserves input-log integrity metrics and adds separate IntegrityCritic metrics for sampled replay actions.
- Tests use fake APIs, controllers, callbacks, and temporary files. Never start OS hooks, invoke real Win32 injection, or run a GUI loop.
- Document module, installed-command, and compatibility entrypoints, offline workflow, keymap use, live gates, and proven versus unproven behavior.

## Red -> Green -> Refactor -> Verify

1. **Red:** Add tests for default parity, JSON loading and rejection cases, mocked adapter dispatch/sampling, custom hotkeys and repeat debounce, tracked-key order, CLI modes, replay integrity, and default template printing. Observe those tests fail before implementation.
2. **Green:** Implement normalized immutable keymaps, inject them into adapters and application composition, add CLI loading and printing, and report sampled-action integrity separately from input-log integrity.
3. **Refactor:** Preserve constructor compatibility and the legacy 7월 22일.py export set. Keep offline trace processing independent of OS input and GUI runtime.
4. **Verify:** Run python -B -m pytest tests/ -v -p no:cacheprovider, python -B -m adaptive_runner --help, and a temporary-directory custom-keymap sim/fit/audit/replay smoke. Remove temporary files. Then run both strict workspace-verifier commands and git diff --check. Record observed results and limits in harness/build-log.md.

## Proven and Unproven Boundaries

Mocked tests can establish key normalization, adapter dispatch decisions, event debounce, configured observation features, and CLI report structure. Offline simulation, fitting, audit, and replay do not establish physical key delivery, live hook reliability, timing under Windows workloads, foreground focus stability, GUI behavior, or real-world behavioral calibration. No live mode or hardware input is part of phase verification.
