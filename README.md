# Wirg v4.0 (Cleanroom)

Pure-Rust cleanroom implementation of **Adaptive Runner**, architected as a POSIX-compliant userspace ("GNU") running against a strict Governance Kernel ABI.

> The frozen `v3.4.0` prototype baseline is preserved under tag `archive/v3.4.0-prototype`.

## Architecture (Hexagonal / POSIX Syscall Boundary)

- `docs/USER_FLOW_CONTRACT.md` — Official 6-step human interaction contract
- `docs/STATE_TRANSITION_CONTRACT.md` — Fail-Closed FSM state transition contract
- `docs/KERNEL_ABI_CONTRACT.md` — 5-port POSIX-style Governance Kernel ABI specification
- `crates/wirg-abi` — Zero-dependency, `#![forbid(unsafe_code)]` syscall trait boundary & deterministic test doubles
- `crates/wirg-core` — Pure functional core (`#![forbid(unsafe_code)]`, `authority`, `rules`, `motor`, 256-case `proptest`)
- `crates/wirg-adapters` — Isolated Win32 I/O (+ Korean IME `VK_PROCESSKEY` fallback), HTTP LLM (4096+ tokens / truncation guard), and atomic secure storage adapters
- `desktop/` — Thin Tauri v2 + React desktop shell strictly implementing the 6-step User Flow (11 IPC commands, live in-memory `Monitor Graph`, system tray)

## Sprint Status

- **Sprint 0 (Done):** Kernel ABI (`wirg-abi`), workspace scaffold, Day-0 external security gates
- **Sprint 1 (Done):** Pure functional core (`authority`, `rules`, `motor`) + 256-case stateful `proptest`
- **Sprint 2 (Done):** Isolated OS/LLM/Storage adapters (`wirg-adapters`) + Windows Win32 FFI CI
- **Sprint 3 (Done):** Thin Tauri v2 + React desktop shell (`desktop/`) + Windows Release CI
