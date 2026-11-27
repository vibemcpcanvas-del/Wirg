import json
import math

import pytest

from adaptive_runner.config import ACTION_KEYS, KeymapConfig, default_keymap
from adaptive_runner.adapters import ExternalStateFeeder, JsonlStateSource, PynputControllerAdapter
from adaptive_runner.authority import ControlAuthority
from adaptive_runner.keymap_customizer import KeymapCustomizerSession
from adaptive_runner.simulator_bridge import AdaptiveRunnerBridge
from io_simulator import Simulator

def _custom_keymap(**overrides):
    values = default_keymap().to_mapping()
    values.update(overrides)
    return KeymapConfig(**values)

def _dispatch_key(keymap, action):
    class Recorder:
        def __init__(self):
            self.keys = []

        def tap(self, key):
            self.keys.append(key)

    recorder = Recorder()
    controller = PynputControllerAdapter(controller=recorder, keymap=keymap)
    authority = ControlAuthority(lambda: 10.0)
    authority.arm()
    with authority.authorized_step() as token:
        controller.dispatch(action, token)
    return recorder.keys[0]

@pytest.mark.parametrize(
    ("key", "action"),
    [("UP", "TELEPORT"), ("d", "BATTERY"), ("x", "SNACK"),
     ("w", "REST"), ("q", "SHOWBOAT"), ("s", "TURN_BACK"),
     ("LEFT", "TURN_LEFT"), ("RIGHT", "TURN_RIGHT")],
)
def test_default_keymap_resolution_matches_dispatch_binding(key, action):
    keymap = default_keymap()
    bridge = AdaptiveRunnerBridge(keymap=keymap)
    simulator = Simulator(clock=lambda: 10.0)
    event = simulator.process_event("key_tap", key=key, timestamp=10.0)

    result = bridge.consume_event(event)

    assert (result.role, result.action_id, result.vk) == ("action", action, keymap.action_vks[action])

    assert _dispatch_key(keymap, action) == result.canonical_key

def test_swapping_action_bindings_changes_resolution_of_the_same_key():
    actions = dict(ACTION_KEYS)
    actions.update(TELEPORT="d", BATTERY="UP")
    keymap = _custom_keymap(action_keys=actions, arm_toggle_key="CTRL", shutdown_key="F12")
    bridge = AdaptiveRunnerBridge(keymap=keymap)

    assert bridge.consume_input("key_tap", key="UP", timestamp=1.0).action_id == "BATTERY"
    assert bridge.consume_input("key_tap", key="d", timestamp=2.0).action_id == "TELEPORT"
    assert _dispatch_key(keymap, "BATTERY") == "UP"
    roles = [bridge.consume_input("key_tap", key=key, timestamp=index).role
             for index, key in enumerate(("Control_L", "F12", "e"), start=3)]
    pointer = bridge.consume_input("mouse_move", x=1, y=2, timestamp=6.0)
    assert roles == ["arm_toggle", "shutdown", "noise"] and (pointer.role, pointer.action_id) == ("pointer", None)

def test_unmapped_key_fails_closed_and_virtual_key_fallback_is_supported():
    bridge = AdaptiveRunnerBridge()

    unmapped = bridge.consume_input("key_tap", key="F12", timestamp=1.0)
    via_vk = bridge.consume_input("key_tap", key="unknown", vk=0x0D, timestamp=2.0)

    assert (unmapped.role, unmapped.action_id) == ("unmapped", None)
    assert (via_vk.canonical_key, via_vk.vk, via_vk.role) == ("ENTER", 0x0D, "unmapped")

