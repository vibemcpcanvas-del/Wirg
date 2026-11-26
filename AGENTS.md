# AGENTS.md

Lean repository map for Codex CLI (`gpt-6.2-astra` / `gpt-6.2-sol`) on the `7월 22일.py` Adaptive Runner project. Keep this file under 100 lines.

## Source-of-Truth Map
- `GOALS.md`: project purpose, safety invariants, acceptance criteria, and explicit non-goals.
- `PLANS.md`: ordered phase roadmap (ExecPlan).
- `PROMPTS.md`: reusable phase entry, verification, and review prompts.
- `7월 22일.py`: staged baseline prototype (Dual-Stream Online DQN runner + OS sensor/control loop).
- `harness/build/phase-<NN>-<slug>.md`: single-phase contract and Red/Green/Refactor plan.
- `harness/build-log.md`: append-only observed execution and verification evidence.
- `harness/context/phase-<NN>-<slug>-context.md`: created only after phase approval for material decisions.

## Model & Reasoning Allocation
- Everyday implementation and scoped edits: `gpt-6.2-sol` (reasoning: `medium`).
- Architecture, concurrency debugging, security/safety/code review: `gpt-6.2-astra` (reasoning: `high` or `xhigh`).
- Use subagents when a task splits into independent parallel read/verification tracks.

## Mandatory Verification Gate
Before claiming any task or phase complete, run:
~~~bash
python3 scripts/verify_workspace.py --strict
git diff --check
~~~
Plus the repository test suite when application tests exist. Never mark a phase `Complete` without observed command output recorded in `harness/build-log.md`.

## Boundaries & Safety Hygiene
- Never trigger unmocked OS keyboard/mouse injection (`pynput`, Win32 `ctypes`) or live GUI event loops in automated tests; isolate hardware/OS hooks behind mocks or adapters.
- Never edit or weaken failing tests to force a green build; fix implementation or request approval.
- Never fabricate test results, labels, or verification outcomes; report only directly observed evidence.
- Keep commits, pushes, credentials, external writes, and infrastructure changes behind explicit human approval.
- Limit concurrent heavy builds/tests on shared local machines, stop spawned background jobs, and remove temporary files before handoff.
