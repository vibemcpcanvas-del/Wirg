"""Capability-based state, observation, controller, and simulation adapters."""

from __future__ import annotations

import math
import json
import platform
import random
import threading
import time
from collections import Counter, deque
from contextlib import contextmanager
from dataclasses import dataclass
from numbers import Real
from pathlib import Path
from typing import Callable, Iterator, Protocol, Sequence

from .authority import ArmedStep
from .config import (
    ACTIONS,
    KeymapConfig,
    default_keymap,
    key_chord_parts,
    key_to_pynput_name,
    key_to_vk,
    normalize_key_name,
    normalize_virtual_key,
)
from .environment import GameEnv, ObservationStatus, StateObservation, validate_state_values


class StateFeeder(Protocol):
    def read(self) -> StateObservation | Sequence[object]: ...


class SensorAdapter(Protocol):
    def start(self, callbacks: "SensorCallbacks", simulation: "SimulationGate") -> None: ...
    def sample(self) -> Sequence[object]: ...
    def stop(self) -> None: ...


class ControllerAdapter(Protocol):
    def dispatch(
        self,
        action: "KinematicAction | str",
        authorization: ArmedStep,
        attribution_marker: int | None = None,
    ) -> None: ...


class MetadataSensor(Protocol):
    def read(self) -> tuple[float, float]: ...


class EnvironmentStateFeeder:
    def __init__(self, environment: GameEnv, clock: Callable[[], float] = time.monotonic) -> None:
        self._environment = environment
        self._clock = clock

    def read(self) -> StateObservation:
        return StateObservation(
            self._environment.get_state_values(), self._clock(), ObservationStatus.VALID
        )


@dataclass(frozen=True)
class SensorCallbacks:
    on_human_input: Callable[[], object]
    on_arm_toggle: Callable[[], object]
    on_shutdown: Callable[[], object]


