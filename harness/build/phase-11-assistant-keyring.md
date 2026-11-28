# Phase 11 — Natural-Language Rule Assistant & OS Keyring Storage

**Status:** `In Progress` (`desktop/src-tauri/src/llm.rs` implemented and wired into Tauri IPC & React Assistant drawer; local `cargo test` required on a Rust host)

## Objective

Move natural-language rule proposal into the Rust backend with OS keyring API-key storage (`keyring`), string-literal-safe JSON extraction (fixing the Python `llm_chat.py` brace-counting bug), pre-preview rule validation, and an offline deterministic fallback when no API key is set.

## Contract

- `llm.rs`: `save_api_key` / `load_api_key` use `ADAPTIVE_RUNNER_API_KEY` or OS credential storage (`keyring`) instead of plain-text `.txt` files.
- `extract_json_object` tracks string literals and escape sequences so literal `}` characters inside Korean explanations never truncate responses.
- Every proposed rule is validated against the active `KeymapConfig` (including multi-rule conflict checks) before the UI displays the approval preview card.
- `commands.rs` exposes `propose_rules_from_chat`, `set_assistant_api_key`, and `has_assistant_api_key`, connected directly to `desktop/src/ipc/client.ts` and `desktop/src/App.tsx`.
