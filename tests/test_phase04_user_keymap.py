from __future__ import annotations

import ctypes
import json
from types import SimpleNamespace
from unittest.mock import Mock

import pytest

from adaptive_runner.adapters import (
    CtypesWin32InputAPI,
    CtypesWin32SensorAPI,
    KinematicAction,
    PynputControllerAdapter,
    PynputSensorAdapter,
    SimulationGate,
    Win32ControllerAdapter,
    Win32SensorAdapter,
)
from adaptive_runner.authority import ControlAuthority
from adaptive_runner.config import (
    ACTION_KEYS,
    ACTIONS,
    KEYBOARD_DIM,
    NOISE_KEYS,
    TIME_SERIES_DIM,
    TRACKED_VK_CODES,
    KeymapConfig,
    default_keymap,
    key_to_pynput_name,
    key_to_vk,
    load_keymap,
    key_chord_parts,
    normalize_key_name,
    supported_key_names,
)


def _custom_keymap(**overrides) -> KeymapConfig:
    values = {
        "action_keys": dict(ACTION_KEYS),
        "noise_keys": ("F3", "4"),
        "arm_toggle_key": "F10",
        "shutdown_key": "F11",
        "tracked_keys": ("F1", "F2", "A", "B", "C", "D", "E", "F", "SHIFT", "SPACE", "ENTER"),
    }
    values.update(overrides)
    return KeymapConfig(**values)


def test_default_keymap_preserves_verified_bindings_and_observation_shape():
    keymap = default_keymap()
    assert dict(keymap.action_keys) == ACTION_KEYS == {
        "BATTERY": "d",
        "SNACK": "x",
        "TELEPORT": "UP",
        "REST": "w",
        "SHOWBOAT": "q",
        "TURN_BACK": "s",
        "TURN_LEFT": "LEFT",
        "TURN_RIGHT": "RIGHT",
    }
    assert keymap.noise_keys == NOISE_KEYS
    assert tuple(key_to_vk(key) for key in keymap.tracked_keys) == TRACKED_VK_CODES
    assert set(keymap.action_keys) == set(ACTIONS) - {"WAIT", "NOISE"}
    assert KEYBOARD_DIM == 11
    assert TIME_SERIES_DIM == 17
    with pytest.raises(TypeError):
        keymap.action_keys["BATTERY"] = "z"


def test_keymap_normalizes_supported_names_for_win32_and_pynput():
    assert key_to_vk("page_up") == 0x21
    assert key_to_vk("a") == ord("A")
    assert key_to_vk("f12") == 0x7B
    assert key_to_pynput_name("PAGE_UP") == "page_up"
    assert key_to_pynput_name("A") == "a"
    assert key_to_pynput_name("SPACE") == "space"


def test_ansi_104_key_domain_normalizes_oem_numpad_and_side_modifiers():
    names = set(supported_key_names())
    expected = {
        "GRAVE", "MINUS", "EQUAL", "LBRACKET", "RBRACKET", "BACKSLASH", "SEMICOLON",
        "APOSTROPHE", "COMMA", "PERIOD", "SLASH", "NUMPAD0", "NUMPAD9", "NUMPAD_MUL",
        "NUMPAD_ADD", "NUMPAD_SUB", "NUMPAD_DEC", "NUMPAD_DIV", "LSHIFT", "RSHIFT",
        "LCTRL", "RCTRL", "LALT", "RALT", "LWIN", "RWIN", "MENU", "PRINT_SCREEN",
        "SCROLL_LOCK", "NUM_LOCK", "NUMPAD_ENTER",
    }
    assert expected <= names
    assert normalize_key_name("-") == "MINUS"
    assert normalize_key_name("[") == "LBRACKET"
    assert normalize_key_name("/") == "SLASH"
    assert key_to_vk("RCTRL") == 0xA3
    assert key_to_vk("NUMPAD_DIV") == 0x6F


