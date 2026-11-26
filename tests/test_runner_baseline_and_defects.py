"""Behavior characterization and static defect audits for the staged baseline."""

from __future__ import annotations

import ast
import threading
from dataclasses import dataclass, field
from pathlib import Path
from types import MethodType, SimpleNamespace

import pytest
import torch
from torch import nn

from mock_harness import MockTkScheduler, RecordingKeyboard


BASELINE = Path(__file__).resolve().parents[1] / "7월 22일.py"


def source_tree() -> ast.Module:
    return ast.parse(BASELINE.read_text(encoding="utf-8"), filename=str(BASELINE))


def top_level(tree: ast.Module, name: str):
    return next(
        node for node in tree.body
        if isinstance(node, (ast.FunctionDef, ast.ClassDef)) and node.name == name
    )


def class_method(tree: ast.Module, class_name: str, method_name: str) -> ast.FunctionDef:
    cls = top_level(tree, class_name)
    return next(node for node in cls.body if isinstance(node, ast.FunctionDef) and node.name == method_name)


def extract(tree: ast.Module, names: set[str], namespace: dict) -> dict:
    nodes = [
        node for node in tree.body
        if isinstance(node, (ast.FunctionDef, ast.ClassDef)) and node.name in names
    ]
    module = ast.Module(body=nodes, type_ignores=[])
    exec(compile(ast.fix_missing_locations(module), str(BASELINE), "exec"), namespace)
    return namespace


