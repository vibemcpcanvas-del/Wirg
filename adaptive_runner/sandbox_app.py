"""Minimal consumer-facing Tk window for the Adaptive Runner runtime."""

from __future__ import annotations

import os
import platform
import threading
from pathlib import Path

from ._sandbox_controller import SandboxStudioController
from ._sandbox_view import build_customizer_panel
from .config import default_keymap
from .consumer_runtime import ConsumerRuntimeController
from .native_backend import build_native_backend
from .project_store import ProjectStore


class AdaptiveSandboxWindow:
    def __init__(self, *, keymap=None, title="Adaptive Runner Verification Sandbox",
                 ipc_port=None, host="127.0.0.1", state_output=None,
                 profile=None, backend=None, runtime=None, window_title_provider=None,
                 workspace=None, project_store=None):
        del ipc_port, host, state_output
        import tkinter as tk
        from tkinter import messagebox, ttk

        self.profile = profile
        selected_keymap = default_keymap() if keymap is None else keymap
        if workspace is None and profile is not None:
            workspace = getattr(profile, "workspace", None)
        self.workspace = None if workspace is None else Path(workspace).resolve()
        self.project_store = project_store
        if self.project_store is None:
            if self.workspace is None and not os.environ.get("PYTEST_CURRENT_TEST"):
                # Always use a fallback workspace in interactive runs so projects are never lost
                self.workspace = Path.home()
            if self.workspace is not None:
                self.workspace.mkdir(parents=True, exist_ok=True)
                self.project_store = ProjectStore(self.workspace)
        self.studio = SandboxStudioController(selected_keymap)
        self.root = tk.Tk()
        self.root.title(title)
        self.root.protocol("WM_DELETE_WINDOW", self.close)
        self._ui_queue = []
        self._queue_lock = threading.Lock()
        self.runtime = runtime or ConsumerRuntimeController(
            build_native_backend() if backend is None else backend,
            keymap=selected_keymap,
            on_status=self._queue_status,
        )
        body = ttk.Frame(self.root, padding=14)
        body.pack(fill="both", expand=True)
        controls = ttk.Frame(body)
        controls.pack(fill="x")
        ttk.Button(controls, text="실행", command=self._run).pack(side="left", padx=(0, 6))
        ttk.Button(controls, text="일시정지", command=self._pause).pack(side="left", padx=6)
        ttk.Button(controls, text="중단", command=self._stop).pack(side="left", padx=6)
        self.status = tk.StringVar(value="대기")
        ttk.Label(body, textvariable=self.status).pack(anchor="w", pady=(9, 4))
        self._status_text = "대기"
        self.status.set(self._status_line())
        self.refresh_customizer = build_customizer_panel(
            body, self.studio, on_change=self._persist_profile,
            on_target=self._configure_target,
            on_validation=self._set_validation,
            window_title_provider=window_title_provider or enumerate_window_titles,
            project_store=self.project_store,
            workspace=self.workspace,
        )
        configure_keymap = getattr(self.runtime, "configure_keymap", None)
        if callable(configure_keymap):
            configure_keymap(self.studio.keymap)
        self._messagebox = messagebox
        self._closed = False
        self.root.after(40, self._poll_ui)

    def run(self):
        self.root.mainloop()

    def close(self):
        if self._closed:
            return
        self._closed = True
        self.runtime.stop()
        self.root.destroy()

    def _run(self):
        try:
            self.runtime.run()
            self._set_status(self.runtime.status)
        except (RuntimeError, ValueError) as exc:
            self._set_status("오류")
            self._messagebox.showerror("적응형 러너", str(exc), parent=self.root)

    def _pause(self):
        self._set_status(self.runtime.pause())

    def _stop(self):
        self.runtime.stop()
        self._set_status(self.runtime.status)

    def _queue_status(self, value):
        with self._queue_lock:
            self._ui_queue.append(value)

    def _poll_ui(self):
        if self._closed:
            return
        with self._queue_lock:
            updates, self._ui_queue = self._ui_queue, []
        if updates:
            self._set_status(updates[-1])
            if updates[-1] == "오류" and self.runtime.failure_detail:
                self._set_validation(self.runtime.failure_detail, "error")
        self.root.after(40, self._poll_ui)

    def _set_status(self, value):
        self._status_text = value
        self.status.set(self._status_line())

    def _set_validation(self, message, level):
        self._validation = message if level == "error" else ""
        self.status.set(self._status_line())

    def _persist_profile(self):
        self.runtime.configure_keymap(self.studio.keymap)
        if self.profile is not None:
            self.profile.save_profile(self.studio.keymap)
        self.status.set(self._status_line())

    def _hotkey_text(self):
        keymap = self.studio.keymap
        return f"단축키  실행 {keymap.arm_toggle_key} · 중단 {keymap.shutdown_key}"

    def _status_line(self):
        validation = f" · {self._validation}" if getattr(self, "_validation", "") else ""
        return f"{self._status_text} · {self._hotkey_text()}{validation}"

    def _configure_target(self, mode, title, confirmed):
        self.runtime.configure_target(mode, title=title, confirmed=confirmed)


def launch_sandbox(*, keymap=None, title="Adaptive Runner Verification Sandbox",
                   ipc_port=None, host="127.0.0.1", state_output=None,
                   profile=None, backend=None, window_title_provider=None,
                   workspace=None, project_store=None):
    window = AdaptiveSandboxWindow(
        keymap=keymap, title=title, ipc_port=ipc_port,
        host=host, state_output=state_output, profile=profile, backend=backend,
        window_title_provider=window_title_provider, workspace=workspace,
        project_store=project_store,
    )
    window.run()
    return window


def enumerate_window_titles():
    """Enumerate visible Windows titles only when the user selects that target."""
    if platform.system() != "Windows":
        return ()

    import ctypes

    user32 = ctypes.windll.user32
    titles = []
    callback_type = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)

    def collect(hwnd, _context):
        if not user32.IsWindowVisible(hwnd):
            return True
        length = user32.GetWindowTextLengthW(hwnd)
        if length <= 0:
            return True
        buffer = ctypes.create_unicode_buffer(length + 1)
        if user32.GetWindowTextW(hwnd, buffer, len(buffer)):
            title_value = buffer.value.strip()
            if title_value:
                titles.append(title_value)
        return True

    callback = callback_type(collect)
    if not user32.EnumWindows(callback, 0):
        raise OSError("Windows 창 목록을 열거하지 못했습니다.")
    return tuple(dict.fromkeys(titles))