def test_chord_normalization_and_control_overlap_validation():
    assert normalize_key_name(" shift + s ") == "SHIFT+s"
    assert key_chord_parts("s+ctrl") == ("CTRL", "s")
    keymap = _custom_keymap(action_keys={**ACTION_KEYS, "BATTERY": "CTRL+S"})
    assert keymap.action_keys["BATTERY"] == "CTRL+s"
    assert keymap.action_vks["BATTERY"] == ord("S")
    with pytest.raises(ValueError, match="overlap"):
        _custom_keymap(
            action_keys={**ACTION_KEYS, "BATTERY": "CTRL+S"},
            arm_toggle_key="CTRL",
        )


def test_json_keymap_loads_and_normalizes_custom_configuration(tmp_path):
    path = tmp_path / "keys.json"
    path.write_text(json.dumps({
        "action_keys": {**ACTION_KEYS, "BATTERY": "f1", "TELEPORT": "page_up"},
        "noise_keys": ["ctrl", "0"],
        "arm_toggle_key": "f10",
        "shutdown_key": "f11",
        "tracked_keys": ["f1", "f2", "a", "b", "c", "d", "e", "f", "shift", "space", "enter"],
    }), encoding="utf-8")

    keymap = load_keymap(path)
    assert keymap.action_keys["BATTERY"] == "F1"
    assert keymap.action_keys["TELEPORT"] == "PAGE_UP"
    assert keymap.noise_keys == ("CTRL", "0")
    assert keymap.arm_toggle_key == "F10"
    assert keymap.shutdown_key == "F11"
    assert keymap.tracked_keys[0:2] == ("F1", "F2")


@pytest.mark.parametrize("change, message", [
    ({"action_keys": {}}, "action_keys"),
    ({"action_keys": {**ACTION_KEYS, "OTHER": "a"}}, "action_keys"),
    ({"action_keys": {**ACTION_KEYS, "BATTERY": ""}}, "key"),
    ({"action_keys": {**ACTION_KEYS, "BATTERY": "F13"}}, "unsupported"),
    ({"action_keys": {**ACTION_KEYS, "BATTERY": True}}, "string"),
    ({"noise_keys": []}, "noise_keys"),
    ({"noise_keys": [False]}, "string"),
    ({"tracked_keys": ["A"] * 10}, "exactly 11"),
    ({"arm_toggle_key": "CAPS_LOCK", "shutdown_key": "caps_lock"}, "different"),
    ({"arm_toggle_key": "d"}, "overlap"),
    ({"shutdown_key": "PAGE_DOWN"}, "overlap"),
    ({"unknown_field": True}, "unknown"),
])
def test_invalid_or_conflicting_keymaps_fail_closed(change, message):
    values = {
        "action_keys": dict(ACTION_KEYS),
        "noise_keys": list(NOISE_KEYS),
        "arm_toggle_key": "CAPS_LOCK",
        "shutdown_key": "PAUSE",
        "tracked_keys": ["W", "A", "S", "D", "Q", "E", "R", "F", "SHIFT", "SPACE", "ENTER"],
    }
    values.update(change)
    with pytest.raises((TypeError, ValueError), match=message):
        KeymapConfig.from_mapping(values)


def test_json_keymap_rejects_invalid_root_and_malformed_json(tmp_path):
    path = tmp_path / "invalid.json"
    path.write_text("[]", encoding="utf-8")
    with pytest.raises(ValueError, match="object"):
        load_keymap(path)
    path.write_text("{bad", encoding="utf-8")
    with pytest.raises(ValueError, match="JSON"):
        load_keymap(path)


@pytest.mark.parametrize("bom, encoding", [
    (b"\xef\xbb\xbf", "utf-8"),
    (b"\xff\xfe", "utf-16-le"),
    (b"\xfe\xff", "utf-16-be"),
])
def test_json_keymap_loads_bom_encoded_files(tmp_path, bom, encoding):
    path = tmp_path / "bom-keymap.json"
    serialized = json.dumps(default_keymap().to_mapping())
    path.write_bytes(bom + serialized.encode(encoding))

    assert load_keymap(path) == default_keymap()


def test_json_keymap_rejects_invalid_binary_encoding_as_value_error(tmp_path):
    path = tmp_path / "binary-keymap.json"
    path.write_bytes(b"\xff\x00\xfe\x80")

    with pytest.raises(ValueError, match="encoding"):
        load_keymap(path)


