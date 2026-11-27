"""Synchronized authority typestates and scoped authorization tokens."""

from __future__ import annotations

import threading
import time
from contextlib import contextmanager
from enum import Enum, auto
from typing import Callable, Iterator

from .config import HANDOFF_COOLDOWN_SECONDS, TAKEOVER_DEBOUNCE_SECONDS


class AuthorityState(Enum):
    DISARMED = auto()
    ARMED = auto()
    HUMAN_TAKEOVER_DEBOUNCE = auto()
    HANDOFF_COOLDOWN = auto()
    SHUTDOWN_CHECKPOINT = auto()


class InvalidTransition(RuntimeError):
    """Raised when an authority operation is invalid for the current state."""


class ArmedStep:
    """Short-lived permission usable only by its creating thread and step."""

    def __init__(self, authority: ControlAuthority) -> None:
        self._authority = authority
        self._owner = threading.get_ident()
        self._generation = authority.generation
        self._valid = True

    def assert_current(self) -> None:
        if not self._valid or self._owner != threading.get_ident():
            raise PermissionError("armed-step authorization is no longer current")
        if not self._authority._is_armed_by_current_step(self._owner, self._generation):
            raise PermissionError("operation requires current Armed authority")

    def _invalidate(self) -> None:
        self._valid = False


class ControlAuthority:
    """Owns authority state and serializes state changes with authorized work.

    Sensor locks are released before callbacks request authority changes.
    Authorization checks hold the lock only while validating a generation.
    Learning, controller calls, and waits run without the authority lock.
    """

    def __init__(self, clock: Callable[[], float] = time.monotonic) -> None:
        self._lock = threading.RLock()
        self._clock = clock
        self._state = AuthorityState.DISARMED
        self._deadline: float | None = None
        self._step_owner: int | None = None
        self._generation = 0

    @property
    def state(self) -> AuthorityState:
        with self._lock:
            return self._state

    @property
    def active(self) -> bool:
        return self.state is AuthorityState.ARMED

    @property
    def generation(self) -> int:
        with self._lock:
            return self._generation

    @property
    def deadline(self) -> float | None:
        with self._lock:
            return self._deadline

    def arm(self) -> None:
        with self._lock:
            if self._state is AuthorityState.SHUTDOWN_CHECKPOINT:
                raise InvalidTransition("shutdown is terminal")
            if self._state is not AuthorityState.DISARMED:
                self._state = AuthorityState.DISARMED
                self._deadline = None
                self._generation += 1
                raise InvalidTransition("only Disarmed authority can be armed")
            self._state = AuthorityState.ARMED
            self._generation += 1

    def disarm(self) -> None:
        with self._lock:
            if self._state is AuthorityState.SHUTDOWN_CHECKPOINT:
                raise InvalidTransition("shutdown is terminal")
            if self._state is not AuthorityState.ARMED:
                self._state = AuthorityState.DISARMED
                self._deadline = None
                self._generation += 1
                raise InvalidTransition("only Armed authority can be manually disarmed")
            self._state = AuthorityState.DISARMED
            self._deadline = None
            self._generation += 1

    def toggle_arm(self) -> AuthorityState:
        """Atomically toggle manual arming while respecting takeover timers."""
        with self._lock:
            if self._state is AuthorityState.DISARMED:
                self._state = AuthorityState.ARMED
                self._generation += 1
            elif self._state is AuthorityState.ARMED:
                self._state = AuthorityState.DISARMED
                self._deadline = None
                self._generation += 1
            return self._state

    def human_input(self, now: float | None = None) -> bool:
        event_time = self._clock() if now is None else now
        with self._lock:
            if self._state is AuthorityState.ARMED:
                self._state = AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
                self._deadline = event_time + TAKEOVER_DEBOUNCE_SECONDS
                self._generation += 1
                return True
            if self._state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE:
                self._deadline = event_time + TAKEOVER_DEBOUNCE_SECONDS
            elif self._state is AuthorityState.HANDOFF_COOLDOWN:
                self._state = AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
                self._deadline = event_time + TAKEOVER_DEBOUNCE_SECONDS
                self._generation += 1
            return False

    def advance(self, now: float | None = None) -> AuthorityState:
        current_time = self._clock() if now is None else now
        with self._lock:
            if self._deadline is not None and current_time >= self._deadline:
                if self._state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE:
                    self._state = AuthorityState.HANDOFF_COOLDOWN
                    self._deadline = current_time + HANDOFF_COOLDOWN_SECONDS
                    self._generation += 1
                elif self._state is AuthorityState.HANDOFF_COOLDOWN:
                    self._state = AuthorityState.ARMED
                    self._deadline = None
                    self._generation += 1
                else:
                    self._deadline = None
            return self._state

    def fail_closed(self) -> None:
        with self._lock:
            if self._state is not AuthorityState.SHUTDOWN_CHECKPOINT:
                self._state = AuthorityState.DISARMED
                self._deadline = None
                self._generation += 1

    def shutdown(self, save_checkpoint: Callable[[], object]) -> bool:
        with self._lock:
            if self._state is AuthorityState.SHUTDOWN_CHECKPOINT:
                return False
            self._state = AuthorityState.SHUTDOWN_CHECKPOINT
            self._deadline = None
            self._generation += 1
        save_checkpoint()
        return True

    @contextmanager
    def authorized_step(self) -> Iterator[ArmedStep | None]:
        with self._lock:
            if self._state is not AuthorityState.ARMED:
                token = None
                owner = None
            else:
                owner = threading.get_ident()
                if self._step_owner is not None:
                    raise RuntimeError("nested or concurrent authorized steps are not allowed")
                self._step_owner = owner
                token = ArmedStep(self)
        try:
            yield token
        finally:
            if token is not None and owner is not None:
                token._invalidate()
                with self._lock:
                    if self._step_owner == owner:
                        self._step_owner = None

    def _is_armed_by_current_step(self, owner: int, generation: int) -> bool:
        with self._lock:
            return (
                self._state is AuthorityState.ARMED
                and self._step_owner == owner
                and self._generation == generation
            )
