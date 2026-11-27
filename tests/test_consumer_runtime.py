from __future__ import annotations

import pytest
import time

from adaptive_runner.consumer_runtime import ConsumerRuntimeController
from adaptive_runner.native_backend import build_native_backend


def test_native_consumer_runtime_runs_pauses_resumes_and_stops():
    updates = []
    runtime = ConsumerRuntimeController(build_native_backend(), on_status=updates.append)

    assert runtime.run() == "실행 중"
    assert runtime.pause() == "일시정지"
    assert runtime.pause() == "실행 중"
    runtime.stop()

    assert runtime.status == "중단됨"
    assert updates == ["실행 중", "일시정지", "실행 중", "중단됨"]


@pytest.mark.parametrize(("confirmed", "title"), [(False, "Target"), (True, " ")])
def test_windows_target_fails_closed_without_both_explicit_gates(confirmed, title):
    runtime = ConsumerRuntimeController(build_native_backend())
    runtime.configure_target("windows", title=title, confirmed=confirmed)

    with pytest.raises(RuntimeError, match="확인과 대상 창 제목"):
        runtime.run()

    assert runtime.status == "미확인"
    assert runtime.failure_detail


def test_virtual_target_is_default_and_does_not_construct_os_adapters():
    runtime = ConsumerRuntimeController(build_native_backend())

    assert runtime._target_mode == "virtual"
    assert runtime.run() == "실행 중"
    deadline = time.monotonic() + 2
    while runtime.backend.agent.update_steps == 1 and time.monotonic() < deadline:
        time.sleep(0.02)
    assert runtime.backend.agent.update_steps > 1
    assert runtime._application.integrity_critic is not None
    assert runtime._application.controller.actions
    runtime.configure_keymap(__import__("adaptive_runner.config", fromlist=["default_keymap"]).default_keymap())
    runtime.stop()


def test_windows_adapter_factory_is_called_only_after_both_gates(monkeypatch):
    calls = []
    runtime = ConsumerRuntimeController(
        build_native_backend(),
        windows_adapter_factory=lambda keymap, title, attribution: calls.append((keymap, title, attribution)) or (_Sensor(), _Controller()),
    )
    runtime.configure_target("windows", title="Game", confirmed=False)
    with pytest.raises(RuntimeError):
        runtime.run()
    assert calls == []

    monkeypatch.setattr("adaptive_runner.consumer_runtime.platform.system", lambda: "Windows")
    runtime.configure_target("windows", title="Game", confirmed=True)
    assert runtime.run() == "실행 중"
    assert calls and calls[0][1] == "Game" and calls[0][2] is not None
    runtime.stop()


def test_consumer_windows_factory_and_application_share_attribution(monkeypatch):
    from types import SimpleNamespace
    from adaptive_runner.adapters import Win32ControllerAdapter, Win32SensorAdapter

    class InputApi:
        def foreground_title(self): return "Game"
        def key(self, *_args): pass
        def move(self, *_args): pass

    class SensorApi:
        def run(self, keyboard, mouse, ready): self.keyboard, self.mouse = keyboard, mouse; ready.set()
        def stop(self): pass
        def read_context(self): return {"focus_valid": True, "screen_bounds_valid": True}

    captured = {}
    def factory(keymap, title, attribution):
        sensor = Win32SensorAdapter(SensorApi(), attribution=attribution, keymap=keymap)
        controller = Win32ControllerAdapter(InputApi(), title, attribution=attribution, keymap=keymap)
        captured["sensor"], captured["controller"] = sensor, controller
        return sensor, controller

    monkeypatch.setattr("adaptive_runner.consumer_runtime.platform.system", lambda: "Windows")
    runtime = ConsumerRuntimeController(build_native_backend(), windows_adapter_factory=factory)
    runtime.configure_target("windows", title="Game", confirmed=True)
    assert runtime.run() == "실행 중"
    assert captured["sensor"].attribution is captured["controller"].attribution
    assert runtime._application.attribution is captured["controller"].attribution
    runtime.stop()


