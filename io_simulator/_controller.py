from __future__ import annotations

from collections import deque
from copy import deepcopy

from .core import Simulator


_MODIFIERS = ((0x1, "Shift"), (0x4, "Control"), (0x8, "Alt"), (0x40, "Meta"))
_BUTTONS = {1: "left", 2: "middle", 3: "right"}


class SandboxController:
    """Tk-independent event adapter and inspectable sandbox state."""

    def __init__(self, simulator=None, *, on_event=None, on_reset=None):
        if simulator is not None and not isinstance(simulator, Simulator):
            raise TypeError("simulator must be a Simulator")
        for name, callback in (("on_event", on_event), ("on_reset", on_reset)):
            if callback is not None and not callable(callback):
                raise TypeError(f"{name} must be callable")
        self.simulator = simulator or Simulator()
        self.on_event, self.on_reset = on_event, on_reset
        self._rows = deque(maxlen=1000)
        self.last_dwell_ms = None
        self.inter_event_interval_ms = None

    @staticmethod
    def _key_name(event):
        value = getattr(event, "keysym", getattr(event, "key", ""))
        return value.removesuffix("_L").removesuffix("_R") if isinstance(value, str) else value

    @staticmethod
    def _modifiers(event):
        state = getattr(event, "state", 0)
        return [name for mask, name in _MODIFIERS if isinstance(state, int) and state & mask]

    @staticmethod
    def _button_name(event):
        value = getattr(event, "num", getattr(event, "button", None))
        return _BUTTONS.get(value, f"button-{value}") if isinstance(value, int) else value

    def _record(self, record, *, source="physical", modifiers=()):
        self.inter_event_interval_ms = record.get("inter_event_interval")
        if self.inter_event_interval_ms is not None:
            self.inter_event_interval_ms *= 1000
        if "dwell" in record:
            self.last_dwell_ms = record["dwell"] * 1000
        label = record["type"].replace("_", " ")
        details = record.get("key", record.get("button", ""))
        if record["type"] == "mouse_move":
            details = f"pointer ({record['x']:g}, {record['y']:g})"
        if modifiers:
            details = "+".join(modifiers + ([str(details)] if details else []))
        parts = [f"{record['timestamp'] * 1000:.1f} ms", source, label, str(details)]
        if "dwell" in record:
            parts.append(f"dwell {record['dwell'] * 1000:g} ms")
        if "inter_event_interval" in record:
            parts.append(f"interval {record['inter_event_interval'] * 1000:g} ms")
        self._rows.append("  ".join(part for part in parts if part))
        if self.on_event is not None:
            self.on_event(deepcopy(record))
        return record

    def _process(self, kind, event, **payload):
        record = self.simulator.process_event(kind, **payload)
        return self._record(record, modifiers=self._modifiers(event))

    def handle_key_press(self, event):
        key = self._key_name(event)
        if key in self.held_keys:
            return None
        payload = {"key": key}
        if hasattr(event, "keycode"):
            payload["keycode"] = event.keycode
        return self._process("key_down", event, **payload)

    def handle_key_release(self, event):
        payload = {"key": self._key_name(event)}
        if hasattr(event, "keycode"):
            payload["keycode"] = event.keycode
        return self._process("key_up", event, **payload)

    def handle_motion(self, event):
        return self._process("mouse_move", event, x=event.x, y=event.y)

    def _handle_button(self, event, action):
        return self._process("mouse_button", event, button=self._button_name(event), action=action)

    def handle_button_press(self, event):
        return self._handle_button(event, "down")

    def handle_button_release(self, event):
        return self._handle_button(event, "up")

    def accept_external_event(self, record):
        return self._record(deepcopy(record), source="IPC")

    def reset(self):
        snapshot = self.simulator.reset()
        self._rows.clear()
        self.last_dwell_ms = self.inter_event_interval_ms = None
        if self.on_reset is not None:
            self.on_reset(deepcopy(snapshot))
        return snapshot

    @property
    def held_keys(self):
        return self.simulator.snapshot()["keys"]["held"]

    @property
    def held_buttons(self):
        return self.simulator.snapshot()["mouse"]["held_buttons"]

    @property
    def event_rows(self):
        return list(self._rows)

    def status_text(self):
        snapshot = self.simulator.snapshot()
        mouse = snapshot["mouse"]
        keys = ", ".join(snapshot["keys"]["held"]) or "none"
        buttons = ", ".join(mouse["held_buttons"]) or "none"
        dwell = "—" if self.last_dwell_ms is None else f"{self.last_dwell_ms:g} ms"
        interval = "—" if self.inter_event_interval_ms is None else f"{self.inter_event_interval_ms:g} ms"
        return (f"keys {keys}  |  buttons {buttons}  |  pointer ({mouse['x']:g}, {mouse['y']:g}) "
                f"/ (dx {mouse['dx']:g}, dy {mouse['dy']:g})  |  dwell {dwell}  |  interval {interval}")
