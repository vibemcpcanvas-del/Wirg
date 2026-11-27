"""Run the native learner through virtual adapters or an explicitly gated target."""

from __future__ import annotations

import platform
import threading
import time

from .adapters import EventAttribution, SensorCallbacks
from .authority import AuthorityState
from .application import RunnerApplication
from .config import KeymapConfig, default_keymap
from .environment import GameEnv, ObservationStatus, StateObservation
from .integrity_critic import IntegrityCritic
from .presentation import PresentationEvent


class _VirtualSensor:
    def __init__(self):
        self.telemetry = None

    def sample(self):
        return (0.0,) * 17

    def stop(self):
        return None


class _VirtualController:
    def __init__(self):
        self.actions = []

    def dispatch(self, action, authorization, attribution_marker=None):
        authorization.assert_current()
        self.actions.append(action)


class _QuietPresentation:
    def post(self, event: PresentationEvent):
        return None


class _VirtualStateFeeder:
    def __init__(self, clock):
        self._clock = clock

    def read(self):
        return StateObservation(
            (0.0,) * 14,
            max(0.0, self._clock() - 0.001),
            ObservationStatus.VALID,
            task_reward=0.0,
        )


class ConsumerRuntimeController:
    def __init__(self, backend, *, keymap=None, on_status=None, windows_adapter_factory=None,
                 clock=time.monotonic, sleeper=time.sleep):
        self.backend = backend
        self.on_status = on_status or (lambda _status: None)
        self._clock = clock
        self._sleeper = sleeper
        self._windows_adapter_factory = windows_adapter_factory or self._build_windows_adapters
        self._keymap = default_keymap() if keymap is None else keymap
        self._lock = threading.RLock()
        self._step_lock = threading.Lock()
        self._stop = threading.Event()
        self._paused = threading.Event()
        self._worker = None
        self._status = "대기"
        self._failure_detail = ""
        self._target_mode = "virtual"
        self._target_title = ""
        self._confirmed = False
        self._application = None

    @property
    def status(self):
        with self._lock:
            return self._status

    @property
    def failure_detail(self):
        with self._lock:
            return self._failure_detail

    def configure_target(self, mode, *, title="", confirmed=False):
        if mode not in {"virtual", "windows"}:
            raise ValueError("지원하지 않는 실행 대상입니다.")
        with self._lock:
            self._target_mode = mode
            self._target_title = title.strip()
            self._confirmed = bool(confirmed)
            if mode == "windows" and (not self._confirmed or not self._target_title):
                self._set_status("미확인")

    def configure_keymap(self, keymap: KeymapConfig):
        if not isinstance(keymap, KeymapConfig):
            raise TypeError("keymap must be a KeymapConfig")
        with self._lock:
            self._keymap = keymap
            if self._application is not None:
                self._application.keymap = keymap
                self._application.sensor.keymap = keymap
                if hasattr(self._application.controller, "keymap"):
                    self._application.controller.keymap = keymap
                api = getattr(self._application.sensor, "_api", None)
                if hasattr(api, "keymap"):
                    api.keymap = keymap
                api = getattr(self._application.controller, "_api", None)
                if hasattr(api, "keymap"):
                    api.keymap = keymap

    def run(self):
        with self._lock:
            if self._status == "실행 중":
                return self._status
            if self._target_mode == "windows" and (not self._confirmed or not self._target_title):
                message = "Windows 대상 실행에는 확인과 대상 창 제목이 필요합니다."
                self._failure_detail = message
                self._set_status("미확인")
                raise RuntimeError(message)
            if self._target_mode == "windows":
                if platform.system() != "Windows":
                    message = "Windows 대상 실행은 Windows에서만 사용할 수 있습니다."
                    self._failure_detail = message
                    self._set_status("오류")
                    raise RuntimeError(message)
                try:
                    attribution = EventAttribution(self._clock)
                    sensor, controller = self._windows_adapter_factory(
                        self._keymap, self._target_title, attribution,
                    )
                except Exception as exc:
                    self._failure_detail = f"Windows 어댑터 설정 실패: {type(exc).__name__}: {exc}"
                    self._set_status("오류")
                    raise RuntimeError(self._failure_detail) from exc
            else:
                sensor, controller = _VirtualSensor(), _VirtualController()

            app = RunnerApplication(
                sensor=sensor,
                controller=controller,
                presentation=_QuietPresentation(),
                state_feeder=_VirtualStateFeeder(self._clock),
                environment=GameEnv(),
                agent=self.backend.agent,
                behavior_model=self.backend.behavior_model,
                integrity_critic=IntegrityCritic(),
                keymap=self._keymap,
                clock=self._clock,
                sleeper=self._sleeper,
            )
            self._application = app
            app.arm()
            if self._target_mode == "windows":
                try:
                    app.sensor.start(
                        SensorCallbacks(self._on_human_input, self._on_arm_toggle, self._on_shutdown),
                        app.simulation,
                    )
                except Exception as exc:
                    app.authority.fail_closed()
                    self._failure_detail = f"Windows 훅 시작 실패: {type(exc).__name__}: {exc}"
                    self._set_status("오류")
                    raise RuntimeError(self._failure_detail) from exc
            self._stop.clear()
            self._paused.clear()
            self._worker = threading.Thread(target=self._run_steps, name="adaptive-consumer", daemon=True)
            self._worker.start()
            self._set_status("실행 중")
            return self._status

    def pause(self):
        with self._lock:
            app = self._application
            if self._status == "실행 중":
                self._paused.set()
                with self._step_lock:
                    app.authority.fail_closed()
                    app._last_transition = None
                self._set_status("일시정지")
            elif self._status == "일시정지":
                self._paused.clear()
                app.arm()
                self._set_status("실행 중")
            return self._status

    def stop(self, *, join=True):
        with self._lock:
            self._stop.set()
            app = self._application
            worker = self._worker
            self._worker = None
            if app is not None:
                with self._step_lock:
                    app.authority.fail_closed()
                    app._stop_requested.set()
                    app.sensor.stop()
            self._set_status("중단됨")
        if join and worker is not None and worker is not threading.current_thread():
            worker.join(timeout=2.0)
            if worker.is_alive():
                raise RuntimeError("소비자 실행 작업을 종료하지 못했습니다.")

    def _run_steps(self):
        app = self._application
        try:
            while not self._stop.is_set():
                if not self._paused.is_set():
                    with self._step_lock:
                        if not self._paused.is_set() and not self._stop.is_set():
                            app.step()
                    if app.diagnostic.startswith("waiting for authorized target focus"):
                        self._queue_terminal_status("초점 대기")
                    elif app.authority.state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE:
                        self._queue_terminal_status("사용자 개입")
                    if app.breaker.tripped:
                        app.authority.fail_closed()
                        self._queue_terminal_status("오류")
                        self._stop.set()
                        break
                self._stop.wait(0.05)
        except Exception as exc:
            app.authority.fail_closed()
            detail = f"실행 중 오류: {type(exc).__name__}: {exc}"
            if "last_error=5" in str(exc):
                detail += " Windows 권한 수준(UIPI) 차이일 가능성이 있습니다."
            with self._lock:
                self._failure_detail = detail
            self._queue_terminal_status("오류")

    def _queue_terminal_status(self, status):
        with self._lock:
            if self._stop.is_set() and status != "오류":
                return
            self._set_status(status)

    @staticmethod
    def _build_windows_adapters(keymap, title, attribution):
        from .adapters import (
            CtypesWin32InputAPI,
            CtypesWin32SensorAPI,
            Win32ControllerAdapter,
            Win32SensorAdapter,
        )

        sensor = Win32SensorAdapter(
            CtypesWin32SensorAPI(keymap=keymap), attribution=attribution, keymap=keymap,
        )
        controller = Win32ControllerAdapter(
            CtypesWin32InputAPI(keymap=keymap), title, attribution=attribution, keymap=keymap,
        )
        return sensor, controller

    def _on_human_input(self):
        app = self._application
        if app is not None:
            app.human_input()
        self._set_status("사용자 개입")

    def _on_arm_toggle(self):
        app = self._application
        if app is None:
            return
        app.toggle_arm()
        self._set_status("실행 중" if app.authority.active else "일시정지")

    def _on_shutdown(self):
        self.stop()

    def _set_status(self, status):
        self._status = status
        self.on_status(status)
