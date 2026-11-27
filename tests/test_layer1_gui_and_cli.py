from __future__ import annotations

import ast
import json
from queue import Queue
import subprocess
import sys
from pathlib import Path
from types import ModuleType, SimpleNamespace

from io_simulator import Simulator
from io_simulator.gui import SandboxController, SandboxTargetWindow
from io_simulator.ipc import send_tcp_request


ROOT = Path(__file__).resolve().parents[1]


def _event(**attributes):
    return SimpleNamespace(**attributes)


def test_all_layer_one_modules_are_isolated_from_runner_and_torch():
    paths = sorted((ROOT / "io_simulator").glob("*.py"))
    assert paths
    for path in paths:
        tree = ast.parse(path.read_text(encoding="utf-8"))
        imported = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.ImportFrom) and node.module:
                imported.add(node.module.split(".")[0])
            elif isinstance(node, ast.Import):
                imported.update(alias.name.split(".")[0] for alias in node.names)
        assert not imported.intersection({"adaptive_runner", "torch"}), path.name
        if path.name in {"core.py", "ipc.py"}:
            assert "tkinter" not in imported, path.name
    code = (
        "import io_simulator.cli, io_simulator.gui, sys; "
        "assert 'tkinter' not in sys.modules"
    )
    subprocess.run([sys.executable, "-B", "-c", code], cwd=ROOT, check=True, timeout=5)


def test_controller_event_handlers_match_simulator_and_report_telemetry():
    stamps = iter((1.0, 1.5, 2.0, 2.1, 2.4))
    delivered = []
    resets = []
    simulator = Simulator(clock=lambda: next(stamps))
    controller = SandboxController(simulator, on_event=delivered.append, on_reset=resets.append)

    controller.handle_key_press(_event(keysym="a", keycode=65, state=0x5))
    assert controller.handle_key_press(_event(keysym="a", keycode=65, state=0x5)) is None
    controller.handle_key_release(_event(keysym="a", keycode=65, state=0x5))
    controller.handle_motion(_event(x=10, y=20, state=0))
    controller.handle_button_press(_event(num=1, x=10, y=20, state=0))
    controller.handle_button_release(_event(num=1, x=10, y=20, state=0))

    expected_stamps = iter((1.0, 1.5, 2.0, 2.1, 2.4))
    expected = Simulator(clock=lambda: next(expected_stamps))
    expected.process_event("key_down", key="a", keycode=65)
    expected.process_event("key_up", key="a", keycode=65)
    expected.process_event("mouse_move", x=10, y=20)
    expected.process_event("mouse_button", button="left", action="down")
    expected.process_event("mouse_button", button="left", action="up")

    assert simulator.snapshot() == expected.snapshot()
    assert simulator.events() == expected.events() == delivered
    assert controller.held_keys == []
    assert controller.held_buttons == []
    assert controller.last_dwell_ms == 500.0
    assert abs(controller.inter_event_interval_ms - 300.0) < 1e-9
    assert len(controller.event_rows) == len(delivered) == 5
    assert "Shift+Control" in controller.event_rows[0]
    assert "500 ms" in controller.event_rows[1]
    assert "pointer (10, 20)" in controller.status_text()
    controller.reset()
    assert controller.event_rows == []
    assert resets[0]["event_count"] == 0


def test_window_key_handlers_ignore_editors_and_forward_target_events():
    class RecordingController:
        def __init__(self):
            self.events = []

        def handle_key_press(self, event):
            self.events.append(("press", event))
            return "press handled"

        def handle_key_release(self, event):
            self.events.append(("release", event))
            return "release handled"

    class Widget:
        def __init__(self, widget_class):
            self.widget_class = widget_class

        def winfo_class(self):
            return self.widget_class

    window = SandboxTargetWindow.__new__(SandboxTargetWindow)
    window.controller = RecordingController()

    for widget_class in ("Entry", "TEntry", "Combobox", "TCombobox", "Text"):
        event = _event(widget=Widget(widget_class))
        assert window._handle_key_press(event) is None
        assert window._handle_key_release(event) is None

    target_event = _event(widget=Widget("Canvas"))
    frame_event = _event(widget=Widget("Frame"))
    assert window._handle_key_press(target_event) == "press handled"
    assert window._handle_key_release(frame_event) == "release handled"
    assert window.controller.events == [("press", target_event), ("release", frame_event)]


def test_window_construction_focuses_target_without_running_mainloop(monkeypatch):
    class FakeWidget:
        instances = []

        def __init__(self, *_args, **_options):
            self.focused = False
            self.instances.append(self)

        def pack(self, **_options):
            pass

        def bind(self, *_args, **_options):
            pass

        def configure(self, **_options):
            pass

        def columnconfigure(self, *_args, **_options):
            pass

        def title(self, *_args):
            pass

        def protocol(self, *_args):
            pass

        def after(self, *_args):
            return "pending"

        def after_cancel(self, *_args):
            pass

        def create_text(self, *_args, **_options):
            pass

        def set(self, *_args):
            pass

        def yview(self, *_args):
            pass

        def focus_set(self):
            self.focused = True

        def destroy(self):
            pass

    fake_tk = ModuleType("tkinter")
    fake_tk.Tk = fake_tk.Toplevel = FakeWidget
    fake_tk.Frame = fake_tk.Label = fake_tk.Canvas = FakeWidget
    fake_tk.Scrollbar = fake_tk.Text = fake_tk.Button = FakeWidget
    fake_tk.TclError = type("TclError", (Exception,), {})
    monkeypatch.setitem(sys.modules, "tkinter", fake_tk)

    FakeWidget.instances.clear()
    window = SandboxTargetWindow()
    assert window.target_frame.focused
    window.close()


