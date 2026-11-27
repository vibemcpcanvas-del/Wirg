"""Regression checks for the characterized Adaptive Runner behavior."""

from __future__ import annotations

import ast
import inspect
import runpy
from pathlib import Path

import pytest
import torch

from adaptive_runner.authority import ControlAuthority
from adaptive_runner.config import (
    ACTIONS,
    EPSILON_DECAY,
    HANDOFF_COOLDOWN_SECONDS,
    INITIAL_EPSILON,
    MINIMUM_EPSILON,
    OBSERVATION_RATE_HZ,
    REWARD_MAXIMUM,
    REWARD_MINIMUM,
    TARGET_SYNC_INTERVAL,
    TIME_SERIES_DIM,
    TIME_STEPS,
)
from adaptive_runner.environment import GameEnv
from adaptive_runner.learning import DualStreamFusionNet, DualStreamOnlineAgent


ROOT = Path(__file__).resolve().parents[1]


class FakeClock:
    def __init__(self) -> None:
        self.now = 0.0

    def __call__(self) -> float:
        return self.now


def test_dual_stream_network_and_td0_update_preserve_the_baseline(monkeypatch, tmp_path):
    network = DualStreamFusionNet()
    assert network.state_brain[0].in_features == 14
    assert network.time_brain.input_size == 17
    assert network.time_brain.hidden_size == 64
    assert network.fusion_head[0].in_features == 128
    assert network.fusion_head[-1].out_features == 10
    assert tuple(network(torch.zeros(1, 14), torch.zeros(1, 20, 17)).shape) == (1, 10)

    clipped_norms = []
    original_clip = torch.nn.utils.clip_grad_norm_

    def capture_clip(parameters, max_norm, *args, **kwargs):
        clipped_norms.append(max_norm)
        return original_clip(parameters, max_norm, *args, **kwargs)

    monkeypatch.setattr(torch.nn.utils, "clip_grad_norm_", capture_clip)
    agent = DualStreamOnlineAgent(checkpoint_path=tmp_path / "absent.pth")
    assert agent.epsilon == INITIAL_EPSILON == 0.99
    assert agent.epsilon_min == MINIMUM_EPSILON == 0.05
    assert agent.epsilon_decay == EPSILON_DECAY == 0.99995
    assert agent.action_dim == len(ACTIONS) == 10
    assert not hasattr(agent, "replay_buffer")
    assert TARGET_SYNC_INTERVAL == 500

    authority = ControlAuthority(FakeClock())
    authority.arm()
    agent.update_steps = 499
    state = torch.zeros(14)
    sequence = torch.zeros(TIME_STEPS, TIME_SERIES_DIM)
    with authority.authorized_step() as authorization:
        agent.online_learn(state, sequence, 0, 1.0, state, sequence, authorization)

    assert agent.update_steps == 500
    assert agent.epsilon == pytest.approx(0.99 * EPSILON_DECAY)
    assert clipped_norms == [1.0]
    assert all(
        torch.equal(q_value, target_value)
        for q_value, target_value in zip(agent.q_net.parameters(), agent.target_net.parameters())
    )
    learner_source = inspect.getsource(DualStreamOnlineAgent.online_learn)
    assert "SmoothL1Loss" in learner_source
    assert "self.gamma" in learner_source


def test_environment_preserves_score_risk_and_action_timing_behavior():
    env = GameEnv()
    env.update_raw_state(range(14))
    assert env.get_state_values() == tuple(float(value) for value in range(14))

    env.state.risk_score = 1.0
    assert env.tick(10.0) == pytest.approx(-0.5)
    env.apply_human_intervention()
    assert env.snapshot().score == 0.0
    assert env.snapshot().risk_score == pytest.approx(1.0)
    assert env.value() == pytest.approx(-0.5)

    env.record_action("TELEPORT", 20.0)
    assert env.snapshot().post_delay_until == pytest.approx(20.35)
    env.sync_after_human(30.0)
    assert env.snapshot().post_delay_until == pytest.approx(30.5)
    assert HANDOFF_COOLDOWN_SECONDS == 0.5


def test_observation_schema_and_sampling_rate_are_preserved():
    assert TIME_STEPS == 20
    assert TIME_SERIES_DIM == 17
    assert OBSERVATION_RATE_HZ == 10.0


def test_entrypoint_and_presentation_runtime_keep_side_effects_at_boundaries():
    entrypoint = ast.parse((ROOT / "7월 22일.py").read_text(encoding="utf-8"))
    imported_modules = {
        alias.name
        for node in entrypoint.body
        if isinstance(node, ast.Import)
        for alias in node.names
    }
    imported_modules.update(
        node.module
        for node in entrypoint.body
        if isinstance(node, ast.ImportFrom) and node.module is not None
    )
    assert "pynput" not in imported_modules
    assert "tkinter" not in imported_modules
    assert any(
        isinstance(node, ast.If)
        and isinstance(node.test, ast.Compare)
        and ast.unparse(node.test) == "__name__ == '__main__'"
        for node in entrypoint.body
    )

    presentation = ast.parse((ROOT / "adaptive_runner/presentation.py").read_text(encoding="utf-8"))
    ui_calls = [
        node for node in ast.walk(presentation)
        if isinstance(node, ast.Call) and ast.unparse(node.func) == "self._root.winfo_exists"
    ]
    assert len(ui_calls) == 2
    presentation_class = next(
        node for node in presentation.body
        if isinstance(node, ast.ClassDef) and node.name == "TkPresentation"
    )
    poll_method = next(
        node for node in presentation_class.body
        if isinstance(node, ast.FunctionDef) and node.name == "_poll"
    )
    assert all(call in ast.walk(poll_method) for call in ui_calls)


def test_compatibility_entrypoint_import_does_not_start_the_runtime():
    namespace = runpy.run_path(str(ROOT / "7월 22일.py"), run_name="adaptive_runner_test_import")
    assert callable(namespace["main"])
    assert set(namespace["__all__"]) == {
        "ACTIONS",
        "DualStreamFusionNet",
        "DualStreamOnlineAgent",
        "GameEnv",
        "RunnerGameState",
        "main",
    }
    assert all(name in namespace for name in namespace["__all__"])
    assert "root" not in namespace
    assert "kb_listener" not in namespace
