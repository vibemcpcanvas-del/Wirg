# Security Policy

## Supported Versions

| Version | Supported | Notes |
|---|---|---|
| `4.x` (`v4.0-cleanroom`) | Yes | Active cleanroom development |
| `3.4.x` (`archive/v3.4.0-prototype`) | No | Frozen prototype baseline |

## Security Architecture Invariants

- **Fail-Closed Execution:** Native OS input injection requires explicit user target confirmation and active target window focus. Any focus loss, human takeover, integrity anomaly, or `PAUSE` kill-switch signal immediately halts execution and releases all held keys.
- **No `unsafe` in Core:** `wirg-abi` and `wirg-core` enforce `#![forbid(unsafe_code)]`. All OS-level calls are isolated strictly inside dedicated adapter crates.
- **Zero-Trust Supply Chain:** All GitHub Actions are pinned to immutable 40-character commit SHAs, guarded by Dependabot, CodeQL, RustSec CVE Audit, Clippy (`-D warnings`), and OpenSSF Scorecard.

## Reporting a Vulnerability

Do not open public GitHub issues for security vulnerabilities.
Use GitHub Private Vulnerability Reporting under the repository's **Security -> Advisories** tab.

- Initial acknowledgement target: within 72 hours
- Triage and remediation target: within 14 days for High/Critical issues