class FakeTime:
    def __init__(self, now: float = 100.0) -> None:
        self.now = now
        self.sleeps: list[float] = []

    def time(self) -> float:
        return self.now

    def perf_counter(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        self.sleeps.append(seconds)


class ManualTimer:
    instances: list["ManualTimer"] = []

    def __init__(self, interval: float, callback) -> None:
        self.interval = interval
        self.callback = callback
        self.daemon = False
        self.started = False
        self.cancelled = False
        self.instances.append(self)

    def start(self) -> None:
        self.started = True

    def cancel(self) -> None:
        self.cancelled = True

    def fire(self) -> None:
        if self.started and not self.cancelled:
            self.callback()


def game_env(tree: ast.Module):
    fake_time = FakeTime()
    keyboard = RecordingKeyboard()
    namespace = {
        "dataclass": dataclass,
        "field": field,
        "threading": threading,
        "time": fake_time,
        "torch": torch,
        "random": SimpleNamespace(choice=lambda values: values[0]),
        "kb_controller": keyboard,
        "TELEPORT_KEY": "mock-up",
        "BATTERY_KEY": "mock-battery",
        "NOISE_KEYS": ["mock-noise"],
        "SNACK_KEY": "mock-snack",
        "REST_KEY": "mock-rest",
        "SHOWBOAT_KEY": "mock-showboat",
        "TURN_BACK_KEY": "mock-back",
        "TURN_LEFT_KEY": "mock-left",
        "TURN_RIGHT_KEY": "mock-right",
        "simulating": False,
    }
    extract(tree, {"RunnerGameState", "GameEnv"}, namespace)
    return namespace["GameEnv"](), namespace, keyboard, fake_time


def test_network_and_online_agent_preserve_the_canonical_update():
    tree = source_tree()
    namespace = extract(tree, {"DualStreamFusionNet"}, {"torch": torch, "nn": nn})
    network = namespace["DualStreamFusionNet"]()
    assert network.state_brain[0].in_features == 14
    assert network.time_brain.input_size == 17
    assert network.time_brain.hidden_size == 64
    assert network.fusion_head[0].in_features == 128
    assert network.fusion_head[-1].out_features == 10
    assert tuple(network(torch.zeros(1, 14), torch.zeros(1, 20, 17)).shape) == (1, 10)

    agent_class = top_level(tree, "DualStreamOnlineAgent")
    init_source = ast.unparse(class_method(tree, "DualStreamOnlineAgent", "__init__"))
    learn_method = class_method(tree, "DualStreamOnlineAgent", "online_learn")
    learn_module = ast.Module(body=[learn_method], type_ignores=[])
    learn_namespace = {"torch": torch, "nn": nn}
    exec(compile(ast.fix_missing_locations(learn_module), str(BASELINE), "exec"), learn_namespace)

    class ConstantQ(nn.Module):
        def __init__(self, values):
            super().__init__()
            self.values = nn.Parameter(torch.tensor(values, dtype=torch.float32))

        def forward(self, state, time_series):
            return self.values.unsqueeze(0).expand(state.shape[0], -1)

    q_net = ConstantQ([0.0] * 10)
    target_net = ConstantQ([0.0, 2.0] + [0.0] * 8)
    agent = SimpleNamespace(
        env=SimpleNamespace(active=False), q_net=q_net, target_net=target_net,
        optimizer=torch.optim.SGD(q_net.parameters(), lr=0.1), gamma=0.95,
        epsilon=0.99, epsilon_min=0.05, epsilon_decay=0.99995, update_steps=0,
    )
    learn = MethodType(learn_namespace["online_learn"], agent)
    state, series = torch.zeros(14), torch.zeros(20, 17)
    learn(state, series, 0, 1.0, state, series)

    assert agent.env.active is False
    assert agent.update_steps == 1
    assert q_net.values[0].item() == pytest.approx(0.1)
    assert agent.epsilon == pytest.approx(0.99 * 0.99995)
    assert "self.epsilon = 0.99" in init_source
    assert "self.epsilon_min = 0.05" in init_source
    assert "SmoothL1Loss" in ast.unparse(learn_method)
    assert "max_norm=1.0" in ast.unparse(learn_method)
    assert "self.update_steps % 500" in ast.unparse(learn_method)
    assert not any(isinstance(node, ast.Name) and node.id.lower().startswith("replay") for node in ast.walk(agent_class))


def test_environment_updates_and_action_dispatch_are_mocked():
    tree = source_tree()
    env, namespace, keyboard, fake_time = game_env(tree)

    env.update_raw_state([float(value) for value in range(14)])
    assert env.state.raw_vec_buffer == [float(value) for value in range(14)]
    env.update_raw_state([99.0] * 13)
    assert env.state.raw_vec_buffer == [float(value) for value in range(14)]
    env.state.risk_score = 1.0
    env.tick(10.0)
    assert env.state.score == pytest.approx(0.1)
    assert env.state.risk_score == pytest.approx(0.95)

    env.execute_action_internally("TELEPORT", 10.0)
    assert keyboard.actions == ["mock-up"]
    assert fake_time.sleeps == [0.02]
    assert env.state.post_delay_until == pytest.approx(10.35)
    assert env.state.last_reason == "Act: TELEPORT"
    assert namespace["simulating"] is False


def test_intervention_penalty_and_restartable_debounce_are_characterized():
    tree = source_tree()
    env, namespace, _, fake_time = game_env(tree)
    ManualTimer.instances.clear()
    dot_updates = []
    namespace.update({
        "env": env, "active": True, "pause_timer": None,
        "threading": SimpleNamespace(Timer=ManualTimer),
        "safe_update_dot": lambda: dot_updates.append("scheduled"),
    })
    extract(tree, {"resume_bot", "on_human_input"}, namespace)

    namespace["on_human_input"]()
    first = ManualTimer.instances[-1]
    assert namespace["active"] is False
    assert (env.state.score, env.state.risk_score) == (-20.0, 69.0)
    assert env.state.last_reason == "Penalty: Human Intervention"
    assert first.interval == 4.0 and first.started

    namespace["on_human_input"]()
    second = ManualTimer.instances[-1]
    assert first.cancelled
    assert (env.state.score, env.state.risk_score) == (-20.0, 69.0)
    second.fire()
    assert namespace["active"] is True
    assert env.state.post_delay_until == pytest.approx(fake_time.time() + 0.5)
    assert env.state.last_reason == "Hand-off: AI Control Resumed"
    assert dot_updates == ["scheduled", "scheduled"]


def test_observer_schema_and_value_shaping_match_the_baseline():
    tree = source_tree()
    assignments = {
        target.id: node.value
        for node in tree.body if isinstance(node, ast.Assign)
        for target in node.targets if isinstance(target, ast.Name)
    }
    assert len(ast.literal_eval(assignments["TRACKED_VK_CODES"])) == 11
    assert ast.literal_eval(assignments["TIME_STEPS"]) == 20
    assert ast.literal_eval(assignments["TICK_RATE"]) == 0.1
    assert ast.literal_eval(assignments["MOUSE_DIM"]) == 4
    assert ast.literal_eval(assignments["OS_META_DIM"]) == 2
    assert ast.unparse(assignments["TOTAL_TIME_DIM"]) == "KEYBOARD_DIM + MOUSE_DIM + OS_META_DIM"

    observer = top_level(tree, "time_series_observer_loop")
    vector = next(
        node.value for node in ast.walk(observer)
        if isinstance(node, ast.Assign)
        and any(isinstance(target, ast.Name) and target.id == "time_vector" for target in node.targets)
    )
    assert ast.unparse(vector) == "kb_vector + mouse_vector + [caps, ime]"

    main_loop = top_level(tree, "main_loop")
    values = [
        node.value for node in ast.walk(main_loop)
        if isinstance(node, ast.Assign)
        and any(isinstance(target, ast.Name) and target.id == "current_val" for target in node.targets)
    ]
    assert len(values) == 1
    assert ast.unparse(values[0]) == "env.state.score - env.state.risk_score * 0.5"


def test_audit_finds_learning_credit_assigned_while_disarmed():
    main_loop = top_level(source_tree(), "main_loop")
    learn_call = next(
        node for node in ast.walk(main_loop)
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute)
        and node.func.attr == "online_learn"
    )
    active_guard = next(
        node for node in ast.walk(main_loop)
        if isinstance(node, ast.If) and isinstance(node.test, ast.Name) and node.test.id == "active"
    )
    assert learn_call not in ast.walk(active_guard)
    assert learn_call.lineno > active_guard.end_lineno
    assert any(
        ast.unparse(node.value) == "max(-10.0, min(10.0, reward))"
        for node in ast.walk(main_loop) if isinstance(node, ast.Assign)
        and any(isinstance(target, ast.Name) and target.id == "reward" for target in node.targets)
    )