def test_supported_tk_symbols_canonicalize_through_the_bridge():
    bridge = AdaptiveRunnerBridge()
    representations = (("Return", "enter", "ENTER", "ENTER"),
                       ("Control_L", "ctrl", "CTRL", "CTRL"), ("Prior", "page_up", "PAGE_UP", "PAGE_UP"))
    for group_index, keys in enumerate(representations):
        resolved = [bridge.consume_input("key_tap", key=key, timestamp=20 + 4 * group_index + index) for index, key in enumerate(keys)]
        assert {item.canonical_key for item in resolved} == {keys[-1]} and len({(item.role, item.action_id, item.vk) for item in resolved}) == 1
    symbols = ("Escape", "Control", "Control_R", "Shift", "Shift_L", "Shift_R", "Alt", "Alt_L", "Alt_R", "BackSpace",
               "Delete", "Next", "Caps_Lock", "Pause", "space", "Tab", "Up", "Down",
               "Left", "Right", "F12", "z", "9")
    expected = ("ESC", "CTRL", "CTRL", "SHIFT", "SHIFT", "SHIFT", "ALT", "ALT", "ALT", "BACKSPACE", "DELETE", "PAGE_DOWN",
                "CAPS_LOCK", "PAUSE", "SPACE", "TAB", "UP", "DOWN", "LEFT", "RIGHT", "F12", "z", "9")
    results = [bridge.consume_input("key_tap", key=key, timestamp=32 + index) for index, key in enumerate(symbols)]
    assert tuple(result.canonical_key for result in results) == expected
    for timestamp, key in enumerate([f"F{i}" for i in range(1, 13)] + list("abcdefghijklmnopqrstuvwxyz0123456789"), start=32 + len(symbols)):
        assert bridge.consume_input("key_tap", key=key, timestamp=timestamp).canonical_key == key

def test_simulator_state_jsonl_and_external_feeder_roundtrip(tmp_path):
    path = tmp_path / "state.jsonl"
    simulator = Simulator(clock=lambda: 1.0)
    simulator.process_event("key_tap", key="d", timestamp=1.0)
    simulator.process_event("key_tap", key="F12", timestamp=2.0)
    simulator.process_event("mouse_move", dx=3, dy=4, timestamp=3.0)
    bridge = AdaptiveRunnerBridge(state_log_path=path).attach(simulator)
    rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]

    assert [row["timestamp"] for row in rows] == [1.0, 2.0, 3.0] and len(rows) == simulator.snapshot()["event_count"]
    assert [row["action_id"] for row in rows] == ["BATTERY", None, None]
    assert all(row["status"] == "VALID" and len(row["state"]) == 14 and all(math.isfinite(value) for value in row["state"]) for row in rows)
    assert rows[0]["task_reward"] == 1.0
    source = JsonlStateSource(path)
    assert source.read() == bridge.read()
    assert ExternalStateFeeder(source, clock=lambda: 3.0).read() == source.read()
    timing = AdaptiveRunnerBridge()
    timing.consume_input("key_down", key="d", timestamp=1.0)
    release = timing.consume_input("key_up", key="d", timestamp=1.25)
    assert (release.dwell, release.inter_event_interval) == (0.25, 0.25)

def test_customizer_roundtrip_rejects_conflicts_and_tests_working_binding(tmp_path):
    path = tmp_path / "keymap.json"
    session = KeymapCustomizerSession()
    session.set_action_key("TELEPORT", "F1")
    assert session.test_key_binding("F1").action_id == "TELEPORT"
    session.save(path)
    original_bytes = path.read_bytes()
    loaded = KeymapCustomizerSession()
    loaded.load(path)
    assert loaded.keymap == session.keymap == KeymapCustomizerSession(session.keymap).keymap
    with pytest.raises(ValueError):
        KeymapCustomizerSession(_custom_keymap(action_keys={**ACTION_KEYS, "SNACK": "d"}))
    session.set_control_hotkey("arm_toggle", "F2")
    session.set_noise_keys(("1", "3"))
    session.set_tracked_key(0, "F3")
    session.reset_default()
    assert session.keymap == default_keymap() and session.saved_keymap == loaded.keymap

    for change in (lambda: session.set_action_key("SNACK", "d"),
                   lambda: session.set_control_hotkey("arm_toggle", "x"),
                   lambda: session.set_tracked_key(1, "W"),
                   lambda: session.set_noise_keys(("4", "4"))):
        active = session.keymap
        with pytest.raises((ValueError, TypeError)):
            change()
        assert session.keymap == active
        assert path.read_bytes() == original_bytes
