from __future__ import annotations

import json

import pytest

from adaptive_runner.adapters import KinematicAction, Win32ControllerAdapter
from adaptive_runner.application import RunnerApplication
from adaptive_runner.authority import ControlAuthority
from adaptive_runner.config import ACTIONS, ACTION_KEYS, NOISE_KEYS, KeymapConfig, default_keymap, load_keymap
from adaptive_runner.environment import ObservationStatus, StateObservation


class Clock:
    now = 0.0

    def __call__(self):
        return self.now


class Agent:
    def __init__(self, preferred, fallback="WAIT"):
        self.epsilon = 0.99
        self.preferred = ACTIONS.index(preferred)
        self.fallback = ACTIONS.index(fallback)
        self.candidates = None

    def append_observation(self, _values):
        pass

    def get_current_time_series_tensor(self):
        return ((0.0,) * 17,) * 20

    def choose_action(self, _state, _series, authorization, allowed_action_indices=None):
        authorization.assert_current()
        self.candidates = allowed_action_indices
        if allowed_action_indices is None or self.preferred in allowed_action_indices:
            return self.preferred
        if self.fallback in allowed_action_indices:
            return self.fallback
        return allowed_action_indices[0]

    def save_model(self):
        pass


def make_app(keymap, *, values=(1.0,) * 14, status=ObservationStatus.VALID, preferred="BATTERY"):
    clock = Clock()

    class Sensor:
        def sample(self):
            return (0.0,) * 17

        def stop(self):
            pass

    class Controller:
        actions = []

        def dispatch(self, action, authorization, attribution_marker=None):
            authorization.assert_current()
            self.actions.append(action)

    class Feeder:
        def read(self):
            return StateObservation(values, clock(), status)

    class Presentation:
        def post(self, _event):
            pass

    controller = Controller()
    agent = Agent(preferred)
    app = RunnerApplication(
        Sensor(), controller, Presentation(), state_feeder=Feeder(), agent=agent,
        clock=clock, keymap=keymap,
    )
    return app, controller, agent, clock


def keymap_with(rules):
    return KeymapConfig.from_mapping({
        **default_keymap().to_mapping(),
        "input_rules": rules,
    })


def test_legacy_keymap_loads_without_rules_and_keeps_default_bindings(tmp_path):
    path = tmp_path / "legacy.json"
    path.write_text(json.dumps({"action_keys": ACTION_KEYS, "noise_keys": NOISE_KEYS}), encoding="utf-8")
    loaded = load_keymap(path)
    assert loaded.input_rules == ()
    assert loaded.action_keys == default_keymap().action_keys
    app, controller, _agent, _clock = make_app(loaded, preferred="BATTERY")
    app.arm()
    app.step()
    assert controller.actions[0].action_id == "BATTERY"
    assert controller.actions[0].key is None


def test_all_conditions_must_match_before_key_restriction_applies():
    keymap = keymap_with([{
        "keys": ["D"],
        "conditions": [
            {"state_index": 0, "operator": "gt", "value": 0.5},
            {"state_index": 1, "operator": "eq", "value": 2},
            {"state_index": 2, "operator": "lt", "value": -0.5},
        ],
    }])
    assert KeymapConfig.from_mapping(keymap.to_mapping()) == keymap
    app, controller, agent, _clock = make_app(
        keymap, values=(1.0, 2.0, -1.0) + (0.0,) * 11, preferred="TELEPORT",
    )
    agent.fallback = ACTIONS.index("BATTERY")
    app.arm()
    app.step()
    assert ACTIONS.index("TELEPORT") not in agent.candidates
    assert controller.actions[0].action_id == "BATTERY"
    assert controller.actions[0].key == "d"

    inactive, inactive_controller, inactive_agent, _ = make_app(
        keymap, values=(1.0, 0.0, -1.0) + (0.0,) * 11, preferred="TELEPORT",
    )
    inactive.arm()
    inactive.step()
    assert inactive_agent.candidates is None
    assert inactive_controller.actions[0].action_id == "TELEPORT"


def test_behavior_model_timing_stays_within_the_rule_refresh_budget():
    keymap = keymap_with([{"keys": ["D"], "refresh_interval_seconds": 0.4}])
    app, _controller, _agent, clock = make_app(keymap)

    class SlowBehaviorModel:
        def sample_kinematic_action(self, action_id, kind):
            return KinematicAction(action_id, kind, 4.0, 29.0)

    app.behavior_model = SlowBehaviorModel()
    policy = app._input_policy((1.0,) * 14, clock())
    limit = app._rule_duration_limit(clock(), "d", policy.refresh_intervals)
    action = app._make_action("BATTERY", "d", limit)
    assert action.key == "d"
    assert action.dwell_duration + action.inter_action_delay <= 0.4