def test_window_ipc_drain_keeps_one_timer_and_close_tolerates_tcl_errors():
    class TclError(Exception):
        pass

    class FakeWindow:
        def __init__(self):
            self.callbacks = {}
            self.cancelled = []
            self.next_id = 0
            self.destroyed = False
            self.raise_on_teardown = False

        def after(self, _delay, callback):
            self.next_id += 1
            timer_id = f"after-{self.next_id}"
            self.callbacks[timer_id] = callback
            return timer_id

        def after_cancel(self, timer_id):
            self.cancelled.append(timer_id)
            if self.raise_on_teardown:
                raise TclError("already torn down")
            self.callbacks.pop(timer_id, None)

        def destroy(self):
            self.destroyed = True
            if self.raise_on_teardown:
                raise TclError("already destroyed")

    class RecordingController:
        def __init__(self):
            self.events = []

        def accept_external_event(self, record):
            self.events.append(record)

    window = SandboxTargetWindow.__new__(SandboxTargetWindow)
    window._tk = SimpleNamespace(TclError=TclError)
    window._closed = False
    window._ipc_queue = Queue()
    window._ipc_queue.put({"type": "key_tap", "key": "a"})
    window.controller = RecordingController()
    window.window = FakeWindow()
    window._poll_id = window.window.after(40, window._drain_ipc_events)
    window._ipc_server = None

    first_timer = window._poll_id
    window._drain_ipc_events()
    second_timer = window._poll_id
    window._drain_ipc_events()

    assert window.controller.events == [{"type": "key_tap", "key": "a"}]
    assert window.window.cancelled == [first_timer, second_timer]
    assert list(window.window.callbacks) == [window._poll_id]

    active_timer = window._poll_id
    window.close()
    scheduled_count = window.window.next_id
    window._drain_ipc_events()
    assert window._closed and window._poll_id is None
    assert window.window.cancelled[-1] == active_timer
    assert window.window.callbacks == {} and window.window.destroyed
    assert window.window.next_id == scheduled_count

    broken_window = SandboxTargetWindow.__new__(SandboxTargetWindow)
    broken_window._tk = SimpleNamespace(TclError=TclError)
    broken_window._closed = False
    broken_window.window = FakeWindow()
    broken_window.window.raise_on_teardown = True
    broken_window._poll_id = "expired"
    broken_window._ipc_server = None
    broken_window.close()
    assert broken_window._closed and broken_window._poll_id is None
    assert broken_window.window.destroyed


def test_standalone_module_help_and_stdio_subprocess(tmp_path):
    help_result = subprocess.run(
        [sys.executable, "-B", "-m", "io_simulator", "--help"],
        cwd=ROOT, capture_output=True, text=True, timeout=5,
    )
    assert help_result.returncode == 0
    assert "--mode {window,stdio,tcp}" in help_result.stdout

    log_path = tmp_path / "events.ndjson"
    requests = [
        {"op": "ping"},
        {"op": "event", "event": {"type": "key_down", "key": "q", "timestamp": 1.0}},
        {"op": "snapshot"},
        {"op": "shutdown"},
    ]
    result = subprocess.run(
        [sys.executable, "-B", "-m", "io_simulator", "--mode", "stdio", "--output-log", str(log_path)],
        cwd=ROOT, input="".join(json.dumps(item) + chr(10) for item in requests),
        capture_output=True, text=True, timeout=5,
    )
    assert result.returncode == 0, result.stderr
    responses = [json.loads(line) for line in result.stdout.splitlines()]
    assert [response.get("result") for response in responses[:1]] == ["pong"]
    assert responses[1]["event"]["key"] == "q"
    assert responses[2]["snapshot"]["keys"]["held"] == ["q"]
    assert responses[3]["shutdown"] is True
    logged = [json.loads(line) for line in log_path.read_text(encoding="utf-8").splitlines()]
    assert logged == [responses[1]["event"]]


def test_standalone_tcp_mode_reports_endpoint_and_shuts_down():
    process = subprocess.Popen(
        [sys.executable, "-B", "-m", "io_simulator", "--mode", "tcp"],
        cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )
    try:
        endpoint = process.stderr.readline().strip()
        port = int(endpoint.rsplit(":", 1)[1])
        assert send_tcp_request("127.0.0.1", port, {"op": "ping"}) == {"ok": True, "result": "pong"}
        assert send_tcp_request("127.0.0.1", port, {"op": "shutdown"}) == {"ok": True, "shutdown": True}
        process.communicate(timeout=5)
        assert process.returncode == 0
    finally:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
