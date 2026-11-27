"""Translate deterministic Layer 1 events into runner keys and state."""

from __future__ import annotations

import math
import time
from dataclasses import dataclass
from numbers import Real
from pathlib import Path
from typing import Mapping

from ._bridge_state import append_state_row, finite_input, optional_finite, record_input_telemetry
from ._key_resolution import canonicalize_key
from .adapters import InputTelemetryBuffer, TelemetryContextStateFeeder
from .config import KeymapConfig, default_keymap
from .environment import ObservationStatus, StateObservation

STATE_DIM = 14


@dataclass(frozen=True)
class KeyResolution:
    key: str | None
    canonical_key: str | None
    vk: int | None
    role: str
    action_id: str | None
    timestamp: float
    dwell: float | None
    inter_event_interval: float | None


class AdaptiveRunnerBridge:
    def __init__(self, keymap=None, state_log_path=None, max_age=2.0):
        if not isinstance(max_age, Real) or isinstance(max_age, bool) or not math.isfinite(max_age) or max_age <= 0:
            raise ValueError("max_age must be a positive finite number")
        self.keymap = default_keymap() if keymap is None else keymap
        if not isinstance(self.keymap, KeymapConfig):
            raise TypeError("keymap must be a KeymapConfig")
        self.state_log_path = None if state_log_path is None else Path(state_log_path)
        self._timestamp = self._previous_timestamp = None
        self._max_age = float(max_age)
        self._received_at = None
        self._held_since = {}
        self._task_reward = 0.0
        self._source = None
        self._source_cursor = 0
        self.telemetry = InputTelemetryBuffer()
        clock = lambda: self._timestamp if self._timestamp is not None else time.monotonic()
        self._feeder = TelemetryContextStateFeeder(self.telemetry, clock=clock, max_age=self._max_age)

    def attach(self, source):
        """Attach a simulator or iterable of event records and consume its history."""
        if not hasattr(source, "events") and hasattr(source, "simulator"):
            source = source.simulator
        self._source, self._source_cursor = source, 0
        self.sync()
        return self

    def sync(self) -> list[KeyResolution]:
        records = self._source.events() if hasattr(self._source, "events") else self._source
        if records is None:
            return []
        if isinstance(records, Mapping):
            records = (records,)
        results = [self.consume_event(record) for record in list(records)[self._source_cursor:]]
        self._source_cursor += len(results)
        return results

    def consume_event(self, record: Mapping[str, object], *, suppress_action: bool = False) -> KeyResolution:
        if not isinstance(record, Mapping):
            raise TypeError("event record must be a mapping")
        event_type = record.get("type", record.get("event"))
        if not isinstance(event_type, str):
            raise ValueError("event record must include a type")
        payload = dict(record)
        payload.pop("type", None)
        payload.pop("event", None)
        return self.consume_input(event_type, suppress_action=suppress_action, **payload)

    def consume_input(self, event_type: str, *, suppress_action: bool = False, **payload: object) -> KeyResolution:
        if not isinstance(suppress_action, bool):
            raise TypeError("suppress_action must be a boolean")
        allowed = ("key_down", "key_up", "key_tap", "mouse_move", "mouse_button")
        if event_type not in allowed:
            raise ValueError(f"unsupported input event: {event_type!r}")
        timestamp = finite_input(payload.pop("timestamp", time.monotonic()), "timestamp")
        if timestamp < 0 or (self._previous_timestamp is not None and timestamp < self._previous_timestamp):
            raise ValueError("timestamps must be non-negative and monotonic")
        interval = optional_finite(payload.get("inter_event_interval"), "inter_event_interval")
        dwell = optional_finite(payload.get("dwell"), "dwell")
        if (interval is not None and interval < 0) or (dwell is not None and dwell < 0):
            raise ValueError("dwell and inter-event interval must be non-negative")
        display_key, canonical, vk = canonicalize_key(payload.get("key", payload.get("keysym")), payload.get("vk"))
        interval = timestamp - self._previous_timestamp if interval is None and self._previous_timestamp is not None else interval
        held_key = vk if vk is not None else display_key
        if event_type == "key_up" and dwell is None and held_key in self._held_since:
            dwell = timestamp - self._held_since[held_key]
        role, action = self._classify(vk, event_type, suppress_action)
        result = KeyResolution(display_key, canonical, vk, role, action, timestamp, dwell, interval)
        record_input_telemetry(self.telemetry, event_type, result, payload)
        self._timestamp = self._previous_timestamp = timestamp
        self._received_at = time.monotonic()
        if event_type == "key_down" and held_key is not None:
            self._held_since.setdefault(held_key, timestamp)
        elif event_type == "key_up":
            self._held_since.pop(held_key, None)
        self._task_reward = 1.0 if role == "action" and event_type in ("key_down", "key_tap") else 0.0
        if self.state_log_path is not None:
            append_state_row(self.state_log_path, self.read(), result)
        return result

    def _classify(self, vk, event_type, suppress_action=False):
        if event_type.startswith("mouse_"):
            return "pointer", None
        if suppress_action:
            return "capture", None
        if vk == self.keymap.arm_toggle_vk:
            return "arm_toggle", None
        if vk == self.keymap.shutdown_vk:
            return "shutdown", None
        action = next((name for name, code in self.keymap.action_vks.items() if code == vk), None)
        if action is not None:
            return "action", action
        if vk in self.keymap.noise_vks:
            return "noise", None
        return "unmapped", None

    def read(self) -> StateObservation:
        observation = self._feeder.read()
        if observation.status is not ObservationStatus.VALID:
            return observation
        age = time.monotonic() - self._received_at
        if age > self._max_age:
            return StateObservation(None, observation.timestamp + age, ObservationStatus.STALE, detail="bridge input is stale")
        return StateObservation(observation.values, observation.timestamp, observation.status, self._task_reward)
