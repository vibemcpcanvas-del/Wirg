"""Extensible Python adapter for `maple-telemetry` v1 state-transition batches."""

from __future__ import annotations

import json
import math
from dataclasses import dataclass, field
from typing import Any, Mapping


@dataclass(frozen=True)
class HubTelemetryFrame:
    """Dimensionless container preserving arbitrary named signals, labels, and events."""
    sequence: int
    tick: int
    signals: dict[str, float] = field(default_factory=dict)
    state_labels: dict[str, str] = field(default_factory=dict)
    events: tuple[dict[str, Any], ...] = ()
    extra: dict[str, Any] = field(default_factory=dict)


def decode_maple_telemetry_v1(raw: Mapping[str, Any] | str) -> HubTelemetryFrame:
    """Parse a `maple-telemetry` v1 Info+Event payload without fixed-dimension truncation."""
    data = json.loads(raw) if isinstance(raw, str) else raw
    if not isinstance(data, Mapping):
        raise ValueError("telemetry batch must be a mapping")
    info = data.get("info")
    if not isinstance(info, Mapping) or int(info.get("schema_version", -1)) != 1:
        raise ValueError("invalid or unsupported info.schema_version")

    player = info["player"]
    px, py = float(player["x"]), float(player["y"])
    if not (math.isfinite(px) and math.isfinite(py)):
        raise ValueError("non-finite player position")

    hp, max_hp = max(0, int(player["hp"])), max(1, int(player["max_hp"]))
    mp, max_mp = max(0, int(player["mp"])), max(1, int(player["max_mp"]))

    signals: dict[str, float] = {
        "player.x": px,
        "player.y": py,
        "player.hp": float(hp),
        "player.max_hp": float(max_hp),
        "player.hp_ratio": min(1.0, hp / max_hp),
        "player.mp": float(mp),
        "player.max_mp": float(max_mp),
        "player.mp_ratio": min(1.0, mp / max_mp),
    }

    for skill, cd in dict(info.get("cooldowns", {})).items():
        signals[f"cooldown.{skill}"] = float(int(cd))

    mobs = list(info.get("mobs", ()))
    alive = sum(1 for m in mobs if int(m.get("hp", 0)) > 0 and str(m.get("state", "")).lower() != "dead")
    signals["mob.total_count"] = float(len(mobs))
    signals["mob.alive_count"] = float(alive)

    for mob in mobs:
        eid = mob["entity_id"]
        mx, my = float(mob["x"]), float(mob["y"])
        if not (math.isfinite(mx) and math.isfinite(my)):
            raise ValueError(f"non-finite mob position for {eid}")
        signals[f"mob.{eid}.x"] = mx
        signals[f"mob.{eid}.y"] = my
        signals[f"mob.{eid}.hp"] = float(int(mob["hp"]))
        for attr, val in dict(mob.get("attributes", {})).items():
            fval = float(val)
            if not math.isfinite(fval):
                raise ValueError(f"non-finite mob attribute {attr}")
            signals[f"mob.{eid}.{attr}"] = fval

    events = []
    for rec in data.get("events", ()):
        if int(rec.get("schema_version", -1)) != 1:
            raise ValueError("unsupported event schema_version")
        ev = dict(rec.get("event", {}))
        events.append(ev)
        kind = str(ev.get("type", ""))
        if kind:
            signals[f"event.{kind}"] = signals.get(f"event.{kind}", 0.0) + 1.0

    known_info_keys = {"schema_version", "frame", "player", "cooldowns", "mobs"}
    extra = {k: v for k, v in info.items() if k not in known_info_keys}
    frame = info.get("frame", {})
    return HubTelemetryFrame(
        sequence=int(frame.get("sequence", 0)),
        tick=int(frame.get("tick", 0)),
        signals=signals,
        state_labels={"player.state": str(player.get("state", "unknown"))},
        events=tuple(events),
        extra=extra,
    )
