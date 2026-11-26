"""Capability-based state, observation, controller, and simulation adapters."""

from __future__ import annotations

import math
import platform
import random
import threading
import time
from contextlib import contextmanager
from dataclasses import dataclass
from numbers import Real
from typing import Callable, Iterator, Protocol, Sequence

from .authority import ArmedStep
from .config import ACTION_KEYS, ACTIONS, NOISE_KEYS, TRACKED_VK_CODES
from .environment import GameEnv, validate_state_values


class StateFeeder(Protocol):
    def read(self) -> Sequence[object]: ...


class SensorAdapter(Protocol):
    def start(self, callbacks: "SensorCallbacks", simulation: "SimulationGate") -> None: ...
    def sample(self) -> Sequence[object]: ...
    def stop(self) -> None: ...


class ControllerAdapter(Protocol):
    def dispatch(self, action_name: str, authorization: ArmedStep) -> None: ...


class MetadataSensor(Protocol):
    def read(self) -> tuple[float, float]: ...


class EnvironmentStateFeeder:
    def __init__(self, environment: GameEnv) -> None:
        self._environment = environment

    def read(self) -> tuple[float, ...]:
        return self._environment.get_state_values()


@dataclass(frozen=True)
class SensorCallbacks:
    on_human_input: Callable[[], object]
    on_arm_toggle: Callable[[], object]
    on_shutdown: Callable[[], object]


class SimulationGate:
    """Lock-protected flag suppressing synthetic input listener callbacks."""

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


class WindowsMetadataSensor:
    """Reads the two Windows lock/input-method metadata capabilities."""

    def read(self) -> tuple[float, float]:
        if platform.system() != "Windows":
            return 0.0, 0.0
        try:
            import ctypes

            user32 = ctypes.windll.user32
            caps_lock = 1.0 if user32.GetKeyState(0x14) & 0x0001 else 0.0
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
    ) -> None:
        if screen_width <= 0 or screen_height <= 0:
            raise ValueError("screen dimensions must be positive")
        self._metadata_sensor = metadata_sensor or WindowsMetadataSensor()
        self._screen_width = screen_width
        self._screen_height = screen_height
        self._monotonic = monotonic
        self._lock = threading.Lock()
        self._pressed_vks: set[int] = set()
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

        keyboard_vector = [1.0 if code in pressed else 0.0 for code in TRACKED_VK_CODES]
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
        return getattr(key, "name", None)

    def _on_press(self, key: object) -> None:
        virtual_key = self._virtual_key(key)
        if virtual_key is not None:
            with self._lock:
                self._pressed_vks.add(virtual_key)

        callbacks = self._callbacks
        if callbacks is None:
            return
        key_name = self._key_name(key)
        if key_name == "caps_lock":
            callbacks.on_arm_toggle()
            return
        if key_name == "pause":
            callbacks.on_shutdown()
            return
        simulation = self._simulation
        if simulation is not None and not simulation.is_suppressing():
            callbacks.on_human_input()

    def _on_release(self, key: object) -> None:
        virtual_key = self._virtual_key(key)
        if virtual_key is not None:
            with self._lock:
                self._pressed_vks.discard(virtual_key)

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
            callbacks.on_human_input()


class PynputControllerAdapter:
    """Named action capability that translates actions to pynput key taps."""

    def __init__(self, controller: object | None = None, keyboard_module: object | None = None) -> None:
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

    def dispatch(self, action_name: str, authorization: ArmedStep) -> None:
        if not isinstance(authorization, ArmedStep):
            raise PermissionError("action dispatch requires Armed authority")
        authorization.assert_current()
        if action_name not in ACTIONS:
            raise ValueError(f"unknown action: {action_name}")
        if action_name == "WAIT":
            return
        if action_name == "NOISE":
            key_name = random.choice(NOISE_KEYS)
        else:
            key_name = ACTION_KEYS[action_name]
        key = self._translate_key(key_name)
        self._controller.tap(key)

    def _translate_key(self, name: str) -> object:
        special_keys = {
            "UP": "up",
            "LEFT": "left",
            "RIGHT": "right",
            "PAGE_DOWN": "page_down",
        }
        special_key = special_keys.get(name)
        if special_key is None:
            return name
        if self._keyboard_module is None:
            return name
        return getattr(self._keyboard_module.Key, special_key)