def test_win32_controller_dispatches_custom_action_and_noise_keys():
    class Api:
        def __init__(self):
            self.calls = []

        def foreground_title(self):
            return "Test Window"

        def key(self, key, pressed, marker):
            self.calls.append((key, pressed, marker))

        def move(self, *_args):
            raise AssertionError("pointer dispatch was not expected")

    api = Api()
    keymap = _custom_keymap(action_keys={**ACTION_KEYS, "BATTERY": "F1"}, noise_keys=("F3",))
    controller = Win32ControllerAdapter(api, "Test Window", sleeper=lambda _delay: None, keymap=keymap)
    authority = ControlAuthority(lambda: 1.0)
    authority.arm()
    with authority.authorized_step() as token:
        controller.dispatch(KinematicAction("BATTERY", "key", 0.01, 0.1), token)
        controller.dispatch(KinematicAction("NOISE", "key", 0.01, 0.1), token)
    assert [call[:2] for call in api.calls] == [
        ("F1", True), ("F1", False), ("F3", True), ("F3", False),
    ]


def test_win32_controller_dispatches_chord_with_stagger_and_release_order():
    class Api:
        def __init__(self):
            self.calls = []

        def foreground_title(self):
            return "Test Window"

        def key(self, key, pressed, marker):
            self.calls.append((key, pressed))

        def move(self, *_args):
            raise AssertionError("pointer dispatch was not expected")

    api = Api()
    keymap = _custom_keymap(action_keys={**ACTION_KEYS, "BATTERY": "CTRL+S"})
    controller = Win32ControllerAdapter(api, "Test Window", sleeper=lambda _delay: None, keymap=keymap)
    authority = ControlAuthority(lambda: 1.0)
    authority.arm()
    with authority.authorized_step() as token:
        controller.dispatch(KinematicAction("BATTERY", "key", 0.01, 0.1), token)
    assert api.calls == [("CTRL", True), ("s", True), ("s", False), ("CTRL", False)]


def test_pynput_controller_translates_custom_action_with_mocked_controller():
    class Controller:
        def __init__(self):
            self.calls = []

        def press(self, key):
            self.calls.append(("press", key))

        def release(self, key):
            self.calls.append(("release", key))

    page_up = object()
    f3 = object()
    keyboard_module = SimpleNamespace(Key=SimpleNamespace(page_up=page_up, f3=f3))
    fake_controller = Controller()
    keymap = _custom_keymap(
        action_keys={**ACTION_KEYS, "TELEPORT": "PAGE_UP"},
        noise_keys=("F3",),
    )
    controller = PynputControllerAdapter(
        controller=fake_controller,
        keyboard_module=keyboard_module,
        sleeper=lambda _delay: None,
        keymap=keymap,
    )
    authority = ControlAuthority(lambda: 1.0)
    authority.arm()
    with authority.authorized_step() as token:
        controller.dispatch("TELEPORT", token)
        controller.dispatch("NOISE", token)
    assert fake_controller.calls == [
        ("press", page_up), ("release", page_up),
        ("press", f3), ("release", f3),
    ]


def test_pynput_controller_dispatches_chord_as_separate_mocked_keys():
    class Controller:
        def __init__(self):
            self.calls = []

        def press(self, key):
            self.calls.append(("press", key))

        def release(self, key):
            self.calls.append(("release", key))

    ctrl = object()
    fake_controller = Controller()
    keymap = _custom_keymap(action_keys={**ACTION_KEYS, "BATTERY": "CTRL+S"})
    adapter = PynputControllerAdapter(
        controller=fake_controller,
        keyboard_module=SimpleNamespace(Key=SimpleNamespace(ctrl=ctrl)),
        sleeper=lambda _delay: None,
        keymap=keymap,
    )
    authority = ControlAuthority(lambda: 1.0)
    authority.arm()
    with authority.authorized_step() as token:
        adapter.dispatch("BATTERY", token)
    assert fake_controller.calls == [
        ("press", ctrl), ("press", "s"), ("release", "s"), ("release", ctrl),
    ]


