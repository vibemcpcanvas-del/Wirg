from __future__ import annotations

from queue import Empty, Queue

from ._controller import SandboxController
from .ipc import LocalTcpIpcServer

__all__ = ["SandboxController", "SandboxTargetWindow"]

_EDITABLE_WIDGET_CLASSES = {"Entry", "TEntry", "Combobox", "TCombobox", "Text"}


class SandboxTargetWindow:
    """Reusable Tk target. Tkinter is loaded only when a window is constructed."""

    def __init__(self, title="I/O Verification Sandbox", *, simulator=None,
                 on_event=None, on_reset=None, ipc_port=None,
                 master=None, panel_hook=None, ipc_host="127.0.0.1"):
        if panel_hook is not None and not callable(panel_hook):
            raise TypeError("panel_hook must be callable")
        import tkinter as tk

        self._tk = tk
        self._ipc_queue = Queue()
        self._user_on_event, self._user_on_reset = on_event, on_reset
        self.controller = SandboxController(simulator, on_event=self._event_received, on_reset=self._reset_received)
        self.window = tk.Tk() if master is None else tk.Toplevel(master)
        self._closed = False
        self.window.title(title)
        self._build_layout(title, panel_hook)
        self.window.bind("<KeyPress>", self._handle_key_press)
        self.window.bind("<KeyRelease>", self._handle_key_release)
        self.target_frame.bind("<Motion>", self.controller.handle_motion)
        self.target_frame.bind("<ButtonPress>", self._handle_button_press)
        self.target_frame.bind("<ButtonRelease>", self.controller.handle_button_release)
        self.target_frame.focus_set()
        self._ipc_server = None
        self.ipc_port = None
        if ipc_port is not None:
            self._ipc_server = LocalTcpIpcServer(
                self.controller.simulator, host=ipc_host, port=ipc_port,
                on_event=self._enqueue_ipc_event,
            )
            self._ipc_server.__enter__()
            self.ipc_port = self._ipc_server.port
        endpoint = "IPC disabled" if self.ipc_port is None else f"IPC  {ipc_host}:{self.ipc_port}"
        self.endpoint_label.configure(text=endpoint)
        self.window.protocol("WM_DELETE_WINDOW", self.close)
        self._poll_id = self.window.after(40, self._drain_ipc_events)
        self._refresh()

    def _build_layout(self, title, panel_hook):
        tk = self._tk
        self.frame = tk.Frame(self.window, padx=12, pady=10)
        self.frame.pack(fill="both", expand=True)
        header = tk.Frame(self.frame)
        header.pack(fill="x")
        tk.Label(header, text=title, font=("TkDefaultFont", 15, "bold")).pack(side="left")
        self.endpoint_label = tk.Label(header, anchor="e")
        self.endpoint_label.pack(side="right")
        self.status_label = tk.Label(self.frame, anchor="w", justify="left", wraplength=900)
        self.status_label.pack(fill="x", pady=(8, 10))
        self.panel_frame = tk.Frame(self.frame)
        self.panel_frame.pack(fill="x", pady=(0, 8))
        if panel_hook is not None:
            panel_hook(self.panel_frame)
        self.target_frame = tk.Canvas(self.frame, height=90, relief="groove", borderwidth=1, takefocus=True)
        self.target_frame.pack(fill="x", pady=(0, 10))
        self.target_frame.create_text(12, 45, anchor="w", text="Target area — focus here, then press keys or move/click the pointer")
        log_frame = tk.Frame(self.frame)
        log_frame.pack(fill="both", expand=True)
        scroll = tk.Scrollbar(log_frame)
        scroll.pack(side="right", fill="y")
        self.log_text = tk.Text(log_frame, height=14, wrap="none", state="disabled", font=("TkFixedFont", 10), yscrollcommand=scroll.set)
        self.log_text.pack(side="left", fill="both", expand=True)
        scroll.configure(command=self.log_text.yview)
        footer = tk.Frame(self.frame)
        footer.pack(fill="x", pady=(8, 0))
        tk.Button(footer, text="Reset", command=self.controller.reset).pack(side="right")

    def _event_received(self, record):
        if self._user_on_event is not None:
            self._user_on_event(record)
        self.log_text.configure(state="normal")
        self.log_text.insert("end", self.controller.event_rows[-1] + chr(10))
        self.log_text.see("end")
        self.log_text.configure(state="disabled")
        self._refresh()

    def _reset_received(self, snapshot):
        self.log_text.configure(state="normal")
        self.log_text.delete("1.0", "end")
        self.log_text.configure(state="disabled")
        if self._user_on_reset is not None:
            self._user_on_reset(snapshot)
        self._refresh()

    def _enqueue_ipc_event(self, record):
        self._ipc_queue.put(record)

    def _handle_button_press(self, event):
        self.target_frame.focus_set()
        return self.controller.handle_button_press(event)

    @staticmethod
    def _is_editable_widget(event):
        widget = getattr(event, "widget", None)
        winfo_class = getattr(widget, "winfo_class", None)
        return callable(winfo_class) and winfo_class() in _EDITABLE_WIDGET_CLASSES

    def _handle_key_press(self, event):
        if self._is_editable_widget(event):
            return None
        return self.controller.handle_key_press(event)

    def _handle_key_release(self, event):
        if self._is_editable_widget(event):
            return None
        return self.controller.handle_key_release(event)

    def _cancel_poll(self):
        if self._poll_id is None:
            return
        poll_id, self._poll_id = self._poll_id, None
        try:
            self.window.after_cancel(poll_id)
        except self._tk.TclError:
            pass

    def _drain_ipc_events(self):
        if self._closed:
            return
        self._cancel_poll()
        while not self._closed:
            try:
                self.controller.accept_external_event(self._ipc_queue.get_nowait())
            except Empty:
                break
        if self._closed:
            return
        try:
            self._poll_id = self.window.after(40, self._drain_ipc_events)
        except self._tk.TclError:
            self._poll_id = None

    def _refresh(self):
        self.status_label.configure(text=self.controller.status_text())

    def close(self):
        if self._closed:
            return
        self._closed = True
        self._cancel_poll()
        if self._ipc_server is not None:
            self._ipc_server.__exit__(None, None, None)
            self._ipc_server = None
        try:
            self.window.destroy()
        except self._tk.TclError:
            pass

    def run(self):
        self.window.mainloop()
