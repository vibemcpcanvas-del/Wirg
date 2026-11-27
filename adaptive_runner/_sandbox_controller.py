"""Headless controller joining simulator events to the adaptive-runner bridge."""

from pathlib import Path

from io_simulator import Simulator

from .keymap_customizer import KeymapCustomizerSession
from .simulator_bridge import AdaptiveRunnerBridge, KeyResolution


class SandboxStudioController:
    def __init__(self, keymap=None, *, simulator=None, state_output=None):
        self.simulator = Simulator() if simulator is None else simulator
        if not isinstance(self.simulator, Simulator):
            raise TypeError("simulator must be a Simulator")
        self.session = KeymapCustomizerSession(keymap)
        self.state_output = None if state_output is None else Path(state_output)
        if self.state_output is not None:
            self.state_output.parent.mkdir(parents=True, exist_ok=True)
        self.bridge = self._make_bridge()
        self._jsonl_count = self._existing_rows()
        self._capture_target = None
        self._last_resolution = None
        self._last_reward = 0.0
        self._validation = ("Ready. Focus the target area and press a key.", "info")

    @property
    def keymap(self):
        return self.session.keymap

    @property
    def rows(self):
        bindings = [(name, key, "action") for name, key in self.keymap.action_keys.items()]
        bindings.extend((("arm_toggle", self.keymap.arm_toggle_key, "control"),
                         ("shutdown", self.keymap.shutdown_key, "control")))
        return tuple({"field": name, "key": key, "kind": kind} for name, key, kind in bindings)

    @property
    def summary(self):
        result = self._last_resolution
        return {
            "input_key": None if result is None else result.key,
            "canonical_key": None if result is None else result.canonical_key,
            "role": "waiting" if result is None else result.role,
            "action": None if result is None else result.action_id,
            "dwell_ms": self._milliseconds(None if result is None else result.dwell),
            "interval_ms": self._milliseconds(None if result is None else result.inter_event_interval),
            "reward": self._last_reward,
            "active_hotkeys": f"Arm: {self.keymap.arm_toggle_key}  |  Shutdown: {self.keymap.shutdown_key}",
            "jsonl_count": self._jsonl_count,
            "validation_message": self._validation[0],
            "validation_level": self._validation[1],
            "capture_target": self._capture_target,
        }

    def begin_capture(self, target_field):
        field = self._field_name(target_field)
        self._capture_target = field
        self._set_validation(f"Press a key to bind {field}.", "info")
        return field

    def cancel_capture(self):
        self._capture_target = None
        self._set_validation("Key capture cancelled.", "info")

    def handle_event(self, record):
        capture = self._capture_target if record.get("type", record.get("event")) in ("key_down", "key_tap") else None
        if capture is not None:
            self._capture_target = None
            self.apply_binding(capture, record.get("key"))
        result = self.bridge.consume_event(record, suppress_action=capture is not None)
        self._last_resolution = result
        observation = self.bridge.read()
        self._last_reward = 0.0 if capture is not None else float(observation.task_reward or 0.0)
        if self.state_output is not None:
            self._jsonl_count += 1
        return result

    def apply_binding(self, target_field, raw_key):
        try:
            field = self._field_name(target_field)
            if field in self.keymap.action_keys:
                self.session.set_action_key(field, raw_key)
            else:
                self.session.set_control_hotkey(field, raw_key)
        except (TypeError, ValueError, IndexError) as exc:
            message = str(exc)
            if "unique" in message.casefold() or "conflict" in message.casefold():
                message = "Key conflict. Choose a key unused by the other bindings."
            self._set_validation(message, "error")
            return None
        self.bridge.keymap = self.keymap
        self._set_validation(f"{field} is now bound to {self._binding(field)}.", "success")
        return self.keymap

    def reset_default(self):
        self.session.reset_default()
        self.bridge.keymap = self.keymap
        self._capture_target = None
        self._set_validation("Default keymap restored.", "success")
        return self.keymap

    def load_keymap(self, path):
        try:
            loaded = self.session.load(path)
        except (OSError, TypeError, ValueError) as exc:
            self._set_validation(str(exc), "error")
            return None
        self.bridge.keymap = loaded
        self._set_validation(f"Loaded keymap from {path}.", "success")
        return loaded

    def save_keymap(self, path):
        try:
            saved = self.session.save(path)
        except (OSError, TypeError, ValueError) as exc:
            self._set_validation(str(exc), "error")
            return None
        self._set_validation(f"Saved keymap to {saved}.", "success")
        return saved

    def test_key(self, raw_key):
        try:
            result = self.session.test_key_binding(raw_key)
        except (TypeError, ValueError) as exc:
            self._set_validation(str(exc), "error")
            return None
        self._last_resolution = result
        self._last_reward = float(result.role == "action")
        target = result.action_id or result.role
        self._set_validation(f"{result.key} resolves to {target}.", "success")
        return result

    def reset_events(self):
        self.simulator.reset()
        self.handle_reset()

    def handle_reset(self, _snapshot=None):
        if self.state_output is not None:
            self.state_output.write_text("", encoding="utf-8")
        self._jsonl_count = 0
        self.bridge = self._make_bridge()
        self._last_resolution, self._last_reward = None, 0.0
        self._set_validation("Event log reset.", "success")

    def _make_bridge(self):
        return AdaptiveRunnerBridge(keymap=self.session.keymap, state_log_path=self.state_output)

    def _existing_rows(self):
        if self.state_output is None or not self.state_output.exists():
            return 0
        return sum(bool(line.strip()) for line in self.state_output.read_text(encoding="utf-8").splitlines())

    def _field_name(self, field):
        if not isinstance(field, str):
            raise TypeError("binding field must be a string")
        name = field.strip()
        name = name.upper() if name.casefold() not in ("arm_toggle", "shutdown") else name.casefold()
        if name not in self.keymap.action_keys and name not in ("arm_toggle", "shutdown"):
            raise ValueError(f"unsupported binding field: {field!r}")
        return name

    def _binding(self, field):
        return self.keymap.action_keys[field] if field in self.keymap.action_keys else getattr(self.keymap, f"{field}_key")

    def _set_validation(self, message, level):
        self._validation = (message, level)

    @staticmethod
    def _milliseconds(seconds):
        return None if seconds is None else round(seconds * 1000, 3)
