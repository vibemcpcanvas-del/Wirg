#!/usr/bin/env python3
"""
Deterministic Harness & Workspace Verifier (Standard Library Only).
Emits actionable remediation instructions in error messages so Codex can self-correct.
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

MAX_AGENTS_LINES = 100
REQUIRED_FILES = [
    "AGENTS.md",
    "GOALS.md",
    "PLANS.md",
    "PROMPTS.md",
    ".codex/config.toml",
    ".codex/rules/default.rules",
    ".agents/plugins/marketplace.json",
    "harness/build-log.md",
]


def add_finding(findings: list[dict], level: str, check: str, message: str, fix: str) -> None:
    findings.append({"level": level, "check": check, "message": message, "fix": fix})


def check_required_files(root: Path, findings: list[dict]) -> None:
    for rel in REQUIRED_FILES:
        if not (root / rel).is_file():
            add_finding(
                findings,
                "error",
                "required_file",
                f"Missing required harness file: {rel}",
                f"Re-run `python3 bootstrap_codex_workspace.py --target .` or restore `{rel}`.",
            )


def check_agents_budget(root: Path, findings: list[dict]) -> None:
    agents = root / "AGENTS.md"
    if not agents.is_file():
        return
    lines = agents.read_text(encoding="utf-8").splitlines()
    if len(lines) > MAX_AGENTS_LINES:
        add_finding(
            findings,
            "error",
            "agents_line_budget",
            f"AGENTS.md has {len(lines)} lines (limit: {MAX_AGENTS_LINES}).",
            "Keep AGENTS.md lean as a map; move detailed procedures to `harness/build/` or skills.",
        )


def check_config_toml(root: Path, findings: list[dict]) -> None:
    cfg_path = root / ".codex/config.toml"
    if not cfg_path.is_file():
        return
    try:
        data = tomllib.loads(cfg_path.read_text(encoding="utf-8"))
    except Exception as exc:
        add_finding(
            findings,
            "error",
            "config_toml_parse",
            f"Invalid TOML in .codex/config.toml: {exc}",
            "Fix TOML syntax in `.codex/config.toml` and re-run verification.",
        )
        return
    for key in ("model", "sandbox_mode", "approval_policy"):
        if key not in data:
            add_finding(
                findings,
                "error",
                "config_toml_keys",
                f"Missing `{key}` in .codex/config.toml.",
                f"Set `{key}` in `.codex/config.toml` (e.g. model = \"gpt-6.2-astra\").",
            )


def check_marketplace_and_plugins(root: Path, findings: list[dict]) -> None:
    mp_path = root / ".agents/plugins/marketplace.json"
    if not mp_path.is_file():
        return
    try:
        mp = json.loads(mp_path.read_text(encoding="utf-8"))
    except Exception as exc:
        add_finding(
            findings,
            "error",
            "marketplace_json",
            f"Invalid JSON in .agents/plugins/marketplace.json: {exc}",
            "Fix JSON syntax in `.agents/plugins/marketplace.json`.",
        )
        return
    for entry in mp.get("plugins", []):
        src = entry.get("source", {})
        rel_path = src.get("path", "")
        if not rel_path.startswith("./"):
            add_finding(
                findings,
                "error",
                "plugin_path_prefix",
                f"Plugin `{entry.get('name')}` source.path `{rel_path}` must start with `./`.",
                "Update `source.path` in `.agents/plugins/marketplace.json` to use a `./`-prefixed relative path.",
            )
            continue
        plugin_dir = (root / rel_path).resolve()
        if not str(plugin_dir).startswith(str(root.resolve())):
            add_finding(
                findings,
                "error",
                "plugin_path_traversal",
                f"Plugin path `{rel_path}` escapes repository root.",
                "Point `source.path` to a directory inside the repository.",
            )
            continue
        manifest = plugin_dir / ".codex-plugin/plugin.json"
        portable = plugin_dir / "plugin.json"
        if not manifest.is_file() and not portable.is_file():
            add_finding(
                findings,
                "error",
                "plugin_manifest",
                f"No plugin manifest found in `{rel_path}`.",
                "Add `.codex-plugin/plugin.json` or root `plugin.json`.",
            )
        skills_dir = plugin_dir / "skills"
        if skills_dir.is_dir():
            for skill_md in skills_dir.glob("*/SKILL.md"):
                text = skill_md.read_text(encoding="utf-8")
                if not re.match(r"^---\s*\n.*?name:\s*[a-z0-9-]+\s*\n.*?description:\s*.+\n---", text, re.S):
                    add_finding(
                        findings,
                        "error",
                        "skill_frontmatter",
                        f"Invalid YAML frontmatter in {skill_md.relative_to(root)}.",
                        "Ensure `SKILL.md` starts with `---` containing lowercase hyphenated `name` and non-empty `description`.",
                    )


def check_build_log_evidence(root: Path, findings: list[dict]) -> None:
    log_path = root / "harness/build-log.md"
    if not log_path.is_file():
        return
    for idx, line in enumerate(log_path.read_text(encoding="utf-8").splitlines(), start=1):
        if line.startswith("|") and "`Complete`" in line:
            cols = [c.strip() for c in line.strip("|").split("|")]
            if len(cols) >= 6 and cols[5] in ("", "-", "TBD", "None"):
                add_finding(
                    findings,
                    "error",
                    "evidence_required",
                    f"harness/build-log.md line {idx} marks a phase `Complete` without recorded evidence.",
                    "Record observed verification command output/links in the Evidence column before setting Status to `Complete`.",
                )


def check_git_diff(root: Path, findings: list[dict]) -> None:
    if not (root / ".git").exists():
        add_finding(
            findings,
            "warning",
            "git_repo",
            "Directory is not a Git repository.",
            "Run `git init` to enable checkpoint commits and pre-commit enforcement.",
        )
        return
    res = subprocess.run(
        ["git", "diff", "--check"],
        cwd=root,
        capture_output=True,
        text=True,
        check=False,
    )
    if res.returncode != 0:
        add_finding(
            findings,
            "error",
            "git_diff_check",
            f"`git diff --check` failed: {res.stdout.strip()}",
            "Remove trailing whitespace or conflict markers before committing.",
        )


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify Codex CLI workspace harness.")
    parser.add_argument("--root", default=".", help="Repository root path")
    parser.add_argument("--strict", action="store_true", help="Exit non-zero on any error")
    parser.add_argument("--json", action="store_true", help="Output machine-readable JSON")
    args = parser.parse_args()

    root = Path(args.root).resolve()
    findings: list[dict] = []

    check_required_files(root, findings)
    check_agents_budget(root, findings)
    check_config_toml(root, findings)
    check_marketplace_and_plugins(root, findings)
    check_build_log_evidence(root, findings)
    check_git_diff(root, findings)

    errors = [f for f in findings if f["level"] == "error"]
    ok = len(errors) == 0
    report = {
        "ok": ok,
        "root": str(root),
        "error_count": len(errors),
        "warning_count": len(findings) - len(errors),
        "findings": findings,
    }

    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        status = "PASS" if ok else "FAIL"
        print(f"[verify_workspace] {status} (errors={len(errors)}, warnings={report['warning_count']})")
        for item in findings:
            print(f"  - [{item['level'].upper()}] {item['check']}: {item['message']}")
            print(f"    Fix: {item['fix']}")

    return 0 if (ok or not args.strict) else 1


if __name__ == "__main__":
    sys.exit(main())
