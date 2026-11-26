# PROMPTS.md

Reusable entry points for Codex CLI (`gpt-6.2-astra` / `gpt-6.2-sol`) on the `adaptive_runner` (`7월 22일.py`) project.
Use the specified model and reasoning profile for each prompt, and run each implementation phase from the repository root inside its isolated Git branch or `git worktree`.

## 1. Repository Orientation (Read-Only)
- **Model / Reasoning:** `gpt-6.2-sol` (`medium`)

> Orient yourself to this repository without changing files. Read `AGENTS.md`, `GOALS.md`, `PLANS.md`, `harness/build-log.md`, and relevant source, test, and `harness/build/` documents. Summarize the project structure, current phase and approval status, blockers, required checks, and the safest next step. Flag conflicts or missing information rather than guessing.
>
> Safety invariants: do not import or execute `7월 22일.py` directly; do not start live `pynput` listeners, Win32 `ctypes` hooks, or Tk GUI loops; do not modify files, switch branches, or create commits.
>
> Report the exact required verification commands:
> - `python3 scripts/verify_workspace.py --strict`
> - `git diff --check`
> - `pytest` (when application tests exist)

## 2. Execute One Approved Phase (TDD + Preflight Approval Gate)
- **Model / Reasoning:** `gpt-6.2-sol` (`medium`)

> Execute only one explicitly approved phase from `PLANS.md`, following `AGENTS.md` and `harness/build/phase-<NN>-<slug>.md`. Perform a read-only preflight first: confirm the phase, explicit written approval, active plan path, proposed exact file list, and isolated Git branch/`git worktree`. If any prerequisite is missing or ambiguous, stop and report what is needed before editing.
>
> After approval, follow Red -> Green -> Refactor: add or update safe mocked tests first, run the relevant tests, apply the smallest scoped change, and rerun tests. Do not expand scope or start another phase. Never import or execute `7월 22일.py` directly; tests must not invoke unmocked `pynput` or Win32 `ctypes` hooks, or start live Tk GUI loops.
>
> Preserve these invariants: zero-trust `torch.load` with `weights_only=True` and schema validation (no `weights_only=False` or silent load fallback); 14-D state validation; fail-closed human override; synchronized shared state without holding `env.lock` across `time.sleep`; UI-thread-only Tk access; clean shutdown and checkpoint saving.
>
> Before finishing, run and report observed outputs for:
> - `python3 scripts/verify_workspace.py --strict`
> - `git diff --check`
> - `pytest`
>
> Report the phase, approval source, branch/worktree, files changed, tests and results, remaining risks, and do not commit unless explicitly approved.

## 3. Independent Review (`/review` with Astra-6.2)
- **Model / Reasoning:** `gpt-6.2-astra` (`high`)

> Independently review the current `git diff` against `GOALS.md` and the active `harness/build/phase-<NN>-<slug>.md`. Do not modify files. Report findings with severity and precise file/line evidence, distinguishing verified behavior from assumptions.
>
> Specifically audit for: unmocked `pynput`, Win32 `ctypes`, or Tk access in tests; `weights_only=False` or silent `torch.load` fallbacks; missing 14-D state validation; `env.lock` held during `time.sleep`; Tk updates from non-UI threads; and human overrides that fail open instead of fail closed. Give a clear pass/fail verdict and list any required fixes.

## 4. Phase Handoff & Build Log Update
- **Model / Reasoning:** `gpt-6.2-sol` (`medium`)

> Update **only** `harness/build-log.md`. Record observed verification commands, pass/fail counts, limitations, and the current phase handoff; do not infer results or edit other files. Run and record:
> ```bash
> python3 scripts/verify_workspace.py --strict
> git diff --check
> ```

## 5. Phase 01 — Baseline Audit, Safe Mocking & Characterization Tests
- **Audit & Contract Authoring:** `gpt-6.2-astra` (`high`)
- **TDD Test Implementation:** `gpt-6.2-sol` (`medium`)

> **Stage A — Audit & Contract (`gpt-6.2-astra`, `high`):** On an isolated branch or `git worktree`, inspect `7월 22일.py` (without importing or executing it) and draft `harness/build/phase-01-baseline-audit-mocking.md`. Document file/line evidence for top-level side effects (`tk.Tk()`, `Controller()`, `keyboard.Listener`/`mouse.Listener`, daemon threads, `mainloop()`), cross-thread Tk calls, `torch.load` handling, and shared globals (`active`, `simulating`, `pause_timer`, `mouse_clicks`, `time_series_buffer`). Specify safe mocking boundaries and characterization test requirements. Stop for explicit approval before writing tests or application code.
>
> **Stage B — Characterization Tests (`gpt-6.2-sol`, `medium`):** Only after Stage A approval, implement mock-backed characterization tests runnable without `pynput` installed and without live OS hooks or GUI loops. Run `pytest`, `python3 scripts/verify_workspace.py --strict`, and `git diff --check`; report observed results and limitations.

## 6. Phase 02 — Modular Refactoring & Fail-Closed Hardening
- **Architecture & Plan:** `gpt-6.2-astra` (`high`)
- **Modular Implementation:** `gpt-6.2-sol` (`medium`)

> **Stage A — Plan & Gate Check (`gpt-6.2-astra`, `high`):** Proceed only after Phase 01 is `Complete` in `harness/build-log.md`. Review `GOALS.md` and Phase 01 findings, then author `harness/build/phase-02-modular-refactoring.md` with an exact file-evidenced modularization plan. Wait for explicit approval before editing code.
>
> **Stage B — Implementation (`gpt-6.2-sol`, `medium`):** Only after explicit approval, separate `RunnerGameState`/`GameEnv`, `DualStreamFusionNet`/`DualStreamOnlineAgent`, OS sensor/controller adapters, and the Tk overlay into testable modules. Enforce `torch.load(..., weights_only=True)` with state-dict schema validation, 14-D state validation, non-sleeping lock discipline, UI-thread-only Tk access, fail-closed human override, and clean shutdown/checkpoint saving. Run `pytest`, `python3 scripts/verify_workspace.py --strict`, and `git diff --check`; report observed results and remaining risks.
