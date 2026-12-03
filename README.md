# Wirg v4.0 (Cleanroom)

Pure-Rust cleanroom implementation of **Adaptive Runner**, architected as a POSIX-compliant userspace ("GNU") running against a strict Governance Kernel ABI.

> The frozen `v3.4.0` prototype baseline is preserved under tag `archive/v3.4.0-prototype`.

## Architecture (Hexagonal / POSIX Syscall Boundary)

- `docs/USER_FLOW_CONTRACT.md` — Official 6-step human interaction contract
- `docs/STATE_TRANSITION_CONTRACT.md` — Fail-Closed FSM state transition contract
- `docs/KERNEL_ABI_CONTRACT.md` — 5-port POSIX-style Governance Kernel ABI specification
- `crates/wirg-abi` — Zero-dependency, `#![forbid(unsafe_code)]` syscall trait boundary & deterministic test doubles
- `crates/wirg-core` — Pure functional core (`#![forbid(unsafe_code)]`, zero OS/network I/O)

## Sprint Roadmap

- **Sprint 0 (Current):** Kernel ABI (`wirg-abi`), workspace scaffold (`wirg-core`), Day-0 external security gates
- **Sprint 1:** Pure functional core (`authority`, `rules`, `motor`) + stateful property testing
- **Sprint 2:** Isolated OS/LLM/Storage adapters (`wirg-adapters`)
- **Sprint 3:** Thin Tauri v2 + React desktop shell (`wirg-desktop`) & Windows release
