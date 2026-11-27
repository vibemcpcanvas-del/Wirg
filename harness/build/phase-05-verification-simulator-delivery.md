# Phase 05 Part 2B — End-User Sandbox Studio and Delivery

- **Status:** Complete
- **Branch:** phase-05-verification-simulator-delivery
- **Predecessors:** Phase 05 Parts 1A/1B standalone I/O simulator and Part 2A bridge/keymap customizer
- **Scope:** Headless studio controller, Tk customizer panel, sandbox CLI, JSONL state export, documentation, and delivery evidence

## Contract

Deliver a usable GUI for ordinary users to inspect simulated keyboard events, customize action/control bindings, capture and test keys, and save or load JSON keymaps. Connect the GUI to the Layer 1 simulator and Layer 2 adaptive bridge. Expose the same launcher through `python -m adaptive_runner --mode sandbox` and `adaptive-runner-sandbox`. Preserve existing offline and explicitly gated live CLI behavior.

## Invariants and Acceptance

- Keep the controller unit-testable without a display. Automated tests do not construct a Tk root, enter `mainloop`, invoke Win32 injection, or start OS hooks.
- Keep `io_simulator/` independent from `adaptive_runner` and PyTorch. The adaptive studio composes the reusable Layer 1 GUI through its simulator, event/reset callbacks, and panel hook.
- Resolve events to readable role/action, canonical key, dwell and interval milliseconds, reward, active hotkeys, validation feedback, and a 14-D JSONL row count.
- Capture the next key press as a binding edit. Suppress its action reward, report conflicts clearly, and preserve active and saved maps on invalid edits. Successful edits update bridge classification immediately.
- Keep selector rows synchronized for every configurable action and both control hotkeys. Test, reset, load, and save update the visible and bridge state consistently.
- Write live 14-value JSONL state rows that `JsonlStateSource` can read. Keep the sandbox IPC bound to loopback and validate its port range.
- Preserve `sim`, `fit`, `audit`, `replay`, and all existing live-mode safety gates. Document commands and proven/unproven boundaries in English and Korean.

## Red → Green → Refactor → Verify

1. **Red:** Add headless controller, capture/conflict, keymap synchronization, JSONL parity, full offline pipeline, and mocked CLI launch tests. Record the initial missing-controller collection failure and any later failing assertion before fixes.
2. **Green:** Implement controller and bridge capture suppression, the Tk studio panel and launcher, sandbox CLI flags and console script, and end-user documentation.
3. **Refactor:** Keep Tk widgets in a view helper, studio state in a headless controller, and the standalone simulator package decoupled. Keep live CLI dispatch unchanged.
4. **Verify:** Run the full requested pytest suite, a temporary-directory non-live CLI and IPC smoke, both strict workspace-verifier commands, and `git diff --check`. Append only observed outputs and a 1:1 Proven/Unproven table to `harness/build-log.md` before marking Complete.

## Verification Boundaries

Automated evidence covers controller event resolution, capture and conflict preservation, binding synchronization, JSONL state shape and source parity, the offline CLI pipeline, parser help and mocked launcher arguments, Layer 1 core/IPC behavior, and repository checks. It does not establish visual rendering on every Windows display, physical key behavior, real OS hooks, Win32 delivery, or external application behavior. No test starts a live Tk event loop.
