"""Test-only clock, authority protocol, observations, and side-effect fakes."""

from __future__ import annotations

from dataclasses import dataclass
from enum import Enum, auto
from typing import Callable


class AuthorityState(Enum):
    DISARMED = auto()
    ARMED = auto()
    HUMAN_TAKEOVER_DEBOUNCE = auto()
    HANDOFF_COOLDOWN = auto()
    SHUTDOWN_CHECKPOINT = auto()


class MockClock:
    def __init__(self, now: float = 0.0) -> None:
        self.now = now

    def monotonic(self) -> float:
        return self.now

    def advance(self, seconds: float) -> None:
        if seconds < 0:
            raise ValueError("clock cannot move backwards")
        self.now += seconds


class RecordingKeyboard:
    """Captures abstract action requests without using an OS input device."""

    def __init__(self) -> None:
        self.actions: list[object] = []

    def tap(self, key: object) -> None:
        self.actions.append(key)


class MockTkScheduler:
    """Records Tk-style scheduling calls without constructing a Tk instance."""

    def __init__(self) -> None:
        self.scheduled: list[tuple[int, Callable[[], object]]] = []

    def after(self, delay_ms: int, callback: Callable[[], object]) -> None:
        self.scheduled.append((delay_ms, callback))


@dataclass(frozen=True)
class MockObservation:
    state: tuple[float, ...]
    time_series: tuple[tuple[float, ...], ...]

    def validate(self) -> None:
        if len(self.state) != 14:
            raise ValueError("state must contain 14 values")
        if len(self.time_series) != 20:
            raise ValueError("time series must contain 20 samples")
        if any(len(sample) != 17 for sample in self.time_series):
            raise ValueError("each time-series sample must contain 17 values")


class ControlAuthority:
    """Deterministic specification harness for the Phase 01 authority protocol."""

    def __init__(self, clock: MockClock, checkpoint: Callable[[], object]) -> None:
        self.clock = clock
        self.checkpoint = checkpoint
        self.state = AuthorityState.DISARMED
        self.deadline: float | None = None
        self.dispatches: list[object] = []
        self.checkpoint_count = 0

    @property
    def active(self) -> bool:
        return self.state is AuthorityState.ARMED

    def arm(self) -> bool:
        if self.state is not AuthorityState.DISARMED:
            return False
        self.state = AuthorityState.ARMED
        return True

    def human_input(self) -> None:
        if self.state is AuthorityState.ARMED:
            self.state = AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
            self.deadline = self.clock.monotonic() + 4.0
        elif self.state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE:
            self.deadline = self.clock.monotonic() + 4.0
        elif self.state is AuthorityState.HANDOFF_COOLDOWN:
            self.state = AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
            self.deadline = self.clock.monotonic() + 4.0

    def advance_timers(self) -> None:
        while self.deadline is not None and self.clock.monotonic() >= self.deadline:
            if self.state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE:
                self.state = AuthorityState.HANDOFF_COOLDOWN
                self.deadline += 0.5
            elif self.state is AuthorityState.HANDOFF_COOLDOWN:
                self.state = AuthorityState.ARMED
                self.deadline = None
            else:
                self.deadline = None

    def dispatch(self, action: object, keyboard: RecordingKeyboard) -> bool:
        if not self.active:
            return False
        keyboard.tap(action)
        self.dispatches.append(action)
        return True

    def shutdown(self) -> None:
        if self.state is AuthorityState.SHUTDOWN_CHECKPOINT:
            return
        self.state = AuthorityState.SHUTDOWN_CHECKPOINT
        self.deadline = None
        self.checkpoint()
        self.checkpoint_count += 1
