from __future__ import annotations

import threading
from types import SimpleNamespace

import pytest
import torch

from adaptive_runner.adapters import (
    PynputControllerAdapter,
    PynputSensorAdapter,
    SimulationGate,
)
from adaptive_runner.application import RunnerApplication
from adaptive_runner.authority import AuthorityState, ControlAuthority, InvalidTransition
from adaptive_runner.config import ACTIONS, REWARD_MAXIMUM, REWARD_MINIMUM, TIME_SERIES_DIM, TIME_STEPS
from adaptive_runner.environment import GameEnv, ObservationStatus, StateObservation
from adaptive_runner.learning import DualStreamFusionNet, DualStreamOnlineAgent
from adaptive_runner.presentation import PresentationEvent, ThreadSafePresentationQueue


class FakeClock:
    def __init__(self, now: float = 0.0) -> None:
        self.now = now

    def __call__(self) -> float:
        return self.now

    def advance(self, seconds: float) -> None:
        self.now += seconds


class FakeSensor:
    def __init__(self) -> None:
        self.callbacks = None
        self.stopped = 0
        self.samples = 0

    def start(self, callbacks, simulation) -> None:
        self.callbacks = callbacks

    def sample(self):
        self.samples += 1
        return (0.0,) * 17

    def stop(self) -> None:
        self.stopped += 1


class FakeController:
    def __init__(self) -> None:
        self.actions: list[str] = []

    def dispatch(self, action_name: str, authorization) -> None:
        authorization.assert_current()
        self.actions.append(action_name)


class FakeAgent:
    def __init__(self) -> None:
        self.epsilon = 0.99
        self.observations = []
        self.learned = []
        self.saved = 0

    def append_observation(self, values) -> None:
        self.observations.append(tuple(values))

    def get_current_time_series_tensor(self):
        return ((0.0,) * 17,) * 20

    def choose_action(self, state, time_series, authorization) -> int:
        authorization.assert_current()
        return ACTIONS.index("WAIT")

    def online_learn(self, state, series, action, reward, next_state, next_series, authorization) -> None:
        authorization.assert_current()
        self.learned.append((action, reward))

    def save_model(self) -> None:
        self.saved += 1


class FakePresentation:
    def __init__(self) -> None:
        self.events = []

    def post(self, event) -> None:
        self.events.append(event)

    def run(self) -> None:
        return None


def test_environment_rejects_invalid_raw_state_without_mutating_it():
    env = GameEnv()
    env.update_raw_state(range(14))
    original = env.get_state_values()

    invalid_states = (
        [0.0] * 13,
        [0.0] * 15,
        [0.0] * 13 + [float("nan")],
        [0.0] * 13 + [float("inf")],
        [0.0] * 13 + ["1"],
    )
    for invalid in invalid_states:
        with pytest.raises(ValueError):
            env.update_raw_state(invalid)
        assert env.get_state_values() == original


def test_network_preserves_dimensions_and_fails_closed_on_bad_model_inputs():
    network = DualStreamFusionNet()
    assert network.state_brain[0].in_features == 14
    assert network.time_brain.input_size == 17
    assert network.fusion_head[-1].out_features == 10
    assert tuple(network(torch.zeros(1, 14), torch.zeros(1, 20, 17)).shape) == (1, 10)

    invalid_states = (torch.zeros(13), torch.tensor([0.0] * 13 + [float("nan")]))
    for state in invalid_states:
        with pytest.raises(ValueError):
            network(state, torch.zeros(TIME_STEPS, TIME_SERIES_DIM))
    with pytest.raises(ValueError):
        network(torch.zeros(14), torch.zeros(19, TIME_SERIES_DIM))
    with pytest.raises(ValueError):
        network(torch.zeros(2, 14), torch.zeros(1, TIME_STEPS, TIME_SERIES_DIM))
    with pytest.raises(ValueError):
        network(torch.zeros(14), torch.tensor([[0.0] * 17] * 19 + [[float("inf")] * 17]))
    with pytest.raises(ValueError, match="after conversion"):
        network(torch.full((14,), 1.0e300, dtype=torch.float64), torch.zeros(TIME_STEPS, TIME_SERIES_DIM))


def test_authority_transitions_and_invalid_arm_fail_closed():
    clock = FakeClock()
    authority = ControlAuthority(clock)
    assert authority.state is AuthorityState.DISARMED
    authority.arm()
    assert authority.active
    with pytest.raises(InvalidTransition):
        authority.arm()
    assert authority.state is AuthorityState.DISARMED

    authority.arm()
    assert authority.active
    assert authority.human_input() is True
    assert authority.state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
    clock.advance(4.0)
    authority.advance()
    assert authority.state is AuthorityState.HANDOFF_COOLDOWN
    clock.advance(0.5)
    authority.advance()
    assert authority.state is AuthorityState.ARMED


