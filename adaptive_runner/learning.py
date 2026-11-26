"""Dual-stream network and replay-free one-step online TD(0) learner."""

from __future__ import annotations

import math
import os
import random
import threading
from collections import deque
from collections.abc import Mapping, Sequence
from pathlib import Path

import torch
from torch import Tensor, nn, optim

from .authority import ArmedStep
from .config import (
    ACTIONS,
    CHECKPOINT_PATH,
    DISCOUNT_FACTOR,
    EPSILON_DECAY,
    GRADIENT_CLIP_NORM,
    INITIAL_EPSILON,
    LEARNING_RATE,
    MINIMUM_EPSILON,
    STATE_DIM,
    TARGET_SYNC_INTERVAL,
    TIME_SERIES_DIM,
    TIME_STEPS,
)


class CheckpointValidationError(ValueError):
    """A checkpoint does not match the active model schema."""


def _checked_tensor(value: object, name: str) -> Tensor:
    try:
        tensor = value if isinstance(value, Tensor) else torch.as_tensor(value)
    except (TypeError, ValueError, RuntimeError) as exc:
        raise ValueError(f"{name} must be a numeric tensor") from exc
    if tensor.dtype is torch.bool or tensor.is_complex():
        raise ValueError(f"{name} must contain real numeric values")
    if not torch.isfinite(tensor).all().item():
        raise ValueError(f"{name} must contain only finite values")
    return tensor


def _validate_input_shapes(state_vec: object, time_series_mat: object) -> tuple[Tensor, Tensor]:
    state = _checked_tensor(state_vec, "state")
    sequence = _checked_tensor(time_series_mat, "time series")
    if state.ndim not in (1, 2) or state.shape[-1] != STATE_DIM:
        raise ValueError(f"state must have shape ({STATE_DIM},) or (batch, {STATE_DIM})")
    if sequence.ndim == 2:
        valid_sequence_shape = tuple(sequence.shape) == (TIME_STEPS, TIME_SERIES_DIM)
    elif sequence.ndim == 3:
        valid_sequence_shape = tuple(sequence.shape[1:]) == (TIME_STEPS, TIME_SERIES_DIM)
    else:
        valid_sequence_shape = False
    if not valid_sequence_shape:
        raise ValueError(
            f"time series must have shape ({TIME_STEPS}, {TIME_SERIES_DIM}) "
            f"or (batch, {TIME_STEPS}, {TIME_SERIES_DIM})"
        )
    state_batch = state.shape[0] if state.ndim == 2 else 1
    sequence_batch = sequence.shape[0] if sequence.ndim == 3 else 1
    if state_batch != sequence_batch:
        raise ValueError("state and time-series batch dimensions must match")
    return state, sequence


class DualStreamFusionNet(nn.Module):
    """14-state MLP fused with a 20-by-17 LSTM sequence into ten Q values."""

    def __init__(self) -> None:
        super().__init__()
        self.state_brain = nn.Sequential(
            nn.Linear(STATE_DIM, 64),
            nn.ReLU(),
            nn.Linear(64, 64),
            nn.ReLU(),
        )
        self.time_brain = nn.LSTM(
            input_size=TIME_SERIES_DIM,
            hidden_size=64,
            batch_first=True,
        )
        self.fusion_head = nn.Sequential(
            nn.Linear(128, 128),
            nn.ReLU(),
            nn.Linear(128, len(ACTIONS)),
        )

    def forward(self, state_vec: object, time_series_mat: object) -> Tensor:
        state, sequence = _validate_input_shapes(state_vec, time_series_mat)
        model_dtype = self.state_brain[0].weight.dtype
        model_device = self.state_brain[0].weight.device
        state = state.to(device=model_device, dtype=model_dtype)
        sequence = sequence.to(device=model_device, dtype=model_dtype)
        if not torch.isfinite(state).all().item() or not torch.isfinite(sequence).all().item():
            raise ValueError("model inputs must remain finite after conversion")
        if state.ndim == 1:
            state = state.unsqueeze(0)
        if sequence.ndim == 2:
            sequence = sequence.unsqueeze(0)
        state_features = self.state_brain(state)
        _, (hidden, _) = self.time_brain(sequence)
        sequence_features = hidden.squeeze(0)
        return self.fusion_head(torch.cat((state_features, sequence_features), dim=-1))


