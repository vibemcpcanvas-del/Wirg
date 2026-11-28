# Phase 08 — Tauri v2 App Scaffold & Rust Data Compatibility Layer

**Status:** `In Progress` (Scaffolded in `desktop/`; local `cargo test` and `npm run tauri dev` required on a Rust/Node host)

## Objective

Create the `desktop/` Tauri v2 + React/TypeScript/Tailwind application implementing the locked Phase 07 Modern Black layout and port the keymap, input-rule validation, and project-store persistence layer to Rust with full compatibility for existing `.adaptive-runner/projects/` workspaces.

## Contract

- `desktop/src-tauri/src/rules.rs` parses and validates `KeymapConfig`, `InputRule`, and `InputCondition` with identical field names and bounds (`state_index` 0..=13, intervals 0..=3600s, `refresh >= minimum`, hotkey overlap rejection) to `adaptive_runner/config.py`, plus fixes multi-rule key-intersection and cross-rule timing conflict checks.
- `desktop/src-tauri/src/project_store.rs` reads and atomically writes `.adaptive-runner/projects/<project-id>/` (`meta.json`, `keymap.json`, `graph.json`, `chat-history.jsonl`, `active-project.json`) compatible with `adaptive_runner/project_store.py`.
- `desktop/src-tauri/src/commands.rs` exposes typed Tauri v2 IPC commands for project CRUD, rule updates, adapter status snapshots, and humanized input-queue previews.
- `desktop/src/App.tsx` renders the locked Phase 07 Modern Black UI with live sliding `Input Queue`, `Adapters & Observers` status tiles, `Keyboard ↔ Target Window` signal indicators, rule pills, and approval-gated `Assistant` drawer.
- Existing Python modules (`adaptive_runner/`, `io_simulator/`) and `scripts/verify_workspace.py` remain untouched and passing.
