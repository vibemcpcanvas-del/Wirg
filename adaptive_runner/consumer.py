"""Direct GUI consumer entry with a persistent workspace keymap profile."""

from __future__ import annotations

import json
import os
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

from .config import KeymapConfig, default_keymap, load_keymap
from .native_backend import NativeBackend, NativeBackendError, build_native_backend
from .sandbox_app import launch_sandbox
from .windows_launcher import format_startup_error, resolve_repository_root


class ConsumerStartupError(RuntimeError):
    """A consumer profile is invalid or startup could not safely continue."""


@dataclass(frozen=True)
class ConsumerProfile:
    workspace: Path
    path: Path
    keymap: KeymapConfig

    def save_profile(self, keymap: KeymapConfig | None = None) -> None:
        selected = self.keymap if keymap is None else keymap
        if not isinstance(selected, KeymapConfig):
            raise TypeError("consumer profile must be a KeymapConfig")
        self.path.parent.mkdir(parents=True, exist_ok=True)
        temporary_path: Path | None = None
        try:
            with tempfile.NamedTemporaryFile(
                mode="w",
                encoding="utf-8",
                newline="\n",
                dir=self.path.parent,
                prefix=f".{self.path.name}.",
                suffix=".tmp",
                delete=False,
            ) as stream:
                temporary_path = Path(stream.name)
                json.dump(selected.to_mapping(), stream, ensure_ascii=False, indent=2, sort_keys=True)
                stream.write("\n")
                stream.flush()
                os.fsync(stream.fileno())
            os.replace(temporary_path, self.path)
        except OSError as exc:
            if temporary_path is not None:
                temporary_path.unlink(missing_ok=True)
            raise ConsumerStartupError(
                f"프로필을 저장할 수 없습니다. 저장 위치와 쓰기 권한을 확인해 주세요. ({self.path})"
            ) from exc


def profile_path(workspace: Path | str) -> Path:
    return Path(workspace) / ".adaptive-runner" / "consumer-keymap.json"


def load_consumer_profile(workspace: Path | str) -> ConsumerProfile:
    root = Path(workspace).resolve()
    path = profile_path(root)
    if not path.exists() and not path.is_symlink():
        return ConsumerProfile(root, path, default_keymap())
    try:
        keymap = load_keymap(path)
    except (OSError, TypeError, ValueError) as exc:
        raise ConsumerStartupError(
            f"소비자 프로필이 손상되었거나 올바르지 않습니다.\n"
            f"프로필을 수정하거나 이동한 뒤 다시 실행해 주세요.\n위치: {path}\n내용: {exc}"
        ) from exc
    return ConsumerProfile(root, path, keymap)


def launch_consumer(workspace: Path | str | None = None) -> NativeBackend:
    root = resolve_repository_root() if workspace is None else Path(workspace).resolve()
    profile = load_consumer_profile(root)
    backend = build_native_backend(workspace=root)
    launch_sandbox(
        keymap=profile.keymap,
        title="Adaptive Runner",
        ipc_port=None,
        profile=profile,
        backend=backend,
        workspace=root,
    )
    return backend


def show_startup_error(title: str, detail: str, workspace: Path | str) -> None:
    message = format_startup_error(title, detail, workspace)
    try:
        import tkinter as tk
        from tkinter import messagebox

        root = tk.Tk()
        root.withdraw()
        try:
            messagebox.showerror("적응형 러너", message, parent=root)
        finally:
            root.destroy()
    except Exception:
        stream = getattr(sys.stderr, "buffer", None)
        if stream is not None:
            stream.write((message + "\n").encode("utf-8", errors="replace"))
            stream.flush()
        else:
            sys.stderr.write(message + "\n")
        if sys.stdin.isatty():
            input("계속하려면 Enter 키를 누르세요.")


def main() -> int:
    root = resolve_repository_root()
    try:
        if hasattr(sys.stdout, "reconfigure"):
            sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        print("=== 적응형 러너 ===", flush=True)
        launch_consumer(root)
        return 0
    except Exception as exc:
        if isinstance(exc, NativeBackendError):
            detail = "내부 안전 사전 검증을 통과하지 못했습니다. 저장소 코드를 확인해 주세요."
        elif isinstance(exc, ConsumerStartupError):
            detail = str(exc)
        else:
            detail = f"{type(exc).__name__}: {exc}"
        show_startup_error("시작할 수 없습니다", detail, root)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