def test_win32_sensor_uses_custom_hotkeys_debounces_repeats_and_maps_tracked_keys():
    class Api:
        def run(self, keyboard_callback, mouse_callback, ready):
            self.keyboard = keyboard_callback
            self.mouse = mouse_callback
            ready.set()

        def stop(self):
            return None

        def read_context(self):
            return {
                "caps_lock": False,
                "ime": False,
                "focus_valid": True,
                "screen_bounds_valid": True,
                "pressed_vks": (key_to_vk("F2"),),
            }

    api = Api()
    sensor = Win32SensorAdapter(api, monotonic=lambda: 1.0, keymap=_custom_keymap())
    calls = {"arm": 0, "shutdown": 0, "human": 0}
    callbacks = SimpleNamespace(
        on_arm_toggle=lambda: calls.__setitem__("arm", calls["arm"] + 1),
        on_shutdown=lambda: calls.__setitem__("shutdown", calls["shutdown"] + 1),
        on_human_input=lambda: calls.__setitem__("human", calls["human"] + 1),
    )
    sensor.start(callbacks)
    try:
        f10, f11, f1 = map(key_to_vk, ("F10", "F11", "F1"))
        api.keyboard(f10, True)
        api.keyboard(f10, True)
        api.keyboard(f10, False)
        api.keyboard(f10, True)
        api.keyboard(f11, True)
        api.keyboard(f11, True)
        api.keyboard(f1, True)
        api.keyboard(f1, True)
        observation = sensor.sample()
    finally:
        sensor.stop()

    assert calls == {"arm": 2, "shutdown": 1, "human": 1}
    assert observation[:KEYBOARD_DIM] == (1.0, 1.0) + (0.0,) * (KEYBOARD_DIM - 2)
    assert len(observation) == TIME_SERIES_DIM


def test_pynput_sensor_uses_custom_hotkeys_repeat_debounce_and_tracked_mapping():
    class Metadata:
        def read(self):
            return 0.0, 0.0

    sensor = PynputSensorAdapter(metadata_sensor=Metadata(), monotonic=lambda: 1.0, keymap=_custom_keymap())
    gate = SimulationGate()
    sensor._simulation = gate
    calls = {"arm": 0, "shutdown": 0, "human": 0}
    sensor._callbacks = SimpleNamespace(
        on_arm_toggle=lambda: calls.__setitem__("arm", calls["arm"] + 1),
        on_shutdown=lambda: calls.__setitem__("shutdown", calls["shutdown"] + 1),
        on_human_input=lambda: calls.__setitem__("human", calls["human"] + 1),
    )
    f10 = SimpleNamespace(vk=key_to_vk("F10"), name="f10")
    f11 = SimpleNamespace(vk=key_to_vk("F11"), name="f11")
    f2 = SimpleNamespace(vk=key_to_vk("F2"), name="f2")
    sensor._on_press(f10)
    sensor._on_press(f10)
    sensor._on_release(f10)
    sensor._on_press(f10)
    sensor._on_press(f11)
    sensor._on_press(f11)
    sensor._on_press(f2)
    sensor._on_press(f2)
    observation = sensor.sample()

    assert calls == {"arm": 2, "shutdown": 1, "human": 1}
    assert observation[1] == 1.0
    assert len(observation) == TIME_SERIES_DIM


