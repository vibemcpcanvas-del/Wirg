# Phase 05 Parts 1A + 1B: Standalone I/O Simulator Layer 1

- **Status:** Complete
- **Branch:** phase-05-verification-simulator-delivery
- **Scope:** Deterministic core and IPC, generic verification target window, standalone CLI

## Contract

Deliver a standalone io_simulator package with no imports from adaptive_runner or PyTorch. The deterministic core tracks keyboard and mouse state, timing, pointer movement, and bounded event history. Its JSON IPC supports stdio and loopback TCP. The reusable Tk target exposes a pure controller for synthetic events, held state, telemetry, formatted rows, and listeners. IPC events reach the GUI through a thread-safe queue drained by Tk's after callback on the UI thread. The standalone CLI provides window, stdio, and TCP modes plus optional NDJSON event logging.

## Invariants and Acceptance

- Keep every io_simulator module independent of adaptive_runner and torch, with no Tkinter imports in core.py or ipc.py.
- Load Tkinter only when constructing the GUI window. Headless package, controller, CLI, help, and stdio use must not require a display.
- Reject malformed core events before mutation and retain deterministic bounded event history.
- Return one structured JSON response for each NDJSON request and retain service availability after invalid input.
- Keep simulator access synchronized across UI and IPC threads. Queue IPC event notifications and perform all widget updates on the UI thread.
- Expose a generic target, live held-key/button and pointer status, dwell and interval telemetry, scrollable monospace log, reset action, and an optional panel hook.
- Verify synthetic event handler parity, repeat-key deduplication, listener callbacks, module isolation, stdio CLI, and TCP CLI without starting Tk mainloop or OS input hooks in tests.

## Red -> Green -> Refactor -> Verify

1. **Red:** The existing Part 1A tests were present on workspace entry. The new Part 1B regression tests first failed collection because io_simulator.gui did not exist.
2. **Green:** Implement the standard-library core and IPC, Tk-independent controller, lazy Tk window, CLI entrypoints, and event logging.
3. **Refactor:** Keep the GUI controller separate, protect shared simulator state, enqueue IPC notifications, and make Tk widget updates only from scheduled UI callbacks.
4. **Verify:** Run the complete pytest suite, python -B scripts/verify_workspace.py --strict, and git diff --check. Record observed results in harness/build-log.md.

## Verification Boundaries

Automated checks cover deterministic state transitions, direct and IPC event handling, CLI stdio/TCP subprocesses, lazy imports, and strict workspace rules. Tests do not create a Tk window, run a Tk event loop, exercise physical devices or OS hooks, or validate platform-specific visual presentation.
