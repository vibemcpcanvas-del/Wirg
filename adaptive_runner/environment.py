"""Thread-safe environment state with no device, UI, or timing side effects."""

from __future__ import annotations

import math
import threading
from dataclasses import dataclass, field
from enum import Enum
from numbers import Real
from typing import Iterable

from .config import ACTION_INTERVAL_SECONDS, ACTIONS, HANDOFF_COOLDOWN_SECONDS, STATE_DIM


def validate_state_values(values: Iterable[object]) -> tuple[float, ...]:
    """Return exactly 14 finite real values or reject the whole input."""
    try:
        raw_values = tuple(values)
    except TypeError as exc:
        raise ValueError("state must be an iterable of 14 finite numeric values") from exc
    if len(raw_values) != STATE_DIM:
        raise ValueError(f"state must contain exactly {STATE_DIM} values")

    validated: list[float] = []
    for value in raw_values:
        if isinstance(value, bool) or not isinstance(value, Real):
            raise ValueError("state values must be finite real numbers")
        try:
            numeric_value = float(value)
        except (OverflowError, TypeError, ValueError) as exc:
            raise ValueError("state values must be finite real numbers") from exc
        if not math.isfinite(numeric_value):
            raise ValueError("state values must be finite real numbers")
        validated.append(numeric_value)
    return tuple(validated)


class ObservationStatus(str, Enum):
    VALID = "VALID"
    MISSING = "MISSING"
    STALE = "STALE"
    INVALID = "INVALID"


@dataclass(frozen=True)
class StateObservation:
    values: tuple[float, ...] | None
    timestamp: float
    status: ObservationStatus
    task_reward: float | None = None
    detail: str = ""

    @classmethod
    def missing(cls, timestamp: float, detail: str = "state source is missing") -> StateObservation:
        return cls(None, timestamp, ObservationStatus.MISSING, detail=detail)


@dataclass
class RunnerGameState:
    raw_vec_buffer: tuple[float, ...] = field(default_factory=lambda: (0.0,) * STATE_DIM)
    score: float = 0.0
    risk_score: float = 0.0
    post_delay_until: float = 0.0
    last_reason: str = "idle"
    last_tick_time: float = 0.0

    @property
    def value(self) -> float:
        return self.score - 0.5 * self.risk_score


class GameEnv:
    """Environment mutations are atomic under ``lock`` and never sleep.

    Lock discipline: callers may enter the authority lock before calling this
    object. Environment methods never call adapters, presentation, or authority.
    No caller holds ``lock`` while waiting, sleeping, or dispatching an action.
    """

    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.state = RunnerGameState()

    def reset(self) -> None:
        with self.lock:
            self.state = RunnerGameState()

    def update_raw_state(self, raw_14d_array: Iterable[object]) -> None:
        validated = validate_state_values(raw_14d_array)
        with self.lock:
            self.state.raw_vec_buffer = validated

    def get_state_values(self) -> tuple[float, ...]:
        with self.lock:
            return self.state.raw_vec_buffer

    def tick(self, now: float) -> float:
        with self.lock:
            self.state.last_tick_time = now
            return self.state.value

    def apply_human_intervention(self) -> None:
        with self.lock:
            self.state.last_reason = "Human input observed. Authority revoked for handoff"

    def sync_after_human(self, now: float, cooldown_until: float | None = None) -> None:
        with self.lock:
            self.state.post_delay_until = (
                now + HANDOFF_COOLDOWN_SECONDS if cooldown_until is None else cooldown_until
            )
            self.state.last_tick_time = now
            self.state.last_reason = "Hand-off: AI Control Resumed"

    def action_ready(self, now: float) -> bool:
        with self.lock:
            return self.state.post_delay_until <= now

    def record_action(self, action_name: str, now: float, inter_action_delay: float | None = None) -> None:
        if action_name not in ACTIONS:
            raise ValueError(f"unknown action: {action_name}")
        delay = ACTION_INTERVAL_SECONDS if inter_action_delay is None else inter_action_delay
        if not math.isfinite(delay) or not 0.0 <= delay <= 30.0:
            raise ValueError("inter-action delay must be finite and between 0 and 30 seconds")
        with self.lock:
            self.state.post_delay_until = now + delay
            self.state.last_reason = f"Act: {action_name}"

    def value(self) -> float:
        with self.lock:
            return self.state.value

    def snapshot(self) -> RunnerGameState:
        with self.lock:
            return RunnerGameState(
                raw_vec_buffer=self.state.raw_vec_buffer,
                score=self.state.score,
                risk_score=self.state.risk_score,
                post_delay_until=self.state.post_delay_until,
                last_reason=self.state.last_reason,
                last_tick_time=self.state.last_tick_time,
            )