def test_ctypes_apis_map_configured_keys_through_mocked_win32_functions(monkeypatch):
    import adaptive_runner.adapters as adapters

    keymap = _custom_keymap(action_keys={**ACTION_KEYS, "BATTERY": "F1"})
    user32 = Mock()
    kernel32 = Mock()
    user32.SendInput.return_value = 1
    user32.GetForegroundWindow.return_value = 10
    def write_mock_window_title(_handle, buffer, _size):
        buffer.value = "Mock Window"
        return len(buffer.value)

    user32.GetWindowTextW.side_effect = write_mock_window_title
    user32.GetCursorPos.return_value = 1
    user32.GetSystemMetrics.return_value = 1920
    user32.GetKeyState.return_value = 0
    user32.GetAsyncKeyState.side_effect = lambda code: 0x8000 if code == key_to_vk("F2") else 0
    monkeypatch.setattr(adapters.platform, "system", lambda: "Windows")
    monkeypatch.setattr(ctypes, "windll", SimpleNamespace(user32=user32, kernel32=kernel32), raising=False)

    input_api = CtypesWin32InputAPI(keymap)
    sent_codes = []

    def capture_send_input(_count, pointer, _size):
        event = ctypes.cast(pointer, ctypes.POINTER(input_api._input_type)).contents
        sent_codes.append(event.ki.wVk)
        return 1

    user32.SendInput.side_effect = capture_send_input
    input_api.key(keymap.action_keys["BATTERY"], True, 19)
    assert sent_codes == [key_to_vk("F1")]

    sensor_api = CtypesWin32SensorAPI(keymap)
    context = sensor_api.read_context()
    assert context["pressed_vks"] == (key_to_vk("F2"),)
    assert sensor_api.keymap is keymap
    assert key_to_vk("CAPS_LOCK") in [call.args[0] for call in user32.GetKeyState.call_args_list]


def test_application_keeps_injected_keymap_without_starting_runtime():
    from adaptive_runner.application import RunnerApplication

    keymap = _custom_keymap()
    application = RunnerApplication(
        sensor=object(),
        controller=object(),
        presentation=object(),
        keymap=keymap,
    )
    assert application.keymap is keymap


def test_cli_loads_custom_keymap_and_reports_sampled_trace_integrity(
    tmp_path, capsys, monkeypatch
):
    from adaptive_runner import cli

    keymap_path = tmp_path / "keys.json"
    keymap_path.write_text(json.dumps({
        "action_keys": dict(ACTION_KEYS),
        "noise_keys": list(NOISE_KEYS),
        "arm_toggle_key": "F10",
        "shutdown_key": "F11",
        "tracked_keys": list(default_keymap().tracked_keys),
    }), encoding="utf-8")
    trace = tmp_path / "sim.jsonl"
    assert cli.main([
        "--mode", "sim", "--keymap", str(keymap_path), "--steps", "24",
        "--output", str(trace),
    ]) == 0

    class FixedModel:
        def sample_action(self, _action=None):
            return "TURN_LEFT"

    monkeypatch.setattr(cli.BehaviorModel, "fit", lambda *_args, **_kwargs: FixedModel())
    report_path = tmp_path / "replay.json"
    assert cli.main([
        "--mode", "replay", "--keymap", str(keymap_path), "--trace", str(trace),
        "--output", str(report_path),
    ]) == 0
    capsys.readouterr()

    report = json.loads(report_path.read_text(encoding="utf-8"))
    assert report["source_actions"] == report["sampled_actions"] == 24
    assert report["integrity"]["entropy_collapse"] is False
    assert report["sampled_action_integrity"]["entropy_collapse"] is True
    assert report["sampled_action_integrity"]["trip"] is True


def test_cli_rejects_non_string_keymap_values_without_traceback(tmp_path, capsys):
    from adaptive_runner.cli import main

    path = tmp_path / "invalid-keys.json"
    path.write_text(json.dumps({"action_keys": {**ACTION_KEYS, "BATTERY": False}}), encoding="utf-8")
    with pytest.raises(SystemExit) as error:
        main(["--mode", "sim", "--keymap", str(path)])
    assert error.value.code == 2
    stderr = capsys.readouterr().err
    assert "key values must be strings" in stderr
    assert "Traceback" not in stderr


def test_cli_prints_customizable_default_keymap_json(capsys):
    from adaptive_runner.cli import main

    assert main(["--print-default-keymap"]) == 0
    printed = json.loads(capsys.readouterr().out)
    assert printed["action_keys"] == ACTION_KEYS
    assert printed["noise_keys"] == list(NOISE_KEYS)
    assert printed["arm_toggle_key"] == "CAPS_LOCK"
    assert printed["shutdown_key"] == "PAUSE"
    assert len(printed["tracked_keys"]) == KEYBOARD_DIM