def test_online_agent_scores_only_rule_eligible_actions(monkeypatch):
    import torch

    from adaptive_runner.learning import DualStreamOnlineAgent

    class QValues:
        def __call__(self, _state, _series):
            return torch.tensor([[0.0, 1.0, 99.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]])

    agent = DualStreamOnlineAgent.__new__(DualStreamOnlineAgent)
    agent.action_dim = len(ACTIONS)
    agent.epsilon = 0.0
    agent.q_net = QValues()
    authority = ControlAuthority(lambda: 1.0)
    authority.arm()
    candidates = (ACTIONS.index("WAIT"), ACTIONS.index("BATTERY"))
    with authority.authorized_step() as authorization:
        assert agent.choose_action(
            torch.zeros(14), torch.zeros(20, 17), authorization, candidates,
        ) == ACTIONS.index("BATTERY")

    agent.epsilon = 1.0
    monkeypatch.setattr("adaptive_runner.learning.random.choice", lambda values: values[-1])
    with authority.authorized_step() as authorization:
        assert agent.choose_action(
            torch.zeros(14), torch.zeros(20, 17), authorization, candidates,
        ) == ACTIONS.index("BATTERY")


def test_minimum_spacing_and_refresh_deadline_constrain_dispatched_key():
    keymap = keymap_with([{
        "keys": ["D"],
        "minimum_interval_seconds": 0.5,
        "refresh_interval_seconds": 1.0,
    }])
    app, controller, agent, clock = make_app(keymap, preferred="BATTERY")
    agent.fallback = ACTIONS.index("WAIT")
    app.arm()
    app.step()
    assert controller.actions[-1].key == "d"

    clock.now = 0.35
    app.step()
    assert controller.actions[-1].action_id == "WAIT"
    assert ACTIONS.index("BATTERY") not in agent.candidates

    clock.now = 1.0
    app.step()
    assert controller.actions[-1].action_id == "BATTERY"
    assert controller.actions[-1].key == "d"


@pytest.mark.parametrize("rule, message", [
    ({"keys": ["NOT_A_KEY"]}, "unsupported"),
    ({"keys": ["CAPS_LOCK"]}, "available action"),
    ({"keys": ["D"], "minimum_interval_seconds": 2, "refresh_interval_seconds": 1}, "refresh"),
    ({"keys": ["D"], "conditions": [{"state_index": 14, "operator": "eq", "value": 0}]}, "state_index"),
    ({"keys": ["D"], "conditions": [{"state_index": 0, "operator": "approx", "value": 0}]}, "operator"),
])
def test_invalid_rules_are_rejected_during_configuration_load(rule, message):
    with pytest.raises((TypeError, ValueError), match=message):
        keymap_with([rule])


def test_conflicting_applicable_rules_trip_closed_without_dispatch():
    keymap = keymap_with([{"keys": ["D"]}, {"keys": ["W"]}])
    app, controller, _agent, _clock = make_app(keymap)
    app.arm()
    with pytest.raises(ValueError, match="conflict"):
        app.step()
    assert controller.actions == []
    assert app.breaker.tripped


def test_rules_cannot_dispatch_without_authority_valid_observation_or_clear_breaker():
    keymap = keymap_with([{"keys": ["D"], "refresh_interval_seconds": 0.1}])
    unarmed, unarmed_controller, _agent, _clock = make_app(keymap)
    unarmed.step()
    assert unarmed_controller.actions == []

    invalid, invalid_controller, _agent, _clock = make_app(
        keymap, status=ObservationStatus.INVALID,
    )
    invalid.arm()
    with pytest.raises(ValueError, match="invalid"):
        invalid.step()
    assert invalid_controller.actions == []
    assert invalid.breaker.tripped

    tripped, tripped_controller, _agent, _clock = make_app(keymap)
    tripped.arm()
    tripped.breaker.trip("test trip")
    tripped.step()
    assert tripped_controller.actions == []


def test_adapter_dispatches_only_the_concrete_rule_selected_noise_key():
    class InputAPI:
        events = []

        def foreground_title(self):
            return "Authorized Test Window"

        def key(self, key, pressed, _marker):
            self.events.append((key, pressed))

        def move(self, _dx, _dy, _marker):
            pass

    api = InputAPI()
    keymap = KeymapConfig(
        action_keys=ACTION_KEYS, noise_keys=("F3", "F4"),
        tracked_keys=default_keymap().tracked_keys,
    )
    authority = ControlAuthority(lambda: 1.0)
    authority.arm()
    adapter = Win32ControllerAdapter(api, "Authorized Test Window", sleeper=lambda _duration: None, keymap=keymap)
    with authority.authorized_step() as authorization:
        adapter.dispatch(KinematicAction("NOISE", "key", 0.0, 0.0, key="F3"), authorization)
        with pytest.raises(ValueError, match="not available"):
            adapter.dispatch(KinematicAction("NOISE", "key", 0.0, 0.0, key="F5"), authorization)
    assert api.events == [("F3", True), ("F3", False)]