def test_debounce_restarts_and_human_input_during_cooldown_revokes_authority():
    clock = FakeClock()
    authority = ControlAuthority(clock)
    authority.arm()
    authority.human_input()
    clock.advance(3.0)
    authority.human_input()
    clock.advance(4.0)
    authority.advance()
    assert authority.state is AuthorityState.HANDOFF_COOLDOWN
    authority.human_input()
    assert authority.state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
    assert not authority.active


def test_delayed_timer_poll_preserves_a_full_handoff_cooldown():
    clock = FakeClock()
    authority = ControlAuthority(clock)
    authority.arm()
    authority.human_input()
    clock.advance(8.0)
    authority.advance()
    assert authority.state is AuthorityState.HANDOFF_COOLDOWN
    clock.advance(0.499)
    authority.advance()
    assert authority.state is AuthorityState.HANDOFF_COOLDOWN
    clock.advance(0.001)
    authority.advance()
    assert authority.state is AuthorityState.ARMED


def test_authorized_step_token_is_required_and_only_exists_while_armed():
    clock = FakeClock()
    authority = ControlAuthority(clock)
    with authority.authorized_step() as token:
        assert token is None
    authority.arm()
    with authority.authorized_step() as token:
        assert token is not None
        token.assert_current()
    with pytest.raises(PermissionError):
        token.assert_current()


@pytest.mark.parametrize("initial_state", ["disarmed", "armed", "debounce", "cooldown"])
def test_shutdown_checkpoints_once_from_every_nonterminal_state(initial_state):
    clock = FakeClock()
    authority = ControlAuthority(clock)
    saves: list[str] = []
    if initial_state in {"armed", "debounce", "cooldown"}:
        authority.arm()
    if initial_state in {"debounce", "cooldown"}:
        authority.human_input()
    if initial_state == "cooldown":
        clock.advance(4.0)
        authority.advance()
    authority.shutdown(lambda: saves.append("saved"))
    authority.shutdown(lambda: saves.append("unexpected"))
    assert authority.state is AuthorityState.SHUTDOWN_CHECKPOINT
    assert not authority.active
    assert saves == ["saved"]
    with pytest.raises(InvalidTransition):
        authority.arm()


def test_shutdown_remains_terminal_when_checkpoint_save_fails():
    authority = ControlAuthority(FakeClock())
    with pytest.raises(OSError, match="disk unavailable"):
        authority.shutdown(lambda: (_ for _ in ()).throw(OSError("disk unavailable")))
    assert authority.state is AuthorityState.SHUTDOWN_CHECKPOINT
    with pytest.raises(InvalidTransition):
        authority.arm()


def test_online_agent_preserves_td0_hyperparameters_and_requires_authority(tmp_path):
    agent = DualStreamOnlineAgent(checkpoint_path=tmp_path / "model.pth")
    assert agent.epsilon == pytest.approx(0.99)
    assert agent.epsilon_decay == pytest.approx(0.99995)
    assert agent.epsilon_min == pytest.approx(0.05)
    assert agent.action_dim == len(ACTIONS) == 10
    with pytest.raises(PermissionError):
        agent.choose_action(torch.zeros(14), torch.zeros(20, 17), None)
    with pytest.raises(PermissionError):
        agent.online_learn(torch.zeros(14), torch.zeros(20, 17), 0, 0.0, torch.zeros(14), torch.zeros(20, 17), None)


def test_checkpoint_load_uses_safe_mode_and_validates_schema(tmp_path, monkeypatch):
    checkpoint = tmp_path / "valid.pth"
    source = DualStreamOnlineAgent(checkpoint_path=tmp_path / "missing.pth")
    torch.save(source.q_net.state_dict(), checkpoint)
    load_calls = []
    original_load = torch.load

    def tracked_load(path, **kwargs):
        load_calls.append(kwargs.copy())
        return original_load(path, **kwargs)

    monkeypatch.setattr(torch, "load", tracked_load)
    loaded = DualStreamOnlineAgent(checkpoint_path=checkpoint)
    assert load_calls == [{"map_location": "cpu", "weights_only": True}]
    assert loaded.epsilon == pytest.approx(0.99)

    malformed = tmp_path / "malformed.pth"
    torch.save({"wrong": torch.zeros(1)}, malformed)
    with pytest.raises((ValueError, RuntimeError)):
        DualStreamOnlineAgent(checkpoint_path=malformed)

    unchanged = DualStreamOnlineAgent(checkpoint_path=tmp_path / "another-missing.pth")
    before = {name: value.clone() for name, value in unchanged.q_net.state_dict().items()}
    unchanged.checkpoint_path = malformed
    with pytest.raises(ValueError):
        unchanged.load_model()
    assert all(torch.equal(value, unchanged.q_net.state_dict()[name]) for name, value in before.items())