class SimulationGate:
    """Compatibility gate for legacy injected listeners."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._suppressing = False

    def is_suppressing(self) -> bool:
        with self._lock:
            return self._suppressing

    @contextmanager
    def suppressing(self) -> Iterator[None]:
        with self._lock:
            if self._suppressing:
                raise RuntimeError("simulation suppression is already active")
            self._suppressing = True
        try:
            yield
        finally:
            with self._lock:
                self._suppressing = False


@dataclass(frozen=True)
class KinematicAction:
    action_id: str
    kind: str
    dwell_duration: float
    inter_action_delay: float
    pointer_delta: tuple[int, int] = (0, 0)
    key: str | None = None

    def __post_init__(self) -> None:
        if not self.action_id:
            raise ValueError("action id must not be empty")
        if self.kind not in {"key", "pointer", "wait"}:
            raise ValueError("action kind must be key, pointer, or wait")
        if not math.isfinite(self.dwell_duration) or not 0.0 <= self.dwell_duration <= 5.0:
            raise ValueError("dwell duration must be finite and between 0 and 5 seconds")
        if not math.isfinite(self.inter_action_delay) or not 0.0 <= self.inter_action_delay <= 30.0:
            raise ValueError("inter-action delay must be finite and between 0 and 30 seconds")
        if len(self.pointer_delta) != 2 or any(isinstance(value, bool) or not isinstance(value, int) for value in self.pointer_delta):
            raise ValueError("pointer delta must contain two integers")
        if self.key is not None:
            object.__setattr__(self, "key", normalize_key_name(self.key))


class EventAttribution:
    """Tracks runner-generated event markers with monotonic expiration."""

    def __init__(
        self,
        clock: Callable[[], float] = time.monotonic,
        lifetime: float = 1.0,
    ) -> None:
        if not math.isfinite(lifetime) or lifetime <= 0:
            raise ValueError("attribution lifetime must be positive and finite")
        self._clock = clock
        self._lifetime = lifetime
        self._lock = threading.Lock()
        self._next_marker = 0xAD00000000000000
        self._expires: dict[int, float] = {}
        self._retired: deque[int] = deque(maxlen=4096)
        self._retired_set: set[int] = set()

    def issue(self) -> int:
        now = self._clock()
        with self._lock:
            self._expire(now)
            marker = self._next_marker
            self._next_marker += 1
            self._expires[marker] = now + self._lifetime
            return marker

    def is_runner_event(self, marker: int | None) -> bool:
        if marker is None:
            return False
        now = self._clock()
        with self._lock:
            self._expire(now)
            return marker in self._expires or marker in self._retired_set

    @property
    def active_markers(self) -> int:
        with self._lock:
            self._expire(self._clock())
            return len(self._expires)

    def _expire(self, now: float) -> None:
        expired = [marker for marker, deadline in self._expires.items() if now >= deadline]
        for marker in expired:
            del self._expires[marker]
            if len(self._retired) == self._retired.maxlen:
                self._retired_set.discard(self._retired[0])
            self._retired.append(marker)
            self._retired_set.add(marker)


class FocusMismatchError(PermissionError):
    """The configured target is not the current foreground window."""


class Win32InputError(RuntimeError):
    """Windows rejected a synthesized input event."""


class Win32HookError(RuntimeError):
    """Low-level Windows hook setup or teardown failed."""


_EXTENDED_KEY_NAMES = frozenset({
    "LEFT", "RIGHT", "UP", "DOWN", "HOME", "END",
    "PAGE_UP", "PAGE_DOWN", "INSERT", "DELETE",
    "RCTRL", "RALT", "LWIN", "RWIN", "MENU", "PRINT_SCREEN",
    "NUMPAD_DIV", "NUMPAD_ENTER",
})
_FALLBACK_SCAN_CODES = {
    "ESC": 0x01, "BACKSPACE": 0x0E, "TAB": 0x0F, "ENTER": 0x1C,
    "CTRL": 0x1D, "SHIFT": 0x2A, "ALT": 0x38, "SPACE": 0x39,
    "LCTRL": 0x1D, "RCTRL": 0x1D, "LSHIFT": 0x2A, "RSHIFT": 0x36,
    "LALT": 0x38, "RALT": 0x38, "LWIN": 0x5B, "RWIN": 0x5C, "MENU": 0x5D,
    "CAPS_LOCK": 0x3A, "PAUSE": 0x45,
    "GRAVE": 0x29, "MINUS": 0x0C, "EQUAL": 0x0D, "LBRACKET": 0x1A,
    "RBRACKET": 0x1B, "BACKSLASH": 0x2B, "SEMICOLON": 0x27, "APOSTROPHE": 0x28,
    "COMMA": 0x33, "PERIOD": 0x34, "SLASH": 0x35,
    "PRINT_SCREEN": 0x37, "SCROLL_LOCK": 0x46, "NUM_LOCK": 0x45,
    "NUMPAD_ENTER": 0x1C, "NUMPAD_DIV": 0x35, "NUMPAD_MUL": 0x37,
    "NUMPAD_SUB": 0x4A, "NUMPAD_ADD": 0x4E, "NUMPAD_DEC": 0x53,
    "UP": 0x48, "PAGE_UP": 0x49, "LEFT": 0x4B, "RIGHT": 0x4D,
    "HOME": 0x47, "END": 0x4F, "PAGE_DOWN": 0x51,
    "INSERT": 0x52, "DELETE": 0x53, "DOWN": 0x50,
}
_FALLBACK_SCAN_CODES.update({
    f"NUMPAD{digit}": scan
    for digit, scan in zip(range(10), (0x52, 0x4F, 0x50, 0x51, 0x4B, 0x4C, 0x4D, 0x47, 0x48, 0x49))
})
_FALLBACK_SCAN_CODES.update({
    key: value for key, value in zip(
        tuple("ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
        (0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32,
         0x31, 0x18, 0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C),
    )
})
_FALLBACK_SCAN_CODES.update({str(value): scan for value, scan in enumerate((0x0B, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A))})
_FALLBACK_SCAN_CODES.update({f"F{index}": scan for index, scan in enumerate((0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x57, 0x58), start=1)})


def _fallback_scan_code(key: str) -> int:
    lookup_key = key.upper() if len(key) == 1 and key.isalpha() else key
    try:
        return _FALLBACK_SCAN_CODES[lookup_key]
    except KeyError as exc:
        raise Win32InputError(f"no scan code is available for key {key!r}") from exc


@dataclass(frozen=True)
class InputTelemetryEvent:
    timestamp: float
    event: str
    values: dict[str, object]


class InputTelemetryBuffer:
    """Bounded, thread-safe and JSONL-serializable input event history."""

    def __init__(self, capacity: int = 2048) -> None:
        if capacity <= 0:
            raise ValueError("telemetry capacity must be positive")
        self._events: deque[InputTelemetryEvent] = deque(maxlen=capacity)
        self._lock = threading.Lock()

    def record(self, event: str, timestamp: float, **values: object) -> None:
        if not event or not math.isfinite(timestamp):
            raise ValueError("telemetry event and finite timestamp are required")
        json.dumps(values, allow_nan=False)
        with self._lock:
            self._events.append(InputTelemetryEvent(float(timestamp), event, dict(values)))

    def events(self) -> tuple[InputTelemetryEvent, ...]:
        with self._lock:
            return tuple(self._events)

    def to_jsonl(self) -> str:
        rows = []
        for item in self.events():
            rows.append(json.dumps(
                {"timestamp": item.timestamp, "event": item.event, **item.values},
                sort_keys=True,
                allow_nan=False,
            ))
        return "\n".join(rows) + ("\n" if rows else "")

    def summary(self) -> dict[str, list[object]]:
        events = self.events()
        downs: dict[str, list[float]] = {}
        dwells: list[float] = []
        action_events: list[InputTelemetryEvent] = []
        velocities: list[float] = []
        accelerations: list[float] = []
        jerks: list[float] = []
        pointer_events: list[InputTelemetryEvent] = []
        for item in events:
            key = str(item.values.get("key", ""))
            if item.event == "key_down" and key:
                downs.setdefault(key, []).append(item.timestamp)
            elif item.event == "key_up" and key and downs.get(key):
                start = downs[key].pop(0)
                if item.timestamp >= start:
                    dwells.append(item.timestamp - start)
            elif item.event == "action":
                action_events.append(item)
            elif item.event == "pointer_move":
                pointer_events.append(item)
            for name, target in (("velocity", velocities), ("jerk", jerks)):
                value = item.values.get(name)
                if isinstance(value, Real) and not isinstance(value, bool) and math.isfinite(float(value)):
                    target.append(float(value))
        pointer_deltas: list[tuple[float, float]] = []
        previous_velocity: float | None = None
        previous_acceleration: float | None = None
        for left, right in zip(pointer_events, pointer_events[1:]):
            elapsed = right.timestamp - left.timestamp
            if elapsed <= 0:
                continue
            dx = float(right.values.get("x", 0)) - float(left.values.get("x", 0))
            dy = float(right.values.get("y", 0)) - float(left.values.get("y", 0))
            pointer_deltas.append((dx, dy))
            velocity = math.hypot(dx, dy) / elapsed
            velocities.append(velocity)
            if previous_velocity is not None:
                acceleration = (velocity - previous_velocity) / elapsed
                accelerations.append(acceleration)
                if previous_acceleration is not None:
                    jerks.append((acceleration - previous_acceleration) / elapsed)
                previous_acceleration = acceleration
            previous_velocity = velocity
        intervals = [
            right.timestamp - left.timestamp
            for left, right in zip(action_events, action_events[1:])
            if right.timestamp >= left.timestamp
        ]
        return {
            "intervals": intervals,
            "dwells": dwells,
            "actions": [item.values.get("action_id", "") for item in action_events],
            "velocities": velocities,
            "accelerations": accelerations,
            "jerks": jerks,
            "pointer_deltas": pointer_deltas,
            "last_timestamp": [events[-1].timestamp] if events else [],
        }


class TelemetryContextStateFeeder:
    """Maps bounded self-telemetry and system-integrity context to the 14-D state."""

    def __init__(
        self,
        telemetry: InputTelemetryBuffer | None = None,
        clock: Callable[[], float] = time.monotonic,
        max_age: float = 2.0,
    ) -> None:
        self.telemetry = InputTelemetryBuffer() if telemetry is None else telemetry
        self._clock = clock
        self._max_age = max_age
        self._lock = threading.Lock()
        self._context = {
            "focus_valid": False,
            "screen_bounds_valid": False,
            "caps_lock": False,
            "ime": False,
            "breaker_margin": 1.0,
        }

    def update_context(
        self,
        *,
        focus_valid: bool,
        screen_bounds_valid: bool,
        caps_lock: bool,
        ime: bool,
        breaker_margin: float = 1.0,
    ) -> None:
        if not math.isfinite(breaker_margin):
            raise ValueError("breaker margin must be finite")
        with self._lock:
            self._context = {
                "focus_valid": bool(focus_valid),
                "screen_bounds_valid": bool(screen_bounds_valid),
                "caps_lock": bool(caps_lock),
                "ime": bool(ime),
                "breaker_margin": max(0.0, min(1.0, breaker_margin)),
            }

    def record_sample(self, timestamp: float, observation: Sequence[object]) -> None:
        self.telemetry.record("sample", timestamp, observation=[float(value) for value in observation])

    def record_action(self, action: KinematicAction, timestamp: float, velocity: float = 0.0, jerk: float = 0.0) -> None:
        self.telemetry.record(
            "action", timestamp, action_id=action.action_id,
            dwell=action.dwell_duration, interval=action.inter_action_delay,
            velocity=velocity, jerk=jerk, pointer_delta=list(action.pointer_delta),
        )

    def read(self) -> StateObservation:
        now = self._clock()
        summary = self.telemetry.summary()
        last_times = summary["last_timestamp"]
        if not last_times:
            return StateObservation.missing(now, "no input telemetry samples are available")
        age = now - float(last_times[-1])
        if age < 0 or age > self._max_age:
            return StateObservation(None, now, ObservationStatus.STALE, detail="self-telemetry sample is stale")
        intervals = _bounded_series(summary["intervals"])
        dwells = _bounded_series(summary["dwells"])
        velocities = [abs(value) for value in _bounded_series(summary["velocities"])]
        jerks = [abs(value) for value in _bounded_series(summary["jerks"])]
        actions = [str(value) for value in summary["actions"]]
        entropy = _normalized_entropy(actions)
        repetition = _repetition_ratio(actions)
        with self._lock:
            context = dict(self._context)
        context_valid = float(context["focus_valid"] and context["screen_bounds_valid"])
        values = (
            _scaled_mean(intervals, 1.5), _scaled_std(intervals, 0.75),
            _scaled_mean(dwells, 1.0), _scaled_std(dwells, 0.5),
            _scaled_mean(velocities, 4.0), _scaled_mean(jerks, 10.0),
            _scaled_std(jerks, 10.0), entropy, repetition,
            max(0.0, min(1.0, age / self._max_age)), context_valid,
            float(context["caps_lock"]), float(context["ime"]),
            float(context["breaker_margin"]),
        )
        return StateObservation(values, now, ObservationStatus.VALID)


class StateSource(Protocol):
    def read(self) -> StateObservation | dict[str, object] | None: ...


class JsonlStateSource:
    def __init__(self, path: Path | str) -> None:
        self.path = Path(path)

    def read(self) -> StateObservation | None:
        try:
            with self.path.open("r", encoding="utf-8") as stream:
                last_line = next((line for line in reversed(stream.readlines()) if line.strip()), None)
        except FileNotFoundError:
            return None
        if last_line is None:
            return None
        try:
            payload = json.loads(last_line)
            return StateObservation(
                tuple(payload["state"]), float(payload["timestamp"]),
                ObservationStatus.VALID, payload.get("task_reward"),
            )
        except (KeyError, TypeError, ValueError, json.JSONDecodeError):
            return StateObservation(None, 0.0, ObservationStatus.INVALID, detail="invalid JSONL state row")


class CallableStateSource:
    def __init__(self, callback: Callable[[], object]) -> None:
        self._callback = callback

    def read(self) -> object:
        return self._callback()


class ExternalStateFeeder:
    def __init__(
        self,
        source: StateSource | Callable[[], object],
        clock: Callable[[], float] = time.monotonic,
        max_age: float = 2.0,
    ) -> None:
        self._source = source
        self._clock = clock
        self._max_age = max_age

    def read(self) -> StateObservation:
        now = self._clock()
        try:
            raw = self._source.read() if hasattr(self._source, "read") else self._source()
            if raw is None:
                return StateObservation.missing(now)
            if isinstance(raw, StateObservation):
                observation = raw
            elif isinstance(raw, dict):
                observation = StateObservation(
                    tuple(raw["state"]), float(raw["timestamp"]),
                    ObservationStatus.VALID, raw.get("task_reward"),
                )
            else:
                return StateObservation(None, now, ObservationStatus.INVALID, detail="state source returned an unsupported value")
            if observation.status is not ObservationStatus.VALID:
                return observation
            values = validate_state_values(observation.values or ())
            if not math.isfinite(observation.timestamp):
                raise ValueError("state timestamp is invalid")
            age = now - observation.timestamp
            if age < 0:
                return StateObservation(None, now, ObservationStatus.INVALID, detail="state timestamp is in the future")
            if age > self._max_age:
                return StateObservation(None, now, ObservationStatus.STALE, detail="external state is stale")
            return StateObservation(values, observation.timestamp, ObservationStatus.VALID, observation.task_reward)
        except Exception as exc:
            return StateObservation(None, now, ObservationStatus.INVALID, detail=f"external state is invalid: {exc}")


def _bounded_series(values: Sequence[object]) -> list[float]:
    return [float(value) for value in values if isinstance(value, Real) and not isinstance(value, bool) and math.isfinite(float(value))]


def _scaled_mean(values: Sequence[float], scale: float) -> float:
    return 0.0 if not values else max(0.0, min(1.0, (sum(values) / len(values)) / scale))


def _scaled_std(values: Sequence[float], scale: float) -> float:
    if len(values) < 2:
        return 0.0
    mean = sum(values) / len(values)
    std = math.sqrt(sum((value - mean) ** 2 for value in values) / len(values))
    return max(0.0, min(1.0, std / scale))


def _normalized_entropy(values: Sequence[str]) -> float:
    if len(values) < 2:
        return 0.0
    counts = Counter(values)
    entropy = -sum((count / len(values)) * math.log(count / len(values)) for count in counts.values())
    return max(0.0, min(1.0, entropy / math.log(max(2, len(counts)))))


def _repetition_ratio(values: Sequence[str]) -> float:
    if len(values) < 2:
        return 0.0
    return max(0.0, min(1.0, 1.0 - len(set(values)) / len(values)))


class Win32ControllerAPI(Protocol):
    def foreground_title(self) -> str: ...
    def key(self, key: str, pressed: bool, marker: int) -> None: ...
    def move(self, dx: int, dy: int, marker: int) -> None: ...


class Win32ControllerAdapter:
    """Injectable SendInput controller restricted to an exact foreground title."""

    def __init__(
        self,
        api: Win32ControllerAPI,
        authorized_window: str,
        attribution: EventAttribution | None = None,
        sleeper: Callable[[float], object] = time.sleep,
        keymap: KeymapConfig | None = None,
    ) -> None:
        if not authorized_window.strip():
            raise ValueError("an authorized local test window title is required")
        self._api = api
        self._authorized_window = authorized_window
        self._attribution = EventAttribution() if attribution is None else attribution
        self._sleeper = sleeper
        self.keymap = default_keymap() if keymap is None else keymap
        if hasattr(self._api, "keymap"):
            self._api.keymap = self.keymap

    @property
    def attribution(self) -> EventAttribution:
        return self._attribution

    def dispatch(
        self,
        action: KinematicAction | str,
        authorization: ArmedStep,
        attribution_marker: int | None = None,
    ) -> None:
        if not isinstance(authorization, ArmedStep):
            raise PermissionError("action dispatch requires Armed authority")
        authorization.assert_current()
        if isinstance(action, str):
            action = _kinematic_action(action)
        actual_title = self._api.foreground_title()
        if actual_title != self._authorized_window:
            raise FocusMismatchError(
                f"authorized target focus is unavailable: expected {self._authorized_window!r}, "
                f"actual foreground title is {actual_title!r}"
            )
        marker = self._attribution.issue() if attribution_marker is None else attribution_marker
        authorization.assert_current()
        if action.kind == "wait":
            return
        if action.kind == "pointer":
            self._api.move(action.pointer_delta[0], action.pointer_delta[1], marker)
            return
        key_name = _resolve_action_key(action, self.keymap)
        _dispatch_key_chord(
            key_name,
            lambda key: self._api.key(key, True, marker),
            lambda key: self._api.key(key, False, marker),
            action.dwell_duration,
            self._sleeper,
            authorization.assert_current,
        )


def _kinematic_action(action_name: str) -> KinematicAction:
    if action_name not in ACTIONS:
        raise ValueError(f"unknown action: {action_name}")
    kind = "wait" if action_name == "WAIT" else "key"
    return KinematicAction(action_name, kind, 0.08, 0.35)


def _resolve_action_key(action: KinematicAction, keymap: KeymapConfig) -> str:
    if action.action_id == "NOISE":
        selected = random.choice(keymap.noise_keys) if action.key is None else action.key
        if selected not in keymap.noise_keys:
            raise ValueError("selected key is not available for the noise action")
        return selected
    try:
        expected = keymap.action_keys[action.action_id]
    except KeyError as exc:
        raise ValueError(f"unknown keyboard action: {action.action_id}") from exc
    if action.key is not None and action.key != expected:
        raise ValueError("selected key does not match the action keymap binding")
    return expected


def _dispatch_key_chord(
    key_name: str,
    press: Callable[[str], object],
    release: Callable[[str], object],
    dwell: float,
    sleeper: Callable[[float], object],
    assert_current: Callable[[], object],
) -> None:
    parts = key_chord_parts(key_name)
    modifiers, main_key = parts[:-1], parts[-1]
    held: list[str] = []
    main_pressed = False
    try:
        for modifier in modifiers:
            assert_current()
            press(modifier)
            held.append(modifier)
        if held:
            sleeper(random.uniform(0.012, 0.035))
        assert_current()
        press(main_key)
        main_pressed = True
        sleeper(dwell)
    finally:
        release_error: Exception | None = None
        if main_pressed:
            try:
                release(main_key)
            except Exception as exc:
                release_error = exc
        if held:
            sleeper(random.uniform(0.010, 0.028))
        for modifier in reversed(held):
            try:
                release(modifier)
            except Exception as exc:
                if release_error is None:
                    release_error = exc
        if release_error is not None:
            raise release_error


class CtypesWin32InputAPI:
    """Standard-library Win32 SendInput implementation with dwExtraInfo tags."""

    def __init__(self, keymap: KeymapConfig | None = None) -> None:
        if platform.system() != "Windows":
            raise RuntimeError("Win32 input is available only on Windows")
        self.keymap = default_keymap() if keymap is None else keymap
        import ctypes
        from ctypes import wintypes

        self._ctypes = ctypes
        self._wintypes = wintypes
        self._user32 = ctypes.windll.user32
        self._ulong_ptr = ctypes.c_size_t
        self._user32.GetForegroundWindow.argtypes = ()
        self._user32.GetForegroundWindow.restype = wintypes.HWND
        self._user32.GetWindowTextW.argtypes = (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
        self._user32.GetWindowTextW.restype = ctypes.c_int
        self._map_virtual_key = getattr(self._user32, "MapVirtualKeyW", None)
        if self._map_virtual_key is not None:
            self._map_virtual_key.argtypes = (wintypes.UINT, wintypes.UINT)
            self._map_virtual_key.restype = wintypes.UINT

        class KEYBDINPUT(ctypes.Structure):
            _fields_ = [
                ("wVk", wintypes.WORD), ("wScan", wintypes.WORD),
                ("dwFlags", wintypes.DWORD), ("time", wintypes.DWORD),
                ("dwExtraInfo", ctypes.c_size_t),
            ]

        class MOUSEINPUT(ctypes.Structure):
            _fields_ = [
                ("dx", wintypes.LONG), ("dy", wintypes.LONG),
                ("mouseData", wintypes.DWORD), ("dwFlags", wintypes.DWORD),
                ("time", wintypes.DWORD), ("dwExtraInfo", ctypes.c_size_t),
            ]

        class HARDWAREINPUT(ctypes.Structure):
            _fields_ = [("uMsg", wintypes.DWORD), ("wParamL", wintypes.WORD), ("wParamH", wintypes.WORD)]

        class INPUTUNION(ctypes.Union):
            _fields_ = [("ki", KEYBDINPUT), ("mi", MOUSEINPUT), ("hi", HARDWAREINPUT)]

        class INPUT(ctypes.Structure):
            _anonymous_ = ("value",)
            _fields_ = [("type", wintypes.DWORD), ("value", INPUTUNION)]

        self._input_type = INPUT
        self._user32.SendInput.argtypes = (wintypes.UINT, ctypes.POINTER(INPUT), ctypes.c_int)
        self._user32.SendInput.restype = wintypes.UINT

    def foreground_title(self) -> str:
        handle = self._user32.GetForegroundWindow()
        buffer = self._ctypes.create_unicode_buffer(512)
        self._user32.GetWindowTextW(handle, buffer, len(buffer))
        return buffer.value

    def key(self, key: str, pressed: bool, marker: int) -> None:
        key = normalize_key_name(key)
        virtual_key = key_to_vk(key)
        scan_code = self._scan_code(key, virtual_key)
        event = self._input_type()
        event.type = 1
        event.ki.wVk = virtual_key
        event.ki.wScan = scan_code
        event.ki.dwFlags = (0x0001 if key in _EXTENDED_KEY_NAMES else 0) | (0 if pressed else 0x0002)
        event.ki.dwExtraInfo = marker
        self._send(event)

    def move(self, dx: int, dy: int, marker: int) -> None:
        event = self._input_type()
        event.type = 0
        event.mi.dx = dx
        event.mi.dy = dy
        event.mi.dwFlags = 0x0001
        event.mi.dwExtraInfo = marker
        self._send(event)

    def _scan_code(self, key: str, virtual_key: int) -> int:
        if self._map_virtual_key is not None:
            try:
                mapped = int(self._map_virtual_key(virtual_key, 0))
            except (AttributeError, TypeError, ValueError):
                mapped = 0
            if mapped:
                return mapped
        return _fallback_scan_code(key)

    def _send(self, event: object) -> None:
        sent = self._user32.SendInput(1, self._ctypes.byref(event), self._ctypes.sizeof(self._input_type))
        if sent != 1:
            last_error = self._ctypes.get_last_error() if hasattr(self._ctypes, "get_last_error") else 0
            detail = f"SendInput rejected the requested event (last_error={last_error})"
            raise Win32InputError(detail)


class Win32SensorAPI(Protocol):
    def run(self, keyboard_callback: Callable[..., object], mouse_callback: Callable[..., object], ready: threading.Event) -> None: ...
    def stop(self) -> None: ...
    def read_context(self) -> dict[str, object]: ...


class Win32SensorAdapter:
    """Injectable low-level Win32 sensor with isolated, fail-safe callbacks."""

    def __init__(
        self,
        api: Win32SensorAPI,
        telemetry: InputTelemetryBuffer | None = None,
        attribution: EventAttribution | None = None,
        monotonic: Callable[[], float] = time.monotonic,
        keymap: KeymapConfig | None = None,
    ) -> None:
        self._api = api
        self.keymap = default_keymap() if keymap is None else keymap
        if hasattr(self._api, "keymap"):
            self._api.keymap = self.keymap
        self.telemetry = InputTelemetryBuffer() if telemetry is None else telemetry
        self.attribution = EventAttribution(monotonic) if attribution is None else attribution
        self._monotonic = monotonic
        self._lock = threading.Lock()
        self._pressed: set[int] = set()
        self._mouse_dx = 0.0
        self._mouse_dy = 0.0
        self._last_mouse: tuple[int, int] | None = None
        self._left = False
        self._right = False
        self._callbacks: SensorCallbacks | None = None
        self._ready = threading.Event()
        self._thread_lock = threading.Lock()
        self._thread: threading.Thread | None = None
        self.callback_errors = 0
        self._hook_error: Exception | None = None

    def start(self, callbacks: SensorCallbacks, simulation: SimulationGate | None = None) -> None:
        with self._thread_lock:
            if self._thread is not None:
                raise RuntimeError("Win32 sensor is already started")
        self._callbacks = callbacks
        thread = threading.Thread(target=self._run_hooks, name="win32-sensor-hooks", daemon=True)
        with self._thread_lock:
            self._thread = thread
        thread.start()
        if not self._ready.wait(2.0):
            self.stop()
            raise Win32HookError("Win32 low-level hooks did not start")
        if self._hook_error is not None:
            error = self._hook_error
            self.stop()
            raise Win32HookError(f"Win32 low-level hooks could not be installed: {error}") from error

    def _run_hooks(self) -> None:
        try:
            self._api.run(self._on_keyboard_event, self._on_mouse_event, self._ready)
        except Exception as exc:
            self._hook_error = exc
            self.callback_errors += 1
            self._ready.set()

    def stop(self) -> None:
        with self._thread_lock:
            thread = self._thread
        if thread is None:
            return
        self._api.stop()
        if thread is not threading.current_thread():
            thread.join(timeout=2.0)
        with self._thread_lock:
            if self._thread is thread:
                self._thread = None

    def sample(self) -> tuple[float, ...]:
        context = self._api.read_context()
        with self._lock:
            pressed = set(self._pressed)
            dx, dy = self._mouse_dx, self._mouse_dy
            self._mouse_dx = self._mouse_dy = 0.0
            left, right = self._left, self._right
        tracked_vks = self.keymap.tracked_vks
        pressed_vks = {normalize_virtual_key(key) for key in pressed}
        vector = [1.0 if key in pressed_vks else 0.0 for key in tracked_vks]
        async_pressed = context.get("pressed_vks", ())
        if isinstance(async_pressed, (tuple, list, set, frozenset)):
            active_keys = {
                normalize_virtual_key(key) for key in async_pressed
                if isinstance(key, int) and not isinstance(key, bool)
            }
            vector = [1.0 if key in pressed_vks or key in active_keys else 0.0 for key in tracked_vks]
        vector += [math.tanh(dx / 1920.0), math.tanh(dy / 1080.0), float(left), float(right)]
        vector += [float(bool(context.get("caps_lock"))), float(bool(context.get("ime")))]
        now = self._monotonic()
        self.telemetry.record(
            "sample", now, observation=vector,
            focus_valid=bool(context.get("focus_valid")),
            screen_bounds_valid=bool(context.get("screen_bounds_valid")),
        )
        return tuple(vector)

    def context(self) -> dict[str, object]:
        return self._api.read_context()

    def _on_keyboard_event(
        self, key: int, pressed: bool, marker: int = 0, scan_code: int = 0, flags: int = 0,
    ) -> None:
        now = self._monotonic()
        runner_event = self.attribution.is_runner_event(marker)
        with self._lock:
            was_down = key in self._pressed
            if pressed:
                self._pressed.add(key)
            else:
                self._pressed.discard(key)
        normalized_key = normalize_virtual_key(key)
        key_name = self.keymap.name_for_vk(normalized_key) or f"vk_{key:02x}"
        self.telemetry.record(
            "key_down" if pressed else "key_up", now, key=key_name, marker=marker,
            runner_generated=runner_event, scan_code=int(scan_code), extended=bool(flags & 0x01),
        )
        if not pressed or was_down or runner_event:
            return
        if normalized_key == self.keymap.arm_toggle_vk:
            self._safe_callback("on_arm_toggle")
        elif normalized_key == self.keymap.shutdown_vk:
            self._safe_callback("on_shutdown")
        else:
            self._safe_callback("on_human_input")

    def _on_mouse_event(self, event: str, x: int, y: int, pressed: bool | None, marker: int = 0) -> None:
        now = self._monotonic()
        runner_event = self.attribution.is_runner_event(marker)
        with self._lock:
            if event == "move":
                if self._last_mouse is not None:
                    self._mouse_dx += x - self._last_mouse[0]
                    self._mouse_dy += y - self._last_mouse[1]
                self._last_mouse = (x, y)
            elif event == "left":
                self._left = bool(pressed)
            elif event == "right":
                self._right = bool(pressed)
        self.telemetry.record("pointer_move" if event == "move" else f"mouse_{event}", now, x=x, y=y, pressed=pressed, marker=marker, runner_generated=runner_event)
        if event != "move" and pressed and not runner_event:
            self._safe_callback("on_human_input")

    def _safe_callback(self, name: str) -> None:
        callbacks = self._callbacks
        if callbacks is None:
            return
        try:
            getattr(callbacks, name)()
        except Exception:
            self.callback_errors += 1


class CtypesWin32SensorAPI:
    """Windows low-level keyboard/mouse hooks and foreground context via user32."""

    def __init__(self, keymap: KeymapConfig | None = None) -> None:
        if platform.system() != "Windows":
            raise RuntimeError("Win32 sensor is available only on Windows")
        self.keymap = default_keymap() if keymap is None else keymap
        import ctypes
        from ctypes import wintypes

        self._ctypes = ctypes
        self._wintypes = wintypes
        self._user32 = ctypes.windll.user32
        self._kernel32 = ctypes.windll.kernel32
        self._thread_id = 0
        self._stop_requested = False

        class POINT(ctypes.Structure):
            _fields_ = [("x", wintypes.LONG), ("y", wintypes.LONG)]

        self._point_type = POINT
        self._user32.SetWindowsHookExW.restype = ctypes.c_void_p
        self._user32.SetWindowsHookExW.argtypes = (ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p, wintypes.DWORD)
        self._user32.UnhookWindowsHookEx.restype = wintypes.BOOL
        self._user32.UnhookWindowsHookEx.argtypes = (ctypes.c_void_p,)
        self._user32.CallNextHookEx.restype = ctypes.c_ssize_t
        self._user32.CallNextHookEx.argtypes = (ctypes.c_void_p, ctypes.c_int, ctypes.c_size_t, ctypes.c_ssize_t)
        self._user32.PeekMessageW.argtypes = (ctypes.POINTER(wintypes.MSG), ctypes.c_void_p, wintypes.UINT, wintypes.UINT, wintypes.UINT)
        self._user32.PeekMessageW.restype = wintypes.BOOL
        self._user32.GetMessageW.argtypes = (ctypes.POINTER(wintypes.MSG), ctypes.c_void_p, wintypes.UINT, wintypes.UINT)
        self._user32.GetMessageW.restype = ctypes.c_int
        self._user32.PostThreadMessageW.argtypes = (wintypes.DWORD, wintypes.UINT, ctypes.c_size_t, ctypes.c_ssize_t)
        self._user32.PostThreadMessageW.restype = wintypes.BOOL
        self._user32.GetForegroundWindow.argtypes = ()
        self._user32.GetForegroundWindow.restype = ctypes.c_void_p
        self._user32.GetWindowTextW.argtypes = (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
        self._user32.GetWindowTextW.restype = ctypes.c_int
        self._user32.GetAsyncKeyState.argtypes = (ctypes.c_int,)
        self._user32.GetAsyncKeyState.restype = ctypes.c_short
        self._user32.GetKeyState.argtypes = (ctypes.c_int,)
        self._user32.GetKeyState.restype = ctypes.c_short
        self._user32.GetCursorPos.argtypes = (ctypes.POINTER(POINT),)
        self._user32.GetCursorPos.restype = wintypes.BOOL
        self._user32.GetSystemMetrics.argtypes = (ctypes.c_int,)
        self._user32.GetSystemMetrics.restype = ctypes.c_int
        self._user32.TranslateMessage.argtypes = (ctypes.POINTER(wintypes.MSG),)
        self._user32.TranslateMessage.restype = wintypes.BOOL
        self._user32.DispatchMessageW.argtypes = (ctypes.POINTER(wintypes.MSG),)
        self._user32.DispatchMessageW.restype = ctypes.c_ssize_t
        self._kernel32.GetModuleHandleW.restype = ctypes.c_void_p
        self._kernel32.GetModuleHandleW.argtypes = (wintypes.LPCWSTR,)
        self._kernel32.GetCurrentThreadId.restype = wintypes.DWORD
        self._kernel32.GetCurrentThreadId.argtypes = ()

    def run(self, keyboard_callback: Callable[..., object], mouse_callback: Callable[..., object], ready: threading.Event) -> None:
        ctypes = self._ctypes
        wintypes = self._wintypes

        class KBDLLHOOKSTRUCT(ctypes.Structure):
            _fields_ = [("vkCode", wintypes.DWORD), ("scanCode", wintypes.DWORD), ("flags", wintypes.DWORD), ("time", wintypes.DWORD), ("dwExtraInfo", ctypes.c_size_t)]

        class POINT(ctypes.Structure):
            _fields_ = [("x", wintypes.LONG), ("y", wintypes.LONG)]

        class MSLLHOOKSTRUCT(ctypes.Structure):
            _fields_ = [("pt", POINT), ("mouseData", wintypes.DWORD), ("flags", wintypes.DWORD), ("time", wintypes.DWORD), ("dwExtraInfo", ctypes.c_size_t)]

        hook_proc = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, ctypes.c_int, ctypes.c_size_t, ctypes.c_ssize_t)
        self._thread_id = self._kernel32.GetCurrentThreadId()
        message = self._wintypes.MSG()
        self._user32.PeekMessageW(ctypes.byref(message), None, 0, 0, 0)
        self._stop_requested = False

        def keyboard_proc(code: int, message: int, pointer: int) -> int:
            if code >= 0:
                item = ctypes.cast(pointer, ctypes.POINTER(KBDLLHOOKSTRUCT)).contents
                if message in (0x0100, 0x0104):
                    keyboard_callback(int(item.vkCode), True, int(item.dwExtraInfo), int(item.scanCode), int(item.flags))
                elif message in (0x0101, 0x0105):
                    keyboard_callback(int(item.vkCode), False, int(item.dwExtraInfo), int(item.scanCode), int(item.flags))
            return self._user32.CallNextHookEx(None, code, message, pointer)

        def mouse_proc(code: int, message: int, pointer: int) -> int:
            if code >= 0:
                item = ctypes.cast(pointer, ctypes.POINTER(MSLLHOOKSTRUCT)).contents
                tag = int(item.dwExtraInfo)
                if message == 0x0200:
                    mouse_callback("move", int(item.pt.x), int(item.pt.y), None, tag)
                else:
                    mouse_messages = {
                        0x0201: ("left", True), 0x0202: ("left", False),
                        0x0204: ("right", True), 0x0205: ("right", False),
                    }
                    mapped = mouse_messages.get(message)
                    if mapped is not None:
                        mouse_callback(mapped[0], int(item.pt.x), int(item.pt.y), mapped[1], tag)
            return self._user32.CallNextHookEx(None, code, message, pointer)

        keyboard_proc_ref = hook_proc(keyboard_proc)
        mouse_proc_ref = hook_proc(mouse_proc)
        module = self._kernel32.GetModuleHandleW(None)
        keyboard_hook = self._user32.SetWindowsHookExW(13, ctypes.cast(keyboard_proc_ref, ctypes.c_void_p), module, 0)
        mouse_hook = self._user32.SetWindowsHookExW(14, ctypes.cast(mouse_proc_ref, ctypes.c_void_p), module, 0)
        if not keyboard_hook or not mouse_hook:
            if keyboard_hook:
                self._user32.UnhookWindowsHookEx(keyboard_hook)
            if mouse_hook:
                self._user32.UnhookWindowsHookEx(mouse_hook)
            raise Win32HookError("could not install Win32 low-level input hooks")
        ready.set()
        try:
            while not self._stop_requested and self._user32.GetMessageW(ctypes.byref(message), None, 0, 0) > 0:
                self._user32.TranslateMessage(ctypes.byref(message))
                self._user32.DispatchMessageW(ctypes.byref(message))
        finally:
            self._user32.UnhookWindowsHookEx(keyboard_hook)
            self._user32.UnhookWindowsHookEx(mouse_hook)

    def stop(self) -> None:
        self._stop_requested = True
        if self._thread_id:
            self._user32.PostThreadMessageW(self._thread_id, 0x0012, 0, 0)

    def read_context(self) -> dict[str, object]:
        cursor = self._point_type()
        cursor_ok = bool(self._user32.GetCursorPos(self._ctypes.byref(cursor)))
        width = self._user32.GetSystemMetrics(0)
        height = self._user32.GetSystemMetrics(1)
        foreground = self._user32.GetForegroundWindow()
        buffer = self._ctypes.create_unicode_buffer(512)
        self._user32.GetWindowTextW(foreground, buffer, len(buffer))
        return {
            "caps_lock": bool(self._user32.GetKeyState(key_to_vk("CAPS_LOCK")) & 1),
            "ime": bool(self._user32.GetKeyState(0x15) & 1),
            "pressed_vks": tuple(
                code for code in self.keymap.tracked_vks
                if self._user32.GetAsyncKeyState(code) & 0x8000
            ),
            "focus_valid": bool(foreground and buffer.value),
            "screen_bounds_valid": bool(cursor_ok and width > 0 and height > 0 and 0 <= cursor.x < width and 0 <= cursor.y < height),
            "foreground_title": buffer.value,
        }


class WindowsMetadataSensor:
    """Reads the two Windows lock/input-method metadata capabilities."""

    def __init__(self, keymap: KeymapConfig | None = None) -> None:
        self.keymap = default_keymap() if keymap is None else keymap

    def read(self) -> tuple[float, float]:
        if platform.system() != "Windows":
            return 0.0, 0.0
        try:
            import ctypes

            user32 = ctypes.windll.user32
            caps_lock = 1.0 if user32.GetKeyState(key_to_vk("CAPS_LOCK")) & 0x0001 else 0.0
            ime_hangul = 1.0 if user32.GetKeyState(0x15) & 0x0001 else 0.0
            return caps_lock, ime_hangul
        except Exception as exc:
            raise RuntimeError("Windows keyboard metadata is unavailable") from exc


class PynputSensorAdapter:
    """Optional keyboard/mouse sensor, imported only when explicitly started.

    Listener callbacks protect key and mouse fields with _lock, release it,
    then consult simulation state or invoke authority callbacks. One runner
    worker owns sample timing, so sampling never acquires authority locks.
    """

    def __init__(
        self,
        metadata_sensor: MetadataSensor | None = None,
        screen_width: int = 1920,
        screen_height: int = 1080,
        monotonic: Callable[[], float] = time.monotonic,
        keymap: KeymapConfig | None = None,
    ) -> None:
        if screen_width <= 0 or screen_height <= 0:
            raise ValueError("screen dimensions must be positive")
        self.keymap = default_keymap() if keymap is None else keymap
        self._metadata_sensor = metadata_sensor or WindowsMetadataSensor(self.keymap)
        self._screen_width = screen_width
        self._screen_height = screen_height
        self._monotonic = monotonic
        self._lock = threading.Lock()
        self._pressed_vks: set[int] = set()
        self.callback_errors = 0
        self._mouse_dx = 0.0
        self._mouse_dy = 0.0
        self._last_mouse_x: float | None = None
        self._last_mouse_y: float | None = None
        self._left_pressed = False
        self._right_pressed = False
        self._last_sample_time = monotonic()
        self._callbacks: SensorCallbacks | None = None
        self._simulation: SimulationGate | None = None
        self._keyboard_module = None
        self._mouse_module = None
        self._keyboard_listener = None
        self._mouse_listener = None

    def start(self, callbacks: SensorCallbacks, simulation: SimulationGate) -> None:
        if self._keyboard_listener is not None:
            raise RuntimeError("sensor adapter is already started")
        try:
            from pynput import keyboard, mouse
        except ImportError as exc:
            raise RuntimeError("pynput is required to start the live sensor adapter") from exc

        self._callbacks = callbacks
        self._simulation = simulation
        self._keyboard_module = keyboard
        self._mouse_module = mouse
        self._keyboard_listener = keyboard.Listener(
            on_press=self._on_press,
            on_release=self._on_release,
        )
        self._mouse_listener = mouse.Listener(
            on_click=self._on_click,
            on_move=self._on_move,
        )
        try:
            self._keyboard_listener.start()
            self._mouse_listener.start()
        except Exception:
            self.stop()
            raise

    def stop(self) -> None:
        keyboard_listener = self._keyboard_listener
        mouse_listener = self._mouse_listener
        self._keyboard_listener = None
        self._mouse_listener = None
        listeners = tuple(
            listener
            for listener in (keyboard_listener, mouse_listener)
            if listener is not None
        )
        for listener in listeners:
            listener.stop()
        for listener in listeners:
            if listener is not threading.current_thread() and listener.is_alive():
                listener.join(timeout=1.0)

    def sample(self) -> tuple[float, ...]:
        sampled_at = self._monotonic()
        elapsed = max(sampled_at - self._last_sample_time, 0.001)
        self._last_sample_time = sampled_at
        with self._lock:
            pressed = set(self._pressed_vks)
            raw_dx, raw_dy = self._mouse_dx, self._mouse_dy
            self._mouse_dx = 0.0
            self._mouse_dy = 0.0
            left_pressed = self._left_pressed
            right_pressed = self._right_pressed

        pressed_vks = {normalize_virtual_key(code) for code in pressed}
        keyboard_vector = [1.0 if code in pressed_vks else 0.0 for code in self.keymap.tracked_vks]
        mouse_vector = [
            math.tanh((raw_dx / self._screen_width) / elapsed),
            math.tanh((raw_dy / self._screen_height) / elapsed),
            1.0 if left_pressed else 0.0,
            1.0 if right_pressed else 0.0,
        ]
        caps_lock, ime_hangul = self._metadata_sensor.read()
        values = keyboard_vector + mouse_vector + [caps_lock, ime_hangul]
        if len(values) != 17:
            raise ValueError("sensor adapter produced an invalid 17-value observation")
        observation: list[float] = []
        for value in values:
            if isinstance(value, bool) or not isinstance(value, Real):
                raise ValueError("sensor values must be finite real numbers")
            numeric_value = float(value)
            if not math.isfinite(numeric_value):
                raise ValueError("sensor values must be finite real numbers")
            observation.append(numeric_value)
        return tuple(observation)

    @staticmethod
    def _virtual_key(key: object) -> int | None:
        virtual_key = getattr(key, "vk", None)
        if virtual_key is None and hasattr(key, "value"):
            virtual_key = getattr(key.value, "vk", None)
        return virtual_key

    @staticmethod
    def _key_name(key: object) -> str | None:
        name = getattr(key, "name", None)
        if isinstance(name, str):
            return name
        char = getattr(key, "char", None)
        return char if isinstance(char, str) else None

    def _key_virtual_code(self, key: object) -> int | None:
        key_name = self._key_name(key)
        if key_name is not None:
            try:
                return key_to_vk(key_name)
            except (TypeError, ValueError):
                pass
        virtual_key = self._virtual_key(key)
        if isinstance(virtual_key, int) and not isinstance(virtual_key, bool):
            return virtual_key
        return None

    def _on_press(self, key: object) -> None:
        virtual_key = self._key_virtual_code(key)
        if virtual_key is not None:
            with self._lock:
                already_pressed = virtual_key in self._pressed_vks
                self._pressed_vks.add(virtual_key)
        else:
            already_pressed = False

        callbacks = self._callbacks
        if callbacks is None:
            return
        normalized_key = None if virtual_key is None else normalize_virtual_key(virtual_key)
        if normalized_key == self.keymap.arm_toggle_vk:
            if not already_pressed:
                self._safe_callback(callbacks.on_arm_toggle)
            return
        if normalized_key == self.keymap.shutdown_vk:
            if not already_pressed:
                self._safe_callback(callbacks.on_shutdown)
            return
        simulation = self._simulation
        if not already_pressed and simulation is not None and not simulation.is_suppressing():
            self._safe_callback(callbacks.on_human_input)

    def _on_release(self, key: object) -> None:
        virtual_key = self._key_virtual_code(key)
        if virtual_key is not None:
            with self._lock:
                self._pressed_vks.discard(virtual_key)

    def _safe_callback(self, callback: Callable[[], object]) -> None:
        try:
            callback()
        except Exception:
            self.callback_errors += 1

    def _on_move(self, x: float, y: float) -> None:
        with self._lock:
            if self._last_mouse_x is not None and self._last_mouse_y is not None:
                self._mouse_dx += x - self._last_mouse_x
                self._mouse_dy += y - self._last_mouse_y
            self._last_mouse_x, self._last_mouse_y = x, y

    def _on_click(self, x: float, y: float, button: object, pressed: bool) -> None:
        mouse_module = self._mouse_module
        if mouse_module is None:
            return
        with self._lock:
            if button == mouse_module.Button.left:
                self._left_pressed = pressed
            elif button == mouse_module.Button.right:
                self._right_pressed = pressed

        callbacks = self._callbacks
        simulation = self._simulation
        if pressed and callbacks is not None and simulation is not None and not simulation.is_suppressing():
            self._safe_callback(callbacks.on_human_input)


class PynputControllerAdapter:
    """Named action capability that translates actions to pynput key taps."""

    def __init__(
        self,
        controller: object | None = None,
        keyboard_module: object | None = None,
        sleeper: Callable[[float], object] = time.sleep,
        keymap: KeymapConfig | None = None,
    ) -> None:
        if controller is None:
            try:
                from pynput import keyboard
            except ImportError as exc:
                raise RuntimeError("pynput is required to create the live controller adapter") from exc
            controller = keyboard.Controller()
            if keyboard_module is None:
                keyboard_module = keyboard
        self._controller = controller
        self._keyboard_module = keyboard_module
        self._sleeper = sleeper
        self.keymap = default_keymap() if keymap is None else keymap

    def dispatch(
        self,
        action: KinematicAction | str,
        authorization: ArmedStep,
        attribution_marker: int | None = None,
    ) -> None:
        if not isinstance(authorization, ArmedStep):
            raise PermissionError("action dispatch requires Armed authority")
        authorization.assert_current()
        action_name = action.action_id if isinstance(action, KinematicAction) else action
        if action_name not in ACTIONS:
            raise ValueError(f"unknown action: {action_name}")
        if action_name == "WAIT" or (isinstance(action, KinematicAction) and action.kind == "wait"):
            return
        if isinstance(action, KinematicAction):
            key_name = _resolve_action_key(action, self.keymap)
        elif action_name == "NOISE":
            key_name = random.choice(self.keymap.noise_keys)
        else:
            key_name = self.keymap.action_keys[action_name]
        dwell = action.dwell_duration if isinstance(action, KinematicAction) else 0.08
        if hasattr(self._controller, "press") and hasattr(self._controller, "release"):
            _dispatch_key_chord(
                key_name,
                lambda name: self._controller.press(self._translate_key(name)),
                lambda name: self._controller.release(self._translate_key(name)),
                dwell,
                self._sleeper,
                authorization.assert_current,
            )
        else:
            if len(key_chord_parts(key_name)) > 1:
                raise ValueError("the configured controller does not support modifier chords")
            key = self._translate_key(key_name)
            self._controller.tap(key)

    def _translate_key(self, name: str) -> object:
        if self._keyboard_module is None:
            return name
        pynput_name = key_to_pynput_name(name)
        if len(pynput_name) == 1:
            return pynput_name
        return getattr(self._keyboard_module.Key, pynput_name)