def test_audit_finds_unsynchronized_simulating_and_lock_held_during_sleep():
    tree = source_tree()
    action = class_method(tree, "GameEnv", "execute_action_internally")
    assert any(
        isinstance(region, ast.With)
        and any(isinstance(item.context_expr, ast.Attribute) and item.context_expr.attr == "lock" for item in region.items)
        and any(isinstance(node, ast.Call) and ast.unparse(node.func) == "time.sleep" for node in ast.walk(region))
        for region in ast.walk(action)
    )
    for name in ("on_press", "on_click", "on_human_input"):
        callback = top_level(tree, name)
        tests = [
            node.test for node in ast.walk(callback)
            if isinstance(node, ast.If)
            and any(isinstance(item, ast.Name) and item.id == "simulating" for item in ast.walk(node.test))
        ]
        assert tests
        for test in tests:
            assert not any(
                test in ast.walk(region)
                and any(isinstance(item.context_expr, ast.Attribute) and item.context_expr.attr == "lock" for item in region.items)
                for region in ast.walk(callback) if isinstance(region, ast.With)
            )


def test_audit_finds_tk_calls_reachable_from_listener_and_timer_threads():
    tree = source_tree()
    safe_update = top_level(tree, "safe_update_dot")
    assert any(ast.unparse(call.func) == "root.after" for call in ast.walk(safe_update) if isinstance(call, ast.Call))
    on_press = top_level(tree, "on_press")
    assert any(isinstance(node, ast.Call) and ast.unparse(node.func) == "safe_update_dot" for node in ast.walk(on_press))
    assert any(ast.unparse(call.func) == "root.after" for call in ast.walk(on_press) if isinstance(call, ast.Call))
    assert any(
        isinstance(node, ast.Call) and ast.unparse(node.func) == "safe_update_dot"
        for node in ast.walk(top_level(tree, "resume_bot"))
    )
    debounce = top_level(tree, "on_human_input")
    assert any(
        isinstance(node, ast.Call) and ast.unparse(node.func) == "threading.Timer"
        and any(ast.unparse(arg) == "resume_bot" for arg in node.args)
        for node in ast.walk(debounce)
    )
    assert any(
        isinstance(node, ast.Call) and ast.unparse(node.func) == "keyboard.Listener"
        and any(keyword.arg == "on_press" and ast.unparse(keyword.value) == "on_press" for keyword in node.keywords)
        for statement in tree.body if isinstance(statement, ast.Assign)
        for node in ast.walk(statement)
    )

    scheduler = MockTkScheduler()
    update_dot = lambda: None
    ui_namespace = extract(tree, {"safe_update_dot"}, {"root": scheduler, "update_dot": update_dot})
    ui_namespace["safe_update_dot"]()
    # The test exercises scheduling through a fake. It never creates Tk or a GUI loop.
    assert scheduler.scheduled == [(0, update_dot)]


def test_audit_finds_checkpoint_load_without_safe_mode_or_schema_validation():
    load_model = top_level(source_tree(), "DualStreamOnlineAgent")
    method = next(node for node in load_model.body if isinstance(node, ast.FunctionDef) and node.name == "load_model")
    loads = [
        node for node in ast.walk(method) if isinstance(node, ast.Call)
        and isinstance(node.func, ast.Attribute) and ast.unparse(node.func) == "torch.load"
    ]
    assert len(loads) == 1
    assert all(keyword.arg != "weights_only" for keyword in loads[0].keywords)
    assert any(
        isinstance(node, ast.Call) and ast.unparse(node.func) == "self.q_net.load_state_dict"
        and node.args and node.args[0] is loads[0]
        for node in ast.walk(method)
    )


def test_audit_finds_unwired_raw_state_update_and_no_model_input_validation():
    tree = source_tree()
    update = class_method(tree, "GameEnv", "update_raw_state")
    assert any(isinstance(node, ast.Compare) and ast.unparse(node) == "len(raw_14d_array) == 14" for node in ast.walk(update))
    calls = [
        node for node in ast.walk(tree) if isinstance(node, ast.Call)
        and isinstance(node.func, ast.Attribute) and node.func.attr == "update_raw_state"
    ]
    assert calls == []

    forward = class_method(tree, "DualStreamFusionNet", "forward")
    assert not any(isinstance(node, ast.Call) and ast.unparse(node.func) == "len" for node in ast.walk(forward))