def test_agent_checkpoint_save_is_atomic_and_roundtrips(tmp_path):
    checkpoint = tmp_path / "runner.pth"
    agent = DualStreamOnlineAgent(checkpoint_path=checkpoint)
    agent.save_model()

    assert checkpoint.is_file()
    assert [path for path in tmp_path.iterdir() if path.suffix == ".tmp"] == []
    restored = DualStreamOnlineAgent(checkpoint_path=checkpoint)
    assert all(
        torch.equal(value, restored.q_net.state_dict()[name])
        for name, value in agent.q_net.state_dict().items()
    )


def test_sensor_simulation_gate_is_synchronized_and_recovers_on_error():
    gate = SimulationGate()
    observed: list[bool] = []

    def listener() -> None:
        observed.append(gate.is_suppressing())

    with gate.suppressing():
        worker = threading.Thread(target=listener)
        worker.start()
        worker.join()
        assert gate.is_suppressing()
    assert observed == [True]
    assert not gate.is_suppressing()
    with pytest.raises(RuntimeError):
        with gate.suppressing():
            raise RuntimeError("controller failed")
    assert not gate.is_suppressing()


def test_injected_sensor_and_controller_capabilities_need_no_pynput_runtime():
    class Metadata:
        def read(self):
            return 1.0, 0.0

    times = iter((10.0, 10.1, 10.2))
    sensor = PynputSensorAdapter(metadata_sensor=Metadata(), monotonic=lambda: next(times))
    assert len(sensor.sample()) == 17
    assert sensor.sample()[-2:] == (1.0, 0.0)

    class RecordingController:
        def __init__(self):
            self.keys = []

        def tap(self, key):
            self.keys.append(key)

    keyboard_module = SimpleNamespace(
        Key=SimpleNamespace(up="up", left="left", right="right", page_down="page-down")
    )
    recording_controller = RecordingController()
    controller = PynputControllerAdapter(recording_controller, keyboard_module)
    authority = ControlAuthority(FakeClock())
    with pytest.raises(PermissionError):
        controller.dispatch("WAIT", None)
    authority.arm()
    with authority.authorized_step() as authorization:
        controller.dispatch("WAIT", authorization)
        controller.dispatch("TURN_LEFT", authorization)
    assert recording_controller.keys == ["left"]

    injected_only = RecordingController()
    with authority.authorized_step() as authorization:
        PynputControllerAdapter(injected_only).dispatch("TURN_RIGHT", authorization)
    assert injected_only.keys == ["RIGHT"]


def test_sensor_shutdown_stops_and_joins_injected_listener_handles():
    class ListenerHandle:
        def __init__(self) -> None:
            self.stopped = False
            self.joined = False

        def stop(self) -> None:
            self.stopped = True

        def is_alive(self) -> bool:
            return True

        def join(self, timeout: float) -> None:
            assert timeout == 1.0
            self.joined = True

    sensor = PynputSensorAdapter(metadata_sensor=SimpleNamespace(read=lambda: (0.0, 0.0)))
    keyboard_listener = ListenerHandle()
    mouse_listener = ListenerHandle()
    sensor._keyboard_listener = keyboard_listener
    sensor._mouse_listener = mouse_listener
    sensor.stop()
    assert keyboard_listener.stopped and keyboard_listener.joined
    assert mouse_listener.stopped and mouse_listener.joined


def test_presentation_queue_delivers_worker_events_only_when_ui_thread_drains():
    scheduler = ThreadSafePresentationQueue()
    received: list[PresentationEvent] = []
    worker = threading.Thread(target=lambda: scheduler.post(PresentationEvent("status", {"active": True})))
    worker.start()
    worker.join()
    assert received == []
    scheduler.drain(received.append)
    assert received == [PresentationEvent("status", {"active": True})]

    errors: list[BaseException] = []

    def drain_from_worker() -> None:
        try:
            scheduler.drain(received.append)
        except BaseException as exc:
            errors.append(exc)

    worker = threading.Thread(target=drain_from_worker)
    worker.start()
    worker.join()
    assert len(errors) == 1
    assert isinstance(errors[0], RuntimeError)
    assert "UI thread" in str(errors[0])


