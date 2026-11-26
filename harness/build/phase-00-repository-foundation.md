# Phase 00: Repository Foundation

- **Status:** `Complete`
- **Source inputs:** `AGENTS.md`, `GOALS.md`, `PLANS.md`, `7월 22일.py`

## Objective
Establish a verified, minimal Codex CLI engineering harness, policy rules, and deterministic pre-commit gate for the `7월 22일.py` Adaptive Runner project before writing or modifying application code.

## In-Scope Work
- Initialize `projects/adaptive_runner` via `bootstrap_codex_workspace.py`.
- Stage a byte-identical baseline copy of `C:\Users\ROCmAdmin\Downloads\7월 22일.py` and verify SHA-256 integrity.
- Tailor `AGENTS.md`, `GOALS.md`, `PLANS.md`, and `.gitignore` to the project scope and safety constraints.
- Verify `.codex/config.toml`, `.codex/rules/default.rules`, `.agents/plugins/marketplace.json`, `scripts/verify_workspace.py --strict`, and `.git/hooks/pre-commit`.

## Explicit Non-Goals
- No application code modifications to `7월 22일.py`, no new dependencies, no binary compilation, and no external production deployment.

## Approval Gate
Harness-only foundation setup approved by user (`컴파일 없이 Codex 하네스 구조만 생성`, target `7월 22일.py` under `tes/projects/`). Any Phase 01 implementation requires separate explicit approval.

## Verification Plan
1. **Hash Check:** Confirm copied `7월 22일.py` matches source SHA-256.
2. **Strict Harness Check:** Confirm workspace passes `python3 scripts/verify_workspace.py --strict --json`.
3. **Diff Hygiene:** Confirm `git diff --check` exits `0`.

## Acceptance Criteria
- All strict harness checks exit `0` (`error_count == 0`, `warning_count == 0`).
- `7월 22일.py` SHA-256 matches original source file.
- `harness/build-log.md` records observed verification output.
