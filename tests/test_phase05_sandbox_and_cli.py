from __future__ import annotations

import json
import sys
from types import ModuleType
from unittest.mock import Mock

import pytest

from adaptive_runner._sandbox_controller import SandboxStudioController
from adaptive_runner.adapters import JsonlStateSource
from adaptive_runner.cli import build_parser, main, main_sandbox
from adaptive_runner.config import default_keymap
from io_simulator import Simulator


def _send(studio, event_type, key, timestamp):
    event = studio.simulator.process_event(event_type, key=key, timestamp=timestamp)
    return studio.handle_event(event)


def test_controller_resolves_events_and_exposes_studio_telemetry(tmp_path):
    output = tmp_path / "state.jsonl"
    simulator = Simulator()
    studio = SandboxStudioController(simulator=simulator, state_output=output)

    down = _send(studio, "key_down", "d", 1.0)
    up = _send(studio, "key_up", "d", 1.25)
    summary = studio.summary

    assert (down.role, down.action_id, down.canonical_key) == ("action", "BATTERY", "d")
    assert (up.dwell, up.inter_event_interval) == (0.25, 0.25)
    assert summary["input_key"] == "d" and summary["canonical_key"] == "d"
    assert summary["role"] == "action" and summary["action"] == "BATTERY"
    assert summary["dwell_ms"] == 250 and summary["interval_ms"] == 250
    assert summary["reward"] == 0 and summary["jsonl_count"] == 2
    assert "CAPS_LOCK" in summary["active_hotkeys"] and len(studio.rows) == 10
    assert len(json.loads(output.read_text().splitlines()[0])["state"]) == 14


def test_capture_rebinds_without_reward_and_conflicts_preserve_maps(tmp_path):
    output = tmp_path / "captured.jsonl"
    studio = SandboxStudioController(state_output=output)
    studio.begin_capture("TELEPORT")
    captured = _send(studio, "key_tap", "F1", 1.0)
    assert captured.role == "capture" and captured.action_id is None
    assert studio.keymap.action_keys["TELEPORT"] == "F1"
    assert studio.bridge.keymap is studio.keymap
    captured_row = json.loads(output.read_text(encoding="utf-8").splitlines()[0])
    assert captured_row["role"] == "capture" and captured_row["task_reward"] == 0.0
    before_active, before_saved = studio.keymap, studio.session.saved_keymap

    studio.begin_capture("TELEPORT")
    conflict = _send(studio, "key_tap", "d", 2.0)
    assert conflict.role == "capture" and conflict.action_id is None
    assert studio.keymap == before_active and studio.session.saved_keymap == before_saved
    assert studio.summary["validation_level"] == "error"
    assert "conflict" in studio.summary["validation_message"].lower()


def test_apply_reset_load_save_and_test_keymap_stay_synchronized(tmp_path):
    studio = SandboxStudioController()
    path = tmp_path / "custom.json"
    studio.apply_binding("BATTERY", "F2")
    studio.save_keymap(path)
    assert studio.session.saved_keymap == studio.bridge.keymap
    assert studio.test_key("F2").action_id == "BATTERY"
    assert _send(studio, "key_tap", "F2", 1.0).action_id == "BATTERY"

    other = SandboxStudioController()
    other.load_keymap(path)
    assert other.keymap == studio.keymap
    other.reset_default()
    assert other.keymap == default_keymap() == other.bridge.keymap
    assert other.rows[1]["key"] == default_keymap().action_keys["BATTERY"]
    assert _send(other, "key_tap", "d", 1.0).action_id == "BATTERY"


def test_consumer_customizer_exposes_only_user_settings_and_persists_changes(monkeypatch, tmp_path):
    class FakeStringVar:
        def __init__(self, value=""):
            self.value = value

        def get(self):
            return self.value

        def set(self, value):
            self.value = value
        def trace_add(self, *_args):
            pass

    class FakeWidget:
        instances = []

        def __init__(self, *_args, **options):
            self.options = options
            self.bindings = {}
            self.focused = False
            self.instances.append(self)

        def pack(self, **_options):
            pass

        def grid(self, **_options):
            pass

        def columnconfigure(self, *_args, **_options):
            pass

        def configure(self, **options):
            self.options.update(options)

        def bind(self, sequence, callback):
            self.bindings[sequence] = callback

        def focus_set(self):
            self.focused = True
        def delete(self, *_args):
            pass
        def insert(self, *_args):
            pass
        def curselection(self):
            return ()

        def invoke(self):
            self.options["command"]()

    fake_tk = ModuleType("tkinter")
    fake_tk.StringVar = fake_tk.BooleanVar = FakeStringVar
    fake_tk.LabelFrame = fake_tk.Frame = fake_tk.Label = FakeWidget
    fake_tk.filedialog = ModuleType("tkinter.filedialog")
    paths = {"open": ""}
    fake_tk.filedialog.askopenfilename = lambda **_options: paths["open"]
    fake_tk.filedialog.asksaveasfilename = lambda **_options: ""
    fake_tk.ttk = ModuleType("tkinter.ttk")
    fake_tk.ttk.LabelFrame = fake_tk.ttk.Frame = fake_tk.ttk.Label = FakeWidget
    fake_tk.ttk.Combobox = fake_tk.ttk.Entry = fake_tk.ttk.Button = FakeWidget
    fake_tk.ttk.Checkbutton = FakeWidget
    fake_tk.Listbox = FakeWidget
    monkeypatch.setitem(sys.modules, "tkinter", fake_tk)

    from adaptive_runner._sandbox_view import build_customizer_panel

    FakeWidget.instances.clear()
    studio = SandboxStudioController()
    persisted = []
    refresh = build_customizer_panel(object(), studio, on_change=lambda: persisted.append(studio.keymap))
    widgets = FakeWidget.instances
    buttons = {widget.options.get("text"): widget for widget in widgets if "command" in widget.options}
    selection = next(widget for widget in widgets if widget.options.get("values"))
    selection.options["textvariable"].set("BATTERY")
    value = next(widget.options["textvariable"] for widget in widgets if "textvariable" in widget.options and widget.options.get("width") == 12)
    value.set("F2")
    buttons["적용"].invoke()
    assert studio.keymap.action_keys["BATTERY"] == "F2"
    assert persisted == [studio.keymap]
    labels = {widget.options.get("text", "") for widget in widgets}
    rendered = " ".join(map(str, labels))
    assert "유저 커스텀 설정" in rendered
    assert not any(forbidden in rendered for forbidden in ("D-01", "Load Trace", "Reward", "Canonical key", "IPC disabled"))
    assert callable(refresh) and selection


