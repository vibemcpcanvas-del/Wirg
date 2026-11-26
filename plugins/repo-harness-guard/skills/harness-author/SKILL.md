---
name: harness-author
description: Create, review, and tighten a right-sized repository engineering harness (AGENTS.md, PLANS.md, GOALS.md, harness/build/, harness/build-log.md) without silently starting application implementation.
---

# Harness Author Skill

Follow the official OpenAI Codex iterative workflow recipe:
1. Run read-only discovery on `AGENTS.md`, `PLANS.md`, `GOALS.md`, `harness/build-log.md`, and existing tests first.
2. Freeze the exact file list and wait for explicit approval before writing.
3. For `harness-only` or `planning-only` requests, never create application source code, dependencies, or infrastructure files.
4. Keep `AGENTS.md` under 100 lines and move phase contracts into `harness/build/phase-<NN>-<slug>.md`.
5. Run `python3 scripts/verify_workspace.py --strict --json` and `git diff --check` before handoff.
