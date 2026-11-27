"""Windows consumer-launch helpers that do not depend on the caller's CWD."""

from __future__ import annotations

import shutil
import subprocess
import sys
from pathlib import Path
from typing import Callable, Sequence


def resolve_repository_root(start: Path | str | None = None) -> Path:
    """Find this checkout from a path or fall back to this module's location."""
    candidate = Path.cwd() if start is None else Path(start)
    candidate = candidate.resolve()
    if candidate.is_file():
        candidate = candidate.parent
    for parent in (candidate, *candidate.parents):
        if (parent / "pyproject.toml").is_file() and (parent / "adaptive_runner").is_dir():
            return parent
    return Path(__file__).resolve().parents[1]


def resolve_python(
    repository_root: Path | str,
    *,
    which: Callable[[str], str | None] = shutil.which,
) -> tuple[str, ...] | None:
    """Prefer a checkout-local environment, then common Python launch commands."""
    root = Path(repository_root)
    for executable in (
        root / ".venv" / "Scripts" / "python.exe",
        root / ".venv" / "bin" / "python",
    ):
        if executable.is_file():
            return (str(executable),)

    py_launcher = which("py")
    if py_launcher:
        return (py_launcher, "-3")
    for name in ("python", "python3"):
        executable = which(name)
        if executable:
            return (executable,)
    return None


def format_startup_error(title: str, detail: str, repository_root: Path | str) -> str:
    return (
        f"적응형 러너 시작 오류 - {title}\n\n"
        f"내용: {detail}\n\n"
        f"저장소 위치: {Path(repository_root)}\n"
        "프로필 설정과 Python 설치를 확인한 뒤 다시 실행해 주세요."
    )


def main(argv: Sequence[str] | None = None) -> int:
    del argv
    root = resolve_repository_root()
    interpreter = resolve_python(root)
    if interpreter is None:
        message = format_startup_error(
            "Python을 찾을 수 없습니다",
            "저장소 .venv 또는 py, python, python3 설치를 확인해 주세요.",
            root,
        )
        sys.stderr.write(message + "\n")
        if sys.stdin.isatty():
            input("계속하려면 Enter 키를 누르세요.")
        return 2
    try:
        return subprocess.run(
            [*interpreter, "-m", "adaptive_runner.consumer"],
            cwd=root,
            check=False,
        ).returncode
    except OSError as exc:
        sys.stderr.write(format_startup_error("Python 실행 실패", str(exc), root) + "\n")
        if sys.stdin.isatty():
            input("계속하려면 Enter 키를 누르세요.")
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