def test_reset_events_clears_simulator_bridge_and_state_output(tmp_path):
    path = tmp_path / "events.jsonl"
    studio = SandboxStudioController(state_output=path)
    _send(studio, "key_tap", "x", 1.0)
    assert studio.summary["jsonl_count"] == 1

    studio.reset_events()

    assert studio.simulator.events() == []
    assert path.read_text(encoding="utf-8") == ""
    assert studio.summary["jsonl_count"] == 0 and studio.bridge.keymap == studio.keymap


def test_state_output_roundtrips_through_jsonl_state_source(tmp_path):
    path = tmp_path / "export" / "state.jsonl"
    studio = SandboxStudioController(state_output=path)
    _send(studio, "key_tap", "x", 4.0)
    expected = studio.bridge.read()
    actual = JsonlStateSource(path).read()

    assert actual == expected
    assert actual.values is not None and len(actual.values) == 14
    assert studio.summary["jsonl_count"] == 1


def test_studio_keymap_runs_through_complete_offline_cli_pipeline(tmp_path):
    studio = SandboxStudioController()
    keymap_path = tmp_path / "studio-keymap.json"
    studio.apply_binding("BATTERY", "F2")
    studio.save_keymap(keymap_path)
    training, held_out = tmp_path / "training.jsonl", tmp_path / "held-out.jsonl"
    model, audit, replay = (tmp_path / name for name in ("model.json", "audit.json", "replay.json"))

    assert main(["--mode", "sim", "--keymap", str(keymap_path), "--steps", "96", "--output", str(training)]) == 0
    assert main(["--mode", "fit", "--keymap", str(keymap_path), "--trace", str(training), "--output", str(model)]) == 0
    assert main(["--mode", "sim", "--keymap", str(keymap_path), "--seed", "14", "--steps", "96", "--output", str(held_out)]) == 0
    assert main(["--mode", "audit", "--keymap", str(keymap_path), "--trace", str(held_out), "--model", str(model), "--output", str(audit)]) == 0
    assert main(["--mode", "replay", "--keymap", str(keymap_path), "--trace", str(held_out), "--model", str(model), "--output", str(replay)]) == 0
    assert [json.loads(path.read_text())["mode"] for path in (audit, replay)] == ["audit", "replay"]


def test_sandbox_help_and_mocked_launch_wiring(monkeypatch, tmp_path, capsys):
    with pytest.raises(SystemExit) as help_exit:
        build_parser().parse_args(["--mode", "sandbox", "--help"])
    assert help_exit.value.code == 0
    help_text = capsys.readouterr().out
    assert all(option in help_text for option in ("--title", "--host", "--port", "--enable-ipc", "--state-output"))

    from adaptive_runner import sandbox_app

    launch = Mock()
    monkeypatch.setattr(sandbox_app, "launch_sandbox", launch)
    state_path = tmp_path / "sandbox.jsonl"
    assert main(["--mode", "sandbox", "--title", "Test Studio", "--host", "127.0.0.1",
                 "--port", "0", "--enable-ipc", "--state-output", str(state_path)]) == 0
    launch.assert_called_once()
    kwargs = launch.call_args.kwargs
    assert kwargs["keymap"] == default_keymap() and kwargs["title"] == "Test Studio"
    assert kwargs["ipc_port"] == 0 and kwargs["state_output"] == state_path

    custom_keymap = default_keymap().to_mapping()
    custom_keymap["action_keys"]["BATTERY"] = "F2"
    keymap_path = tmp_path / "keys.json"
    keymap_path.write_text(json.dumps(custom_keymap), encoding="utf-8")
    assert main(["--mode", "sandbox", "--keymap", str(keymap_path)]) == 0
    assert launch.call_args.kwargs["keymap"].action_keys["BATTERY"] == "F2"

    launch.reset_mock()
    assert main_sandbox([]) == 0
    launch.assert_called_once()
    assert launch.call_args.kwargs["title"] == "Adaptive Runner Verification Sandbox"
