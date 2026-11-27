from __future__ import annotations

import json
import math
import subprocess
import sys
import threading
from types import SimpleNamespace

import pytest
import torch

from adaptive_runner.adapters import (
    CtypesWin32InputAPI,
    CtypesWin32SensorAPI,
    EventAttribution,
    InputTelemetryBuffer,
    KinematicAction,
    PynputSensorAdapter,
    SimulationGate,
    TelemetryContextStateFeeder,
    Win32ControllerAdapter,
    Win32SensorAdapter,
)
from adaptive_runner.authority import AuthorityState, ControlAuthority
from adaptive_runner.behavior_model import BehaviorModel, BehaviorSample, evaluate_held_out, split_by_group
from adaptive_runner.environment import GameEnv, ObservationStatus, StateObservation
from adaptive_runner.integrity_critic import IntegrityCritic, score_integrity_windows
from adaptive_runner.learning import DualStreamOnlineAgent
from adaptive_runner.application import RunnerApplication


class Clock:
    def __init__(self, now: float = 100.0) -> None:
        self.now = now

    def __call__(self) -> float:
        return self.now

    def advance(self, seconds: float) -> None:
        self.now += seconds


def test_atomic_toggle_and_human_takeover_do_not_wait_for_learning_scope():
    clock = Clock()
    authority = ControlAuthority(clock)
    assert authority.toggle_arm() is AuthorityState.ARMED
    assert authority.toggle_arm() is AuthorityState.DISARMED
    assert authority.toggle_arm() is AuthorityState.ARMED

    entered = threading.Event()
    release = threading.Event()

    def authorized_work() -> None:
        with authority.authorized_step() as token:
            assert token is not None
            entered.set()
            release.wait(1.0)

    worker = threading.Thread(target=authorized_work)
    worker.start()
    assert entered.wait(1.0)
    assert authority.human_input() is True
    assert authority.state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
    release.set()
    worker.join(1.0)
    assert not worker.is_alive()
    assert authority.toggle_arm() is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE


def test_event_attribution_matches_only_a_live_runner_marker():
    clock = Clock()
    attribution = EventAttribution(clock, lifetime=0.5)
    marker = attribution.issue()
    assert attribution.is_runner_event(marker)
    assert attribution.active_markers == 1
    assert not attribution.is_runner_event(marker + 1)
    clock.advance(0.501)
    assert attribution.active_markers == 0
    assert attribution.is_runner_event(marker)


def test_telemetry_context_feeder_emits_finite_bounded_timestamped_features():
    clock = Clock()
    telemetry = InputTelemetryBuffer(capacity=16)
    feeder = TelemetryContextStateFeeder(telemetry, clock=clock)
    telemetry.record("key_down", 99.0, key="a")
    telemetry.record("key_up", 99.2, key="a")
    telemetry.record("action", 99.5, action_id="TURN_LEFT", velocity=0.4, jerk=0.2)
    telemetry.record("action", 100.0, action_id="TURN_LEFT", velocity=0.6, jerk=0.4)
    feeder.update_context(focus_valid=True, screen_bounds_valid=True, caps_lock=False, ime=False)

    observation = feeder.read()
    assert isinstance(observation, StateObservation)
    assert observation.status is ObservationStatus.VALID
    assert len(observation.values) == 14
    assert all(math.isfinite(value) and -1.0 <= value <= 1.0 for value in observation.values)
    assert observation.timestamp == 100.0
    assert observation.values[0] > 0.0
    assert observation.values[2] == pytest.approx(0.2)
    assert observation.values[3] == pytest.approx(0.0)
    assert json.loads(telemetry.to_jsonl().splitlines()[0])["event"] == "key_down"


def test_state_observation_status_and_external_staleness_fail_closed(tmp_path):
    from adaptive_runner.adapters import JsonlStateSource, ExternalStateFeeder

    source_path = tmp_path / "state.jsonl"
    source_path.write_text(json.dumps({"timestamp": 90.0, "state": [0.0] * 14}) + "\n", encoding="utf-8")
    feeder = ExternalStateFeeder(JsonlStateSource(source_path), clock=Clock(), max_age=2.0)
    assert feeder.read().status is ObservationStatus.STALE

    source_path.write_text("{bad json}\n", encoding="utf-8")
    assert feeder.read().status is ObservationStatus.INVALID
    assert StateObservation.missing(100.0).status is ObservationStatus.MISSING