def test_application_dispatch_and_learning_are_limited_to_authorized_armed_steps():
    clock = FakeClock(100.0)
    sensor = FakeSensor()
    controller = FakeController()
    agent = FakeAgent()
    application = RunnerApplication(
        sensor=sensor,
        controller=controller,
        presentation=FakePresentation(),
        state_feeder=SimpleNamespace(read=lambda: (0.0,) * 14),
        agent=agent,
        clock=clock,
        sleeper=lambda seconds: None,
    )

    application.step()
    assert controller.actions == []
    assert agent.learned == []

    application.arm()
    application.step()
    assert [action.action_id for action in controller.actions] == ["WAIT"]
    assert agent.learned == []

    clock.advance(0.05)
    application.step()
    assert agent.learned == []

    application.human_input()
    clock.advance(4.0)
    application.step()
    assert application.authority.state is AuthorityState.HANDOFF_COOLDOWN
    assert [action.action_id for action in controller.actions] == ["WAIT"]
    assert agent.learned == []

    clock.advance(0.5)
    application.step()
    assert application.authority.state is AuthorityState.ARMED
    assert [action.action_id for action in controller.actions] == ["WAIT", "WAIT"]
    assert agent.learned == []

    application.shutdown()
    application.shutdown()
    assert agent.saved == 1
    assert application.authority.state is AuthorityState.SHUTDOWN_CHECKPOINT
    assert application.step() is False


def test_invalid_state_feeder_fails_closed_before_dispatch_or_learning():
    application = RunnerApplication(
        sensor=FakeSensor(),
        controller=FakeController(),
        presentation=FakePresentation(),
        state_feeder=SimpleNamespace(read=lambda: [0.0] * 13 + [float("nan")]),
        agent=FakeAgent(),
        clock=FakeClock(),
        sleeper=lambda seconds: None,
    )
    application.arm()
    with pytest.raises(ValueError):
        application.step()
    assert application.authority.state is AuthorityState.DISARMED
    assert application.controller.actions == []
    assert application.agent.learned == []


@pytest.mark.parametrize(
    ("score_change", "expected_reward"),
    [(50.0, REWARD_MAXIMUM), (-50.0, REWARD_MINIMUM)],
)
def test_application_clips_online_reward_to_the_characterized_range(score_change, expected_reward):
    env = GameEnv()
    agent = FakeAgent()
    clock = FakeClock(10.0)
    application = RunnerApplication(
        sensor=FakeSensor(),
        controller=FakeController(),
        presentation=FakePresentation(),
        state_feeder=SimpleNamespace(read=lambda: StateObservation((0.0,) * 14, clock.now, ObservationStatus.VALID, score_change)),
        environment=env,
        agent=agent,
        clock=clock,
        sleeper=lambda seconds: None,
    )
    application.arm()
    application.step()
    clock.advance(0.05)
    application.step()
    assert agent.learned[0][1] == expected_reward


def test_manually_disarmed_steps_do_not_dispatch_or_learn():
    clock = FakeClock(20.0)
    sensor = FakeSensor()
    controller = FakeController()
    agent = FakeAgent()
    application = RunnerApplication(
        sensor=sensor,
        controller=controller,
        presentation=FakePresentation(),
        state_feeder=SimpleNamespace(read=lambda: (0.0,) * 14),
        agent=agent,
        clock=clock,
        sleeper=lambda seconds: None,
    )
    application.arm()
    application.step()
    application.disarm()
    clock.advance(0.05)
    application.step()
    assert [action.action_id for action in controller.actions] == ["WAIT"]
    assert agent.learned == []


def test_human_takeover_revokes_an_in_flight_authorization_without_waiting():
    authority = ControlAuthority(FakeClock())
    authority.arm()
    step_entered = threading.Event()
    release_step = threading.Event()
    human_started = threading.Event()
    takeover_finished = threading.Event()
    completed_actions: list[str] = []
    invalidated: list[bool] = []

    def authorized_action() -> None:
        with authority.authorized_step() as authorization:
            step_entered.set()
            assert release_step.wait(timeout=2.0)
            try:
                authorization.assert_current()
            except PermissionError:
                invalidated.append(True)
            else:
                completed_actions.append("authorized")

    def human_takeover() -> None:
        human_started.set()
        authority.human_input()
        takeover_finished.set()

    action_thread = threading.Thread(target=authorized_action)
    action_thread.start()
    assert step_entered.wait(timeout=2.0)
    human_thread = threading.Thread(target=human_takeover)
    human_thread.start()
    assert human_started.wait(timeout=2.0)
    assert takeover_finished.wait(timeout=0.05)
    release_step.set()
    action_thread.join(timeout=2.0)
    human_thread.join(timeout=2.0)

    assert not action_thread.is_alive()
    assert not human_thread.is_alive()
    assert takeover_finished.is_set()
    assert completed_actions == []
    assert invalidated == [True]
    assert authority.state is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
    with authority.authorized_step() as authorization:
        assert authorization is None
