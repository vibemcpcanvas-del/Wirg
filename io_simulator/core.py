from __future__ import annotations

import time
import threading
from collections import deque
from copy import deepcopy
from ._validation import finite_number, nonempty_name


class Simulator:
    def __init__(self, clock=None, max_events=1000, allow_non_monotonic=False):
        if isinstance(max_events, bool) or not isinstance(max_events, int) or max_events < 1:
            raise ValueError("max_events must be a positive integer")
        if not isinstance(allow_non_monotonic, bool):
            raise TypeError("allow_non_monotonic must be a boolean")
        if clock is not None and not callable(clock):
            raise TypeError("clock must be callable")
        self._lock = threading.RLock()
        self._clock = time.monotonic if clock is None else clock
        self._max_events = max_events
        self._allow_non_monotonic = allow_non_monotonic
        self.reset()

    def reset(self):
        with self._lock:
            self._held_keys, self._buttons = {}, {}
            self._key_presses, self._key_releases = {}, {}
            self._button_presses, self._button_releases = {}, {}
            self._last_dwell = {}
            self._x = self._y = self._dx = self._dy = 0.0
            self._last_timestamp = self._interval = None
            self._event_count = 0
            self._log = deque(maxlen=self._max_events)
            return self.snapshot()

    def process_event(self, event_type, *, timestamp=None, **data):
        with self._lock:
            allowed = {"key_down", "key_up", "key_tap", "mouse_move", "mouse_button"}
            if not isinstance(event_type, str) or event_type not in allowed:
                raise ValueError(f"unknown event type: {event_type!r}")
            stamp = finite_number(self._clock() if timestamp is None else timestamp, "timestamp")
            if stamp < 0:
                raise ValueError("timestamp must be non-negative")
            if not self._allow_non_monotonic and self._last_timestamp is not None and stamp < self._last_timestamp:
                raise ValueError("timestamps must be monotonic")
            interval = None if self._last_timestamp is None else stamp - self._last_timestamp
            record = {"type": event_type, "timestamp": stamp}
            if event_type.startswith("key_"):
                self._key_event(event_type, data, record)
            elif event_type == "mouse_move":
                self._move_event(data, record)
            else:
                self._button_event(data, record)
            if interval is not None:
                record["inter_event_interval"] = interval
            self._last_timestamp, self._interval = stamp, interval
            self._event_count += 1
            self._log.append(deepcopy(record))
            return deepcopy(record)

    def _key_event(self, event_type, data, record):
        if set(data) - {"key", "vk", "keycode"}:
            raise ValueError("unexpected keyboard event fields")
        key = nonempty_name(data.get("key"), "key")
        for field in ("vk", "keycode"):
            if field in data and data[field] is not None and (isinstance(data[field], bool) or not isinstance(data[field], (int, str))):
                raise TypeError(f"{field} must be an integer or string")
        record.update({field: data[field] for field in ("vk", "keycode") if field in data})
        record["key"] = key
        if event_type == "key_tap" and key in self._held_keys:
            raise ValueError("cannot tap a held key")
        if event_type in ("key_down", "key_tap") and key not in self._held_keys:
            self._held_keys[key] = record["timestamp"]
            self._key_presses[key] = self._key_presses.get(key, 0) + 1
        if event_type in ("key_up", "key_tap"):
            self._key_releases[key] = self._key_releases.get(key, 0) + 1
            if key in self._held_keys:
                dwell = record["timestamp"] - self._held_keys.pop(key)
                self._last_dwell[key] = dwell
                record["dwell"] = dwell

    def _move_event(self, data, record):
        if set(data) - {"dx", "dy", "x", "y"} or not data:
            raise ValueError("mouse_move requires dx/dy or x/y")
        if ("x" in data or "y" in data) and ("dx" in data or "dy" in data):
            raise ValueError("mouse_move cannot mix coordinates and deltas")
        if "x" in data or "y" in data:
            x = finite_number(data.get("x", self._x), "x")
            y = finite_number(data.get("y", self._y), "y")
            dx, dy = finite_number(x - self._x, "dx"), finite_number(y - self._y, "dy")
        else:
            dx, dy = finite_number(data.get("dx", 0), "dx"), finite_number(data.get("dy", 0), "dy")
            x, y = finite_number(self._x + dx, "x"), finite_number(self._y + dy, "y")
        total_dx = finite_number(self._dx + dx, "cumulative dx")
        total_dy = finite_number(self._dy + dy, "cumulative dy")
        self._x, self._y = x, y
        self._dx, self._dy = total_dx, total_dy
        record.update({"x": x, "y": y, "dx": dx, "dy": dy})

    def _button_event(self, data, record):
        if set(data) != {"button", "action"}:
            raise ValueError("mouse_button requires button and action")
        button = nonempty_name(data["button"], "button")
        action = data["action"]
        if action not in ("down", "up", "click"):
            raise ValueError("mouse button action must be down, up, or click")
        if action == "click" and button in self._buttons:
            raise ValueError("cannot click a held button")
        if action in ("down", "click") and button not in self._buttons:
            self._buttons[button] = record["timestamp"]
            self._button_presses[button] = self._button_presses.get(button, 0) + 1
        if action in ("up", "click"):
            self._button_releases[button] = self._button_releases.get(button, 0) + 1
            self._buttons.pop(button, None)
        record.update({"button": button, "action": action})

    def snapshot(self):
        with self._lock:
            ordered = lambda values: dict(sorted(values.items()))
            return {"keys": {"held": sorted(self._held_keys), "press_starts": ordered(self._held_keys),
                              "last_dwell": ordered(self._last_dwell), "press_count": ordered(self._key_presses),
                              "release_count": ordered(self._key_releases)},
                    "mouse": {"held_buttons": sorted(self._buttons), "x": self._x, "y": self._y,
                              "dx": self._dx, "dy": self._dy, "press_count": ordered(self._button_presses),
                              "release_count": ordered(self._button_releases)},
                    "last_timestamp": self._last_timestamp, "inter_event_interval": self._interval,
                    "event_count": self._event_count, "retained_events": len(self._log)}

    def events(self):
        with self._lock:
            return deepcopy(list(self._log))