def test_win32_controller_sends_tagged_key_hold_and_relative_pointer():
    class Api:
        def __init__(self) -> None:
            self.calls = []
            self.title = "Authorized Local Test Window"

        def foreground_title(self):
            return self.title

        def key(self, key, pressed, marker):
            self.calls.append(("key", key, pressed, marker))

        def move(self, dx, dy, marker):
            self.calls.append(("move", dx, dy, marker))

    api = Api()
    clock = Clock()
    delays = []
    controller = Win32ControllerAdapter(
        api,
        authorized_window="Authorized Local Test Window",
        attribution=EventAttribution(clock),
        sleeper=delays.append,
    )
    authority = ControlAuthority(clock)
    authority.arm()
    with authority.authorized_step() as token:
        controller.dispatch(KinematicAction("BATTERY", "key", 0.1, 0.4), token)
        controller.dispatch(KinematicAction("POINTER", "pointer", 0.0, 0.1, (3, -2)), token)
    assert [call[:3] for call in api.calls] == [
        ("key", "d", True), ("key", "d", False), ("move", 3, -2)
    ]
    assert api.calls[0][3] == api.calls[1][3]
    assert api.calls[2][3] != api.calls[0][3]
    assert delays == [0.1]


def test_application_reuses_controller_attribution_for_win32_sensor():
    from adaptive_runner.adapters import Win32SensorAdapter

    class Api:
        def foreground_title(self): return "Authorized"
        def key(self, *_args): pass
        def move(self, *_args): pass

    class SensorApi:
        def run(self, _keyboard, _mouse, ready): ready.set()
        def stop(self): pass
        def read_context(self): return {"focus_valid": True, "screen_bounds_valid": True}

    attribution = EventAttribution()
    controller = Win32ControllerAdapter(Api(), "Authorized", attribution=attribution)
    sensor = Win32SensorAdapter(SensorApi())
    application = RunnerApplication(
        sensor=sensor, controller=controller, presentation=SimpleNamespace(post=lambda *_: None),
        agent=DualStreamOnlineAgent(checkpoint_path=None, load_checkpoint=False),
    )

    assert application.attribution is attribution
    assert sensor.attribution is attribution


def test_focus_mismatch_waits_without_breaker_and_recovers_on_next_step():
    class Api:
        def __init__(self): self.title, self.actions = "Other", []
        def foreground_title(self): return self.title
        def key(self, *args): self.actions.append(args)
        def move(self, *args): self.actions.append(args)

    class Sensor:
        def __init__(self): self.attribution = EventAttribution(); self.telemetry = InputTelemetryBuffer()
        def sample(self): return (0.0,) * 17
        def context(self): return {"focus_valid": True, "screen_bounds_valid": True}
        def stop(self): pass

    api = Api()
    clock = Clock()
    controller = Win32ControllerAdapter(api, "Authorized", attribution=EventAttribution())
    sensor = Sensor()
    class Feeder:
        def read(self): return StateObservation((0.0,) * 14, clock(), ObservationStatus.VALID)

    application = RunnerApplication(
        sensor=sensor, controller=controller, presentation=SimpleNamespace(post=lambda *_: None),
        state_feeder=Feeder(), agent=DualStreamOnlineAgent(checkpoint_path=None, load_checkpoint=False), clock=clock,
    )
    application.arm()

    assert application.step() is True
    assert not application.breaker.tripped
    assert api.actions == []
    api.title = "Authorized"
    assert application.step() is True
    assert not application.breaker.tripped
    assert not application.diagnostic.startswith("waiting for authorized target focus")