class DualStreamOnlineAgent:
    """Single-transition TD(0) learner with explicit checkpoint validation."""

    def __init__(self, checkpoint_path: Path | str = CHECKPOINT_PATH) -> None:
        self.state_dim = STATE_DIM
        self.action_dim = len(ACTIONS)
        self.time_series_dim = TIME_SERIES_DIM
        self.time_steps = TIME_STEPS
        self.q_net = DualStreamFusionNet()
        self.target_net = DualStreamFusionNet()
        self.target_net.load_state_dict(self.q_net.state_dict())
        self.target_net.eval()
        self.optimizer = optim.Adam(self.q_net.parameters(), lr=LEARNING_RATE)
        self.gamma = DISCOUNT_FACTOR
        self.epsilon = INITIAL_EPSILON
        self.epsilon_min = MINIMUM_EPSILON
        self.epsilon_decay = EPSILON_DECAY
        self.update_steps = 0
        self.time_series_buffer: deque[list[float]] = deque(maxlen=TIME_STEPS)
        self.time_series_buffer.extend([[0.0] * TIME_SERIES_DIM for _ in range(TIME_STEPS)])
        self.checkpoint_path = Path(checkpoint_path)
        self._checkpoint_lock = threading.Lock()
        self.load_model()

    def append_observation(self, values: Sequence[object]) -> None:
        observation = _checked_tensor(values, "observation")
        if observation.ndim != 1 or observation.shape[0] != TIME_SERIES_DIM:
            raise ValueError(f"observation must contain exactly {TIME_SERIES_DIM} values")
        observation = observation.to(dtype=torch.float32)
        if not torch.isfinite(observation).all().item():
            raise ValueError("observation must remain finite after conversion")
        self.time_series_buffer.append(observation.tolist())

    def get_current_time_series_tensor(self) -> Tensor:
        return torch.tensor(list(self.time_series_buffer), dtype=torch.float32)

    def choose_action(
        self,
        state_vec: object,
        time_series_tensor: object,
        authorization: ArmedStep,
    ) -> int:
        if not isinstance(authorization, ArmedStep):
            raise PermissionError("action selection requires Armed authority")
        authorization.assert_current()
        state, sequence = _validate_input_shapes(state_vec, time_series_tensor)
        if state.ndim == 2 and state.shape[0] != 1:
            raise ValueError("action selection accepts exactly one state")
        if random.random() < self.epsilon:
            return random.randrange(self.action_dim)
        with torch.no_grad():
            values = self.q_net(state, sequence).squeeze(0)
            return int(torch.argmax(values).item())

    def online_learn(
        self,
        state: object,
        time_series: object,
        action_idx: int,
        reward: float,
        next_state: object,
        next_time_series: object,
        authorization: ArmedStep,
    ) -> None:
        if not isinstance(authorization, ArmedStep):
            raise PermissionError("online learning requires Armed authority")
        authorization.assert_current()
        if isinstance(action_idx, bool) or not isinstance(action_idx, int):
            raise ValueError("action index must be an integer")
        if not 0 <= action_idx < self.action_dim:
            raise ValueError("action index is outside the model output range")
        if not isinstance(reward, (int, float)) or isinstance(reward, bool) or not math.isfinite(reward):
            raise ValueError("reward must be a finite numeric value")

        current_state, current_sequence = _validate_input_shapes(state, time_series)
        following_state, following_sequence = _validate_input_shapes(next_state, next_time_series)
        if current_state.ndim == 2 and current_state.shape[0] != 1:
            raise ValueError("online learning accepts exactly one transition")
        if following_state.ndim == 2 and following_state.shape[0] != 1:
            raise ValueError("online learning accepts exactly one next state")
        parameter = next(self.q_net.parameters())
        current_state = current_state.to(device=parameter.device, dtype=parameter.dtype)
        current_sequence = current_sequence.to(device=parameter.device, dtype=parameter.dtype)
        following_state = following_state.to(device=parameter.device, dtype=parameter.dtype)
        following_sequence = following_sequence.to(device=parameter.device, dtype=parameter.dtype)
        if not all(
            torch.isfinite(tensor).all().item()
            for tensor in (current_state, current_sequence, following_state, following_sequence)
        ):
            raise ValueError("model inputs must remain finite after conversion")
        if current_state.ndim == 1:
            current_state = current_state.unsqueeze(0)
        if current_sequence.ndim == 2:
            current_sequence = current_sequence.unsqueeze(0)
        if following_state.ndim == 1:
            following_state = following_state.unsqueeze(0)
        if following_sequence.ndim == 2:
            following_sequence = following_sequence.unsqueeze(0)

        current_q = self.q_net(current_state, current_sequence)[:, action_idx]
        with torch.no_grad():
            next_q = self.target_net(following_state, following_sequence).max(dim=1).values
            reward_tensor = torch.full_like(next_q, float(reward))
            target_q = reward_tensor + self.gamma * next_q

        loss = nn.SmoothL1Loss()(current_q, target_q)
        self.optimizer.zero_grad()
        loss.backward()
        nn.utils.clip_grad_norm_(self.q_net.parameters(), max_norm=GRADIENT_CLIP_NORM)
        self.optimizer.step()
        self.epsilon = max(self.epsilon_min, self.epsilon * self.epsilon_decay)
        self.update_steps += 1
        if self.update_steps % TARGET_SYNC_INTERVAL == 0:
            self.target_net.load_state_dict(self.q_net.state_dict())

    def save_model(self) -> None:
        self.checkpoint_path.parent.mkdir(parents=True, exist_ok=True)
        temporary_path = self.checkpoint_path.with_name(
            f".{self.checkpoint_path.name}.{os.getpid()}.{threading.get_ident()}.tmp"
        )
        with self._checkpoint_lock:
            try:
                torch.save(self.q_net.state_dict(), temporary_path)
                os.replace(temporary_path, self.checkpoint_path)
            except Exception:
                if temporary_path.exists():
                    temporary_path.unlink()
                raise

    def load_model(self) -> bool:
        try:
            payload = torch.load(
                self.checkpoint_path,
                map_location="cpu",
                weights_only=True,
            )
        except FileNotFoundError:
            return False
        except Exception as exc:
            raise CheckpointValidationError(f"could not load checkpoint {self.checkpoint_path}") from exc

        self._validate_state_dict(payload)
        self.q_net.load_state_dict(payload, strict=True)
        self.target_net.load_state_dict(self.q_net.state_dict(), strict=True)
        self.epsilon = self.epsilon_min
        return True

    def _validate_state_dict(self, payload: object) -> None:
        if not isinstance(payload, Mapping):
            raise CheckpointValidationError("checkpoint must contain a model state dictionary")
        expected = self.q_net.state_dict()
        if set(payload) != set(expected):
            missing = sorted(str(name) for name in set(expected) - set(payload))
            unexpected = sorted(str(name) for name in set(payload) - set(expected))
            raise CheckpointValidationError(
                f"checkpoint keys do not match model schema (missing={missing}, unexpected={unexpected})"
            )
        for name, expected_tensor in expected.items():
            value = payload[name]
            if not isinstance(value, Tensor):
                raise CheckpointValidationError(f"checkpoint value {name} is not a tensor")
            if value.shape != expected_tensor.shape or value.dtype != expected_tensor.dtype:
                raise CheckpointValidationError(f"checkpoint tensor {name} has an incompatible schema")
            if not torch.isfinite(value).all().item():
                raise CheckpointValidationError(f"checkpoint tensor {name} contains non-finite values")
