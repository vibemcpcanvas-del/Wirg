# GOALS.md

## Project Purpose
- Analyze, test-harden, and modularize the `7월 22일.py` Dual-Stream Online DQN runner prototype (`DualStreamFusionNet`, `DualStreamOnlineAgent`, `GameEnv`, OS keyboard/mouse/IME time-series observer, human-intervention safety/penalty loop, and Tkinter overlay) within a deterministic Codex CLI engineering harness.

## Desired Outcomes & Success Conditions
- Deterministic verification (`python3 scripts/verify_workspace.py --strict`) passes on every commit.
- Every implementation phase is backed by reproducible automated tests (with mocked OS/GUI boundaries) and observed evidence in `harness/build-log.md`.
- Clear separation between pure RL/state-vector logic, OS input/sensor adapters, and UI rendering while preserving fail-closed human-override controls.

## Scope & Explicit Non-Goals
- **In Scope**: Repository-local harness, phase contracts, future approved modularization, isolated unit/concurrency/safety tests, and deterministic verification scripts.
- **Non-Goals**: Unapproved live OS input injection during automated tests, committing `.pth` model weights or secrets, silent test deletions, or undocumented architecture drift.

## Security, Reliability & Recovery Constraints
- Zero-trust validation for persisted checkpoints (`torch.load` safety and state-dict schema checks), raw 14-D state inputs, and OS/UI boundaries.
- Fail-closed human intervention invariant: human keyboard/mouse activity must reliably pause automated input, protect shared state with thread-safe locking, and preserve clean shutdown/checkpoint save behavior.
- Every phase must run on an isolated Git branch or `git worktree` with small rollback checkpoints.
- No secrets, tokens, or credentials committed to repository files or logs.