def test_ctypes_key_payload_has_scan_codes_and_extended_flags_without_map_virtual_key(monkeypatch):
    import ctypes
    from ctypes import wintypes
    from types import SimpleNamespace
    from adaptive_runner.adapters import CtypesWin32InputAPI

    class Function:
        def __init__(self, callback): self.callback = callback; self.argtypes = None; self.restype = None
        def __call__(self, *args): return self.callback(*args)

    sent = []
    user32 = SimpleNamespace(
        GetForegroundWindow=Function(lambda: 1),
        GetWindowTextW=Function(lambda _h, buffer, _n: setattr(buffer, "value", "Authorized") or 9),
        SendInput=Function(lambda _count, pointer, _size: sent.append(pointer._obj) or 1),
    )
    kernel32 = SimpleNamespace()
    monkeypatch.setattr("adaptive_runner.adapters.platform.system", lambda: "Windows")
    monkeypatch.setattr(ctypes, "windll", SimpleNamespace(user32=user32, kernel32=kernel32), raising=False)

    api = CtypesWin32InputAPI()
    api.key("LEFT", True, 1)
    api.key("LEFT", False, 1)
    assert sent[0].ki.wScan > 0 and sent[1].ki.wScan == sent[0].ki.wScan
    assert sent[0].ki.dwFlags & 0x0001
    assert sent[1].ki.dwFlags & 0x0001 and sent[1].ki.dwFlags & 0x0002


def test_win32_sensor_isolates_caps_repeats_and_attributes_only_runner_events():
    class Api:
        def run(self, keyboard_callback, mouse_callback, ready):
            self.keyboard = keyboard_callback
            self.mouse = mouse_callback
            ready.set()

        def stop(self):
            return None

        def read_context(self):
            return {"caps_lock": False, "ime": False, "focus_valid": True, "screen_bounds_valid": True}

    clock = Clock()
    attribution = EventAttribution(clock, lifetime=0.1)
    api = Api()
    sensor = Win32SensorAdapter(api, attribution=attribution, monotonic=clock)
    callbacks = {"toggle": 0, "human": 0, "shutdown": 0}

    def bad_toggle():
        callbacks["toggle"] += 1
        raise RuntimeError("callback isolated")

    sensor.start(
        type("Callbacks", (), {
            "on_human_input": lambda self: callbacks.__setitem__("human", callbacks["human"] + 1),
            "on_arm_toggle": lambda self: bad_toggle(),
            "on_shutdown": lambda self: callbacks.__setitem__("shutdown", callbacks["shutdown"] + 1),
        })(),
        None,
    )
    marker = attribution.issue()
    api.keyboard(0x41, True, marker)
    assert callbacks["human"] == 0
    api.keyboard(0x41, False, marker)
    api.keyboard(0x14, True, 0)
    api.keyboard(0x14, True, 0)
    assert callbacks["toggle"] == 1
    api.keyboard(0x14, False, 0)
    api.keyboard(0x14, True, 0)
    assert callbacks["toggle"] == 2
    api.keyboard(0x41, True, 0)
    assert callbacks["human"] == 1
    assert sensor.callback_errors == 2
    assert len(sensor.sample()) == 17
    sensor.stop()


def test_win32_sensor_records_scan_code_and_extended_hook_metadata():
    class Api:
        def run(self, keyboard_callback, _mouse_callback, ready):
            self.keyboard = keyboard_callback
            ready.set()
        def stop(self): pass
        def read_context(self):
            return {"caps_lock": False, "ime": False, "focus_valid": True, "screen_bounds_valid": True}

    sensor = Win32SensorAdapter(Api(), monotonic=lambda: 1.0)
    sensor.start(SimpleNamespace(on_human_input=lambda: None, on_arm_toggle=lambda: None, on_shutdown=lambda: None), None)
    sensor._api.keyboard(0x25, True, 0, 0x4B, 0x01)
    row = sensor.telemetry.events()[-1].values
    assert row["scan_code"] == 0x4B and row["extended"] is True
    sensor.stop()