def test_consumer_waits_for_target_focus_then_dispatches_after_focus_recovers(monkeypatch):
    from adaptive_runner.adapters import Win32ControllerAdapter, Win32SensorAdapter

    class InputApi:
        def __init__(self): self.title, self.actions = "Other", []
        def foreground_title(self): return self.title
        def key(self, key, pressed, marker): self.actions.append((key, pressed, marker))
        def move(self, *_args): pass

    class SensorApi:
        def run(self, keyboard, mouse, ready): self.keyboard = keyboard; ready.set()
        def stop(self): pass
        def read_context(self): return {"focus_valid": True, "screen_bounds_valid": True}

    input_api = InputApi()
    def factory(keymap, title, attribution):
        return (
            Win32SensorAdapter(SensorApi(), attribution=attribution, keymap=keymap),
            Win32ControllerAdapter(input_api, title, attribution=attribution, keymap=keymap),
        )

    monkeypatch.setattr("adaptive_runner.consumer_runtime.platform.system", lambda: "Windows")
    runtime = ConsumerRuntimeController(build_native_backend(), windows_adapter_factory=factory)
    runtime.configure_target("windows", title="Game", confirmed=True)
    assert runtime.run() == "실행 중"
    deadline = time.monotonic() + 2
    while runtime.status != "초점 대기" and time.monotonic() < deadline:
        time.sleep(0.02)
    assert runtime.status == "초점 대기"
    assert not runtime._application.breaker.tripped
    assert input_api.actions == []

    input_api.title = "Game"
    deadline = time.monotonic() + 2
    while not input_api.actions and time.monotonic() < deadline:
        time.sleep(0.02)
    assert input_api.actions
    assert runtime.status in {"초점 대기", "실행 중"}
    runtime.stop()


def test_consumer_hook_callbacks_preserve_override_and_shutdown_transitions(monkeypatch):
    from adaptive_runner.adapters import Win32ControllerAdapter, Win32SensorAdapter
    from adaptive_runner.config import key_to_vk

    class InputApi:
        def foreground_title(self): return "Game"
        def key(self, *_args): pass
        def move(self, *_args): pass

    class SensorApi:
        def __init__(self): self.keyboard = None
        def run(self, keyboard, _mouse, ready): self.keyboard = keyboard; ready.set()
        def stop(self): pass
        def read_context(self): return {"focus_valid": True, "screen_bounds_valid": True}

    captured = {}
    def factory(keymap, title, attribution):
        sensor_api = SensorApi()
        captured["api"] = sensor_api
        return (
            Win32SensorAdapter(sensor_api, attribution=attribution, keymap=keymap),
            Win32ControllerAdapter(InputApi(), title, attribution=attribution, keymap=keymap),
        )

    monkeypatch.setattr("adaptive_runner.consumer_runtime.platform.system", lambda: "Windows")
    runtime = ConsumerRuntimeController(build_native_backend(), windows_adapter_factory=factory)
    runtime.configure_target("windows", title="Game", confirmed=True)
    assert runtime.run() == "실행 중"
    captured["api"].keyboard(key_to_vk("a"), True, 0)
    assert runtime.status == "사용자 개입"
    captured["api"].keyboard(key_to_vk("a"), False, 0)
    captured["api"].keyboard(key_to_vk("CAPS_LOCK"), True, 0)
    assert runtime._application.authority.state.name == "HUMAN_TAKEOVER_DEBOUNCE"
    captured["api"].keyboard(key_to_vk("PAUSE"), True, 0)
    assert runtime.status == "중단됨"

    runtime = ConsumerRuntimeController(build_native_backend(), windows_adapter_factory=factory)
    runtime.configure_target("windows", title="Game", confirmed=True)
    assert runtime.run() == "실행 중"
    captured["api"].keyboard(key_to_vk("CAPS_LOCK"), True, 0)
    assert runtime.status == "일시정지"
    captured["api"].keyboard(key_to_vk("CAPS_LOCK"), False, 0)
    captured["api"].keyboard(key_to_vk("CAPS_LOCK"), True, 0)
    assert runtime.status == "실행 중"
    runtime.stop()


class _Sensor:
    def sample(self): return (0.0,) * 17
    def stop(self): pass
    def start(self, *_args): pass


class _Controller:
    def dispatch(self, _action, authorization, **_kwargs): authorization.assert_current()