def test_cli_writes_default_keymap_to_output_and_confirms_path(tmp_path, capsys):
    from adaptive_runner.cli import main

    output_path = tmp_path / "config" / "keymap.json"
    assert main(["--print-default-keymap", "--output", str(output_path)]) == 0

    stdout = capsys.readouterr().out
    assert json.loads(stdout) == {"keymap": str(output_path)}
    written = output_path.read_bytes()
    assert written.startswith(b"{")
    assert written.endswith(b"\n")
    assert json.loads(written.decode("utf-8")) == default_keymap().to_mapping()


def test_cli_live_mode_retains_confirmation_window_model_and_platform_gates(tmp_path, capsys, monkeypatch):
    from adaptive_runner import cli

    gate_cases = [
        ([], "--confirm-live"),
        (["--confirm-live"], "--authorized-window"),
        (["--confirm-live", "--authorized-window", "Test Window"], "--model"),
    ]
    for flags, expected_error in gate_cases:
        with pytest.raises(SystemExit) as error:
            cli.main(["--mode", "live", *flags])
        assert error.value.code == 2
        assert expected_error in capsys.readouterr().err

    monkeypatch.setattr(cli.platform, "system", lambda: "Linux")
    with pytest.raises(SystemExit) as error:
        cli.main([
            "--mode", "live", "--confirm-live", "--authorized-window", "Test Window",
            "--model", str(tmp_path / "model.json"),
        ])
    assert error.value.code == 2
    assert "only on Windows" in capsys.readouterr().err


def test_cli_live_composition_passes_one_keymap_through_fully_mocked_components(tmp_path, monkeypatch):
    from adaptive_runner import application, cli, learning, presentation

    keymap_path = tmp_path / "keys.json"
    keymap_path.write_text(json.dumps({
        "action_keys": {**ACTION_KEYS, "BATTERY": "F1"},
        "noise_keys": list(NOISE_KEYS),
        "arm_toggle_key": "F10",
        "shutdown_key": "F11",
        "tracked_keys": list(default_keymap().tracked_keys),
    }), encoding="utf-8")
    observed = {}

    class FakeCtypesSensorAPI:
        def __init__(self, keymap):
            observed["sensor_api_keymap"] = keymap

    class FakeCtypesInputAPI:
        def __init__(self, keymap):
            observed["input_api_keymap"] = keymap

    class FakeSensorAdapter:
        def __init__(self, api, **kwargs):
            observed["sensor_api"] = api
            observed["sensor_keymap"] = kwargs["keymap"]

    class FakeControllerAdapter:
        def __init__(self, api, authorized_window, **kwargs):
            observed["input_api"] = api
            observed["authorized_window"] = authorized_window
            observed["controller_keymap"] = kwargs["keymap"]

    class FakePresentation:
        pass

    class FakeAgent:
        pass

    class FakeApplication:
        def __init__(self, **kwargs):
            observed["application_kwargs"] = kwargs

        def run(self):
            observed["application_ran"] = True

    monkeypatch.setattr(cli.platform, "system", lambda: "Windows")
    monkeypatch.setattr(cli.BehaviorModel, "load", lambda *_args, **_kwargs: object())
    monkeypatch.setattr(cli, "CtypesWin32SensorAPI", FakeCtypesSensorAPI)
    monkeypatch.setattr(cli, "CtypesWin32InputAPI", FakeCtypesInputAPI)
    monkeypatch.setattr(cli, "Win32SensorAdapter", FakeSensorAdapter)
    monkeypatch.setattr(cli, "Win32ControllerAdapter", FakeControllerAdapter)
    monkeypatch.setattr(application, "RunnerApplication", FakeApplication)
    monkeypatch.setattr(presentation, "TkPresentation", FakePresentation)
    monkeypatch.setattr(learning, "DualStreamOnlineAgent", FakeAgent)

    assert cli.main([
        "--mode", "live", "--confirm-live", "--authorized-window", "Mock Window",
        "--model", str(tmp_path / "model.json"), "--keymap", str(keymap_path),
    ]) == 0

    keymap = observed["sensor_api_keymap"]
    assert observed["input_api_keymap"] is keymap
    assert observed["sensor_keymap"] is keymap
    assert observed["controller_keymap"] is keymap
    assert observed["application_kwargs"]["keymap"] is keymap
    assert observed["authorized_window"] == "Mock Window"
    assert observed["application_ran"] is True