def test_win32_hook_setup_failure_is_reported_distinctly():
    from adaptive_runner.adapters import Win32HookError

    class Api:
        def run(self, *_args): raise OSError("access denied")
        def stop(self): pass
        def read_context(self): return {"focus_valid": True, "screen_bounds_valid": True}

    sensor = Win32SensorAdapter(Api())
    with pytest.raises(Win32HookError, match="could not be installed"):
        sensor.start(SimpleNamespace(on_human_input=lambda: None, on_arm_toggle=lambda: None, on_shutdown=lambda: None), None)


def test_pynput_mouse_listener_isolates_callback_exceptions():
    from types import SimpleNamespace

    def failing_callback():
        raise RuntimeError("isolated callback failure")

    sensor = PynputSensorAdapter(metadata_sensor=SimpleNamespace(read=lambda: (0.0, 0.0)))
    sensor._callbacks = SimpleNamespace(on_human_input=failing_callback)
    sensor._simulation = SimulationGate()
    sensor._mouse_module = SimpleNamespace(Button=SimpleNamespace(left=object(), right=object()))
    sensor._on_click(0, 0, sensor._mouse_module.Button.left, True)
    assert sensor.callback_errors == 1


def test_win32_ctypes_declare_pointer_safe_prototypes_and_preserve_input_markers(monkeypatch):
    import ctypes
    from ctypes import wintypes
    from types import SimpleNamespace

    class Function:
        def __init__(self, callback):
            self.callback = callback
            self.argtypes = None
            self.restype = None
            self.calls = []

        def __call__(self, *args):
            self.calls.append(args)
            return self.callback(*args)

    sent_inputs = []
    handle = 0x1234567887654321

    def set_title(_handle, buffer, _size):
        buffer.value = "Authorized Local Test Window"
        return len(buffer.value)

    def get_cursor(pointer):
        pointer._obj.x = 120
        pointer._obj.y = 240
        return 1

    def send_input(_count, pointer, _size):
        sent_inputs.append(pointer._obj)
        return 1

    user32 = SimpleNamespace(**{
        "GetForegroundWindow": Function(lambda: handle),
        "GetWindowTextW": Function(set_title),
        "GetAsyncKeyState": Function(lambda key: -0x8000 if key == 0x57 else 0),
        "GetCursorPos": Function(get_cursor),
        "GetKeyState": Function(lambda key: 1 if key == 0x14 else 0),
        "GetSystemMetrics": Function(lambda axis: 1920 if axis == 0 else 1080),
        "SendInput": Function(send_input),
        "SetWindowsHookExW": Function(lambda *_args: 1),
        "UnhookWindowsHookEx": Function(lambda *_args: 1),
        "CallNextHookEx": Function(lambda *_args: 1),
        "PeekMessageW": Function(lambda *_args: 1),
        "GetMessageW": Function(lambda *_args: 0),
        "PostThreadMessageW": Function(lambda *_args: 1),
        "TranslateMessage": Function(lambda *_args: 1),
        "DispatchMessageW": Function(lambda *_args: 1),
    })
    kernel32 = SimpleNamespace(
        GetModuleHandleW=Function(lambda _name: 1),
        GetCurrentThreadId=Function(lambda: 10),
    )
    monkeypatch.setattr("adaptive_runner.adapters.platform.system", lambda: "Windows")
    monkeypatch.setattr(ctypes, "windll", SimpleNamespace(user32=user32, kernel32=kernel32), raising=False)

    controller = CtypesWin32InputAPI()
    assert controller.foreground_title() == "Authorized Local Test Window"
    assert user32.GetWindowTextW.calls[0][0] == handle
    controller.key("a", True, 0xAD00000000000001)
    controller.move(3, -2, 0xAD00000000000002)
    assert user32.GetForegroundWindow.restype is wintypes.HWND
    assert user32.GetWindowTextW.argtypes == (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
    assert user32.SendInput.restype is wintypes.UINT
    assert len(sent_inputs) == 2
    assert sent_inputs[0].ki.dwExtraInfo == 0xAD00000000000001
    assert sent_inputs[1].mi.dwExtraInfo == 0xAD00000000000002

    sensor_api = CtypesWin32SensorAPI()
    context = sensor_api.read_context()
    assert context["foreground_title"] == "Authorized Local Test Window"
    assert context["caps_lock"] is True
    assert context["ime"] is False
    assert context["pressed_vks"] == (0x57,)
    assert context["screen_bounds_valid"] is True
    assert user32.GetAsyncKeyState.argtypes == (ctypes.c_int,)
    assert user32.GetAsyncKeyState.restype is ctypes.c_short
    assert user32.GetCursorPos.restype is wintypes.BOOL
    assert user32.GetKeyState.restype is ctypes.c_short
    sensor = Win32SensorAdapter(sensor_api, monotonic=lambda: 100.0)
    assert sensor.sample()[0] == 1.0


def test_compatibility_script_forwards_cli_help_arguments():
    from pathlib import Path

    script = Path(__file__).resolve().parents[1] / "7월 22일.py"
    completed = subprocess.run(
        [sys.executable, "-B", str(script), "--help"],
        capture_output=True,
        text=True,
        check=False,
        timeout=20,
    )
    assert completed.returncode == 0
    assert "--mode {sim,fit,audit,replay,live}" in completed.stdout
    assert completed.stderr == ""


def test_offline_cli_sim_fit_audit_replay_with_checkpoint_candidate(tmp_path, capsys):
    from adaptive_runner.cli import main

    trace = tmp_path / "sim.jsonl"
    held_out_trace = tmp_path / "held-out.jsonl"
    model = tmp_path / "model.json"
    audit = tmp_path / "audit.json"
    replay = tmp_path / "replay.json"
    mechanical = tmp_path / "mechanical.jsonl"
    mechanical_copy = tmp_path / "mechanical-second-session.jsonl"

    assert main(["--mode", "sim", "--steps", "96", "--seed", "13", "--output", str(trace)]) == 0
    assert main(["--mode", "sim", "--steps", "96", "--seed", "14", "--output", str(held_out_trace)]) == 0
    assert main(["--mode", "fit", "--trace", str(trace), "--output", str(model)]) == 0
    action_rows = [
        row for row in map(json.loads, trace.read_text(encoding="utf-8").splitlines())
        if row.get("event") == "action"
    ]
    mechanical_rows = [{**row, "action_id": "TURN_LEFT", "interval": 0.35} for row in action_rows]
    mechanical_text = "".join(json.dumps(row) + chr(10) for row in mechanical_rows)
    mechanical.write_text(mechanical_text, encoding="utf-8")
    mechanical_copy.write_text(mechanical_text, encoding="utf-8")
    assert main([
        "--mode", "audit", "--trace", str(held_out_trace), "--model", str(model),
        "--mechanical-trace", str(mechanical), "--mechanical-trace", str(mechanical_copy),
        "--human-trace", str(held_out_trace), "--output", str(audit),
    ]) == 0

    candidate = DualStreamOnlineAgent(checkpoint_path=tmp_path / "candidate.pth")
    candidate.save_model()
    assert main([
        "--mode", "replay", "--trace", str(held_out_trace), "--model", str(model),
        "--checkpoint-candidate", str(candidate.checkpoint_path), "--output", str(replay),
    ]) == 0
    capsys.readouterr()

    calibration = json.loads(audit.read_text(encoding="utf-8"))["distinguishability"]
    assert calibration["mechanical_windows"] == 6
    assert calibration["human_windows"] == 3
    assert set(calibration["metrics"]) == {"auroc", "auprc", "brier_score", "false_alarm_rate"}
    replay_report = json.loads(replay.read_text(encoding="utf-8"))
    assert replay_report["sampled_actions"] == 96
    assert replay_report["shadow_checkpoint_swaps"][0]["status"] == "shadow_swap_validated"


def test_application_records_authority_lock_wait_jitter():
    class Sensor:
        def start(self, _callbacks, _simulation):
            return None

        def sample(self):
            return (0.0,) * 17

        def stop(self):
            return None

    class Controller:
        def dispatch(self, _action, _authorization, attribution_marker=None):
            return None

    class Presentation:
        def post(self, _event):
            return None

    class Agent:
        epsilon = 0.99

        def append_observation(self, _values):
            return None

        def save_model(self):
            return None

    application = RunnerApplication(Sensor(), Controller(), Presentation(), agent=Agent())
    application.step()
    application.step()
    assert len(application._lock_jitter) == 1
    assert application._lock_jitter[0] >= 0.0


def test_application_rejects_stale_injected_state_and_operator_arm_resets_fault():
    clock = Clock()

    class Sensor:
        def start(self, _callbacks, _simulation):
            return None

        def sample(self):
            return (0.0,) * 17

        def stop(self):
            return None

    class Feeder:
        def read(self):
            return StateObservation((0.0,) * 14, clock.now - 3.0, ObservationStatus.VALID)

    class Controller:
        calls = 0

        def dispatch(self, _action, _authorization, attribution_marker=None):
            self.calls += 1

    class Presentation:
        def post(self, _event):
            return None

    class Agent:
        epsilon = 0.99

        def append_observation(self, _values):
            return None

        def save_model(self):
            return None

    controller = Controller()
    application = RunnerApplication(
        Sensor(), controller, Presentation(), state_feeder=Feeder(),
        agent=Agent(), clock=clock,
    )
    application.arm()
    with pytest.raises(ValueError, match="state observation is stale"):
        application.step()
    assert application.breaker.tripped is True
    assert application.authority.state is AuthorityState.DISARMED
    assert controller.calls == 0

    application._worker_error = RuntimeError("recovered feeder fault")
    application.arm()
    assert application.breaker.tripped is False
    assert application.failure is None
    assert application.authority.state is AuthorityState.ARMED


def test_behavior_model_fits_samples_and_sampling_is_seeded(tmp_path):
    rows = [
        {"event": "action", "timestamp": 1.0, "dwell": 0.1, "interval": 0.3, "velocity": 0.2, "jerk": 0.1, "session": "a", "participant": "p1"},
        {"event": "action", "timestamp": 1.4, "dwell": 0.2, "interval": 0.4, "velocity": 0.4, "jerk": 0.2, "session": "a", "participant": "p1"},
        {"event": "action", "timestamp": 2.0, "dwell": 0.3, "interval": 0.6, "velocity": 0.6, "jerk": 0.3, "session": "b", "participant": "p2"},
    ]
    path = tmp_path / "trace.jsonl"
    path.write_text("".join(json.dumps(row) + "\n" for row in rows), encoding="utf-8")
    model = BehaviorModel.fit([path], seed=13)
    model_path = tmp_path / "model.json"
    model.save(model_path)
    loaded = BehaviorModel.load(model_path, seed=13)
    assert [loaded.sample_action() for _ in range(5)] == [model.sample_action() for _ in range(5)]
    held_out_path = tmp_path / "held-out.jsonl"
    held_out_rows = [
        {**row, "session": f"held-out-{index}", "participant": f"p{index + 3}"}
        for index, row in enumerate(rows)
    ]
    held_out_path.write_text("".join(json.dumps(row) + "\n" for row in held_out_rows), encoding="utf-8")
    result = evaluate_held_out(model, [held_out_path], bootstrap_samples=20, seed=5)
    assert result["sample_count"] == 3
    assert 0.0 <= result["ks_statistic"] <= 1.0
    assert result["quantile_error"] >= 0.0
    assert result["bootstrap_ci"][0] <= result["bootstrap_ci"][1]
    assert set(result["features"]) == {"dwell", "inter_action_interval", "velocity", "jerk"}
    assert all(0.0 <= feature["ks_statistic"] <= 1.0 for feature in result["features"].values())
    with pytest.raises(ValueError, match="sessions overlap"):
        evaluate_held_out(model, [path], bootstrap_samples=20, seed=5)
    training, held_out = split_by_group(model.samples, "session", held_out_fraction=0.5, seed=5)
    assert {sample.session for sample in training}.isdisjoint(sample.session for sample in held_out)
    participant_training, participant_held_out = split_by_group(model.samples, "participant", seed=5)
    assert {sample.participant for sample in participant_training}.isdisjoint(
        sample.participant for sample in participant_held_out
    )
    with pytest.raises(ValueError, match="at least two non-empty"):
        split_by_group([BehaviorSample(0.1, 0.2, 0.3, 0.4)], "session")

    invalid_path = tmp_path / "boolean.jsonl"
    invalid_path.write_text(json.dumps({**rows[0], "dwell": True}) + chr(10), encoding="utf-8")
    with pytest.raises(ValueError, match="invalid behavior trace row"):
        BehaviorModel.fit([invalid_path])


def test_integrity_critic_finds_fixed_cadence_and_entropy_collapse():
    critic = IntegrityCritic(periodic_tolerance=0.005)
    report = critic.analyze({
        "intervals": [0.35] * 20,
        "actions": ["LEFT"] * 20,
        "feeder_statuses": ["VALID"] * 20,
        "lock_jitter": [0.001, 0.001, 0.001],
        "step_jitter": [0.001, 0.001, 0.001],
        "model_values": [0.0, 1.0],
    })
    assert report["periodic_collapse"] is True
    assert report["fixed_035_artifact"] is True
    assert report["entropy_collapse"] is True
    assert report["trip"] is True


def test_windowed_integrity_calibration_reports_binary_metrics():
    mechanical = {"actions": ["LEFT"] * 64, "intervals": [0.35] * 64}
    human = {
        "actions": ["LEFT", "RIGHT", "WAIT", "UP"] * 16,
        "intervals": [0.18 + (index % 7) * 0.037 for index in range(64)],
    }
    mechanical_scores = score_integrity_windows(mechanical, window_size=32)
    human_scores = score_integrity_windows(human, window_size=32)
    assert len(mechanical_scores) == len(human_scores) == 2
    metrics = IntegrityCritic().evaluate_distinguishability(mechanical_scores, human_scores)
    assert metrics["auroc"] == 1.0
    assert metrics["auprc"] == 1.0
    assert metrics["brier_score"] < 0.25
    assert metrics["false_alarm_rate"] == 0.0


def test_average_precision_is_order_independent_for_tied_scores():
    from adaptive_runner.integrity_critic import _average_precision

    assert _average_precision([(0.5, 1), (0.5, 0)]) == pytest.approx(0.5)
    assert _average_precision([(0.5, 0), (0.5, 1)]) == pytest.approx(0.5)
    tied_metrics = IntegrityCritic().evaluate_distinguishability([0.5, 0.5], [0.5, 0.5])
    assert tied_metrics["auprc"] == pytest.approx(0.5)


def test_versioned_checkpoint_roundtrips_training_state_and_shadow_reject_is_atomic(tmp_path):
    checkpoint = tmp_path / "versioned.pth"
    agent = DualStreamOnlineAgent(checkpoint_path=checkpoint)
    agent.epsilon = 0.42
    agent.update_steps = 123
    for parameter in agent.q_net.parameters():
        parameter.grad = torch.zeros_like(parameter)
    agent.optimizer.step()
    agent.save_model()
    restored = DualStreamOnlineAgent(checkpoint_path=checkpoint)
    assert restored.epsilon == pytest.approx(0.42)
    assert restored.update_steps == 123
    assert restored.optimizer.state_dict()["state"]

    before = {name: value.clone() for name, value in restored.q_net.state_dict().items()}
    payload = torch.load(checkpoint, map_location="cpu", weights_only=True)
    payload["model_state"]["state_brain.0.weight"][0, 0] = float("nan")
    with pytest.raises(ValueError):
        restored.validate_checkpoint_candidate(payload)
    assert all(torch.equal(value, restored.q_net.state_dict()[name]) for name, value in before.items())


def test_task_reward_is_not_synthesized_from_ticks_or_human_overrides():
    env = GameEnv()
    assert env.tick(1.0) == 0.0
    env.apply_human_intervention()
    snapshot = env.snapshot()
    assert snapshot.score == 0.0
    assert snapshot.risk_score == 0.0
    assert "human" in snapshot.last_reason.lower()
