"""Persist bridge observations and feed deterministic input telemetry."""

import json
import math
from numbers import Real
from pathlib import Path


def finite_input(value, label):
    if isinstance(value, bool) or not isinstance(value, Real):
        raise ValueError(f"{label} must be finite")
    try:
        result = float(value)
    except (OverflowError, TypeError, ValueError) as exc:
        raise ValueError(f"{label} must be finite") from exc
    if not math.isfinite(result):
        raise ValueError(f"{label} must be finite")
    return result


def optional_finite(value, label):
    return None if value is None else finite_input(value, label)


def record_input_telemetry(telemetry, event_type, result, payload):
    key = result.canonical_key or result.key or ""
    if event_type in ("key_down", "key_tap"):
        telemetry.record("key_down", result.timestamp, key=key)
    if event_type in ("key_up", "key_tap"):
        telemetry.record("key_up", result.timestamp, key=key)
    if event_type.startswith("mouse_"):
        telemetry.record("pointer_move", result.timestamp, x=float(payload.get("x", 0)), y=float(payload.get("y", 0)))
    if result.role == "action" and event_type in ("key_down", "key_tap"):
        telemetry.record("action", result.timestamp, action_id=result.action_id, dwell=result.dwell or 0.0, interval=result.inter_event_interval or 0.0)


def append_state_row(path: Path, observation, result):
    row = {"timestamp": observation.timestamp, "state": observation.values, "task_reward": observation.task_reward,
           "action_id": result.action_id, "role": result.role, "key": result.key, "status": observation.status.value}
    with path.open("a", encoding="utf-8", newline="\n") as stream:
        stream.write(json.dumps(row, allow_nan=False) + "\n")
