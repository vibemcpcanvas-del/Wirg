#!/usr/bin/env python3
"""Auto-update the version history section inside README.md from Git commit history.

Replaces only the block bounded by:
  <!-- AUTO-LOG:START -->
  ...
  <!-- AUTO-LOG:END -->
"""
from __future__ import annotations

import pathlib
import re
import subprocess
import sys

START_MARKER = "<!-- AUTO-LOG:START -->"
END_MARKER = "<!-- AUTO-LOG:END -->"
MAX_ENTRIES = 25

CONVENTIONAL_RE = re.compile(r"^(?P<type>[a-zA-Z]+)(?:\((?P<scope>[^)]+)\))?:\s*(?P<desc>.+)$")


def _escape_md(text: str) -> str:
    return text.replace("|", "\\|").strip()


def _parse_subject(subject: str) -> tuple[str, str]:
    m = CONVENTIONAL_RE.match(subject.strip())
    if not m:
        return ("update", _escape_md(subject))
    tag = m.group("type").lower()
    scope = (m.group("scope") or "").strip()
    label = f"`{tag}({scope})`" if scope else f"`{tag}`"
    return (label, _escape_md(m.group("desc")))


def _collect_commits(repo_root: pathlib.Path, limit: int = MAX_ENTRIES) -> list[tuple[str, str, str, str]]:
    cmd = [
        "git",
        "-C",
        str(repo_root),
        "log",
        "--no-merges",
        f"-n{limit * 2}",
        "--date=short",
        "--pretty=format:%ad%x1f%h%x1f%s",
    ]
    out = subprocess.check_output(cmd, text=True, encoding="utf-8", errors="replace")
    rows: list[tuple[str, str, str, str]] = []
    for line in out.splitlines():
        if not line.strip():
            continue
        parts = line.split("\x1f")
        if len(parts) != 3:
            continue
        date_s, sha, subject = parts
        if "[skip ci]" in subject or subject.startswith("chore(readme):"):
            continue
        kind, desc = _parse_subject(subject)
        rows.append((date_s, f"`{sha}`", kind, desc))
        if len(rows) >= limit:
            break
    return rows


def update_readme(repo_root: pathlib.Path) -> bool:
    readme_path = repo_root / "README.md"
    if not readme_path.exists():
        raise FileNotFoundError(f"README.md not found in {repo_root}")

    original = readme_path.read_text(encoding="utf-8")
    rows = _collect_commits(repo_root)

    table_lines = [
        START_MARKER,
        "| 날짜 | 커밋 | 구분 | 변경 내용 |",
        "| :--- | :--- | :--- | :--- |",
    ]
    for date_s, sha, kind, desc in rows:
        table_lines.append(f"| {date_s} | {sha} | {kind} | {desc} |")
    table_lines.append(END_MARKER)
    block = "\n".join(table_lines)

    if START_MARKER in original and END_MARKER in original:
        pattern = re.compile(
            re.escape(START_MARKER) + r".*?" + re.escape(END_MARKER),
            flags=re.DOTALL,
        )
        updated = pattern.sub(lambda _m: block, original, count=1)
    else:
        sep = "\n\n" if not original.endswith("\n\n") else ""
        updated = (
            original.rstrip()
            + "\n\n## 버전 변경 이력 (자동 기록)\n\n"
            + block
            + "\n"
        )

    if updated == original:
        return False
    readme_path.write_text(updated, encoding="utf-8")
    return True


def main() -> int:
    repo_root = pathlib.Path(__file__).resolve().parent.parent
    changed = update_readme(repo_root)
    print(f"[update_readme_log] {'UPDATED' if changed else 'UNCHANGED'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
