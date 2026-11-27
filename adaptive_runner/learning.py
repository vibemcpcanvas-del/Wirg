"""Dual-stream network and replay-free one-step online TD(0) learner."""

from __future__ import annotations

import math
import os
import random
import threading
import copy
from collections import deque
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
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


@dataclass(frozen=True)
class ShadowCheckpoint:
    model_state: Mapping[str, Tensor]
    target_state: Mapping[str, Tensor]
    optimizer_state: Mapping[str, object] | None
    epsilon: float
    update_steps: int
    torch_rng_state: Tensor | None
    python_rng_state: object | None
    legacy_weights_only: bool = False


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

    def __init__(
        self,
        checkpoint_path: Path | str | None = CHECKPOINT_PATH,
        *,
        load_checkpoint: bool = True,
    ) -> None:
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
        self.checkpoint_path = None if checkpoint_path is None else Path(checkpoint_path)
        self._checkpoint_lock = threading.Lock()
        self._state_lock = threading.RLock()
        if load_checkpoint:
            self.load_model()
        self._last_valid_checkpoint = self._capture_checkpoint()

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
        allowed_action_indices: Sequence[int] | None = None,
    ) -> int:
        if not isinstance(authorization, ArmedStep):
            raise PermissionError("action selection requires Armed authority")
        authorization.assert_current()
        state, sequence = _validate_input_shapes(state_vec, time_series_tensor)
        if state.ndim == 2 and state.shape[0] != 1:
            raise ValueError("action selection accepts exactly one state")
        candidates = tuple(range(self.action_dim)) if allowed_action_indices is None else tuple(allowed_action_indices)
        if not candidates or any(
            isinstance(index, bool) or not isinstance(index, int) or not 0 <= index < self.action_dim
            for index in candidates
        ) or len(set(candidates)) != len(candidates):
            raise ValueError("allowed action indices must be non-empty, unique, and in range")
        if random.random() < self.epsilon:
            return random.choice(candidates)
        with torch.no_grad():
            values = self.q_net(state, sequence).squeeze(0)
            return max(candidates, key=lambda index: float(values[index].item()))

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

        with self._state_lock:
            current_q = self.q_net(current_state, current_sequence)[:, action_idx]
            with torch.no_grad():
                next_q = self.target_net(following_state, following_sequence).max(dim=1).values
                reward_tensor = torch.full_like(next_q, float(reward))
                target_q = reward_tensor + self.gamma * next_q

            loss = nn.SmoothL1Loss()(current_q, target_q)
            if not torch.isfinite(loss).item():
                self.rollback_to_last_valid_checkpoint()
                raise FloatingPointError("TD(0) loss became non-finite")
            self.optimizer.zero_grad()
            loss.backward()
            nn.utils.clip_grad_norm_(self.q_net.parameters(), max_norm=GRADIENT_CLIP_NORM)
            self.optimizer.step()
            if not self._training_state_is_finite():
                self.rollback_to_last_valid_checkpoint()
                raise FloatingPointError("model or optimizer diverged during TD(0) update")
            self.epsilon = max(self.epsilon_min, self.epsilon * self.epsilon_decay)
            self.update_steps += 1
            if self.update_steps % TARGET_SYNC_INTERVAL == 0:
                self.target_net.load_state_dict(self.q_net.state_dict())
            self._last_valid_checkpoint = self._capture_checkpoint()

    def save_model(self) -> None:
        if self.checkpoint_path is None:
            raise RuntimeError("checkpoint persistence is disabled for this agent")
        self.checkpoint_path.parent.mkdir(parents=True, exist_ok=True)
        temporary_path = self.checkpoint_path.with_name(
            f".{self.checkpoint_path.name}.{os.getpid()}.{threading.get_ident()}.tmp"
        )
        with self._state_lock, self._checkpoint_lock:
            try:
                payload = {
                    "schema_version": 2,
                    "schema": {
                        "state_dim": STATE_DIM,
                        "time_steps": TIME_STEPS,
                        "time_series_dim": TIME_SERIES_DIM,
                        "action_dim": len(ACTIONS),
                    },
                    "model_state": self.q_net.state_dict(),
                    "target_state": self.target_net.state_dict(),
                    "optimizer_state": self.optimizer.state_dict(),
                    "update_steps": self.update_steps,
                    "epsilon": self.epsilon,
                    "torch_rng_state": torch.get_rng_state(),
                    "python_rng_state": random.getstate(),
                }
                torch.save(payload, temporary_path)
                os.replace(temporary_path, self.checkpoint_path)
            except Exception:
                if temporary_path.exists():
                    temporary_path.unlink()
                raise

    def load_model(self) -> bool:
        if self.checkpoint_path is None:
            return False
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

        candidate = self.validate_checkpoint_candidate(payload)
        if candidate.legacy_weights_only:
            self.q_net.load_state_dict(candidate.model_state, strict=True)
            self.target_net.load_state_dict(candidate.model_state, strict=True)
            return True
        self._apply_shadow_checkpoint(candidate)
        return True

    def validate_checkpoint_candidate(self, payload: object) -> ShadowCheckpoint:
        """Validate all candidate state in isolated models before active mutation."""
        if isinstance(payload, Mapping) and "schema_version" not in payload:
            self._validate_state_dict(payload)
            return ShadowCheckpoint(
                model_state=_clone_state_dict(payload),
                target_state=_clone_state_dict(payload),
                optimizer_state=None,
                epsilon=self.epsilon,
                update_steps=self.update_steps,
                torch_rng_state=None,
                python_rng_state=None,
                legacy_weights_only=True,
            )
        if not isinstance(payload, Mapping) or payload.get("schema_version") != 2:
            raise CheckpointValidationError("checkpoint version is unsupported")
        expected_schema = {
            "state_dim": STATE_DIM,
            "time_steps": TIME_STEPS,
            "time_series_dim": TIME_SERIES_DIM,
            "action_dim": len(ACTIONS),
        }
        if payload.get("schema") != expected_schema:
            raise CheckpointValidationError("checkpoint metadata does not match the active model")
        self._validate_state_dict(payload.get("model_state"))
        self._validate_state_dict(payload.get("target_state"))
        epsilon = payload.get("epsilon")
        update_steps = payload.get("update_steps")
        if not isinstance(epsilon, (int, float)) or isinstance(epsilon, bool) or not math.isfinite(epsilon):
            raise CheckpointValidationError("checkpoint epsilon is invalid")
        if not self.epsilon_min <= float(epsilon) <= 1.0:
            raise CheckpointValidationError("checkpoint epsilon is outside the supported range")
        if isinstance(update_steps, bool) or not isinstance(update_steps, int) or update_steps < 0:
            raise CheckpointValidationError("checkpoint update count is invalid")
        optimizer_state = payload.get("optimizer_state")
        if not isinstance(optimizer_state, Mapping):
            raise CheckpointValidationError("checkpoint optimizer state is missing")
        with torch.random.fork_rng(devices=[]):
            shadow_model = DualStreamFusionNet()
            shadow_target = DualStreamFusionNet()
            shadow_model.load_state_dict(payload["model_state"], strict=True)
            shadow_target.load_state_dict(payload["target_state"], strict=True)
            shadow_optimizer = optim.Adam(shadow_model.parameters(), lr=LEARNING_RATE)
            try:
                shadow_optimizer.load_state_dict(optimizer_state)
            except Exception as exc:
                raise CheckpointValidationError("checkpoint optimizer state is invalid") from exc
        for state in shadow_optimizer.state.values():
            for value in state.values():
                if isinstance(value, Tensor) and not torch.isfinite(value).all().item():
                    raise CheckpointValidationError("checkpoint optimizer contains non-finite values")
        torch_rng = payload.get("torch_rng_state")
        if not isinstance(torch_rng, Tensor) or torch_rng.dtype is not torch.uint8 or torch_rng.ndim != 1:
            raise CheckpointValidationError("checkpoint torch RNG state is invalid")
        python_rng = payload.get("python_rng_state")
        _validate_python_rng_state(python_rng)
        return ShadowCheckpoint(
            model_state=_clone_state_dict(payload["model_state"]),
            target_state=_clone_state_dict(payload["target_state"]),
            optimizer_state=copy.deepcopy(dict(optimizer_state)),
            epsilon=float(epsilon),
            update_steps=update_steps,
            torch_rng_state=torch_rng.clone(),
            python_rng_state=copy.deepcopy(python_rng),
        )

    def restore_checkpoint_candidate(self, payload: object) -> ShadowCheckpoint:
        candidate = self.validate_checkpoint_candidate(payload)
        self._apply_shadow_checkpoint(candidate)
        self._last_valid_checkpoint = self._capture_checkpoint()
        return candidate

    def rollback_to_last_valid_checkpoint(self) -> None:
        candidate = getattr(self, "_last_valid_checkpoint", None)
        if candidate is not None:
            self._apply_shadow_checkpoint(candidate)

    def _capture_checkpoint(self) -> ShadowCheckpoint:
        return ShadowCheckpoint(
            model_state=_clone_state_dict(self.q_net.state_dict()),
            target_state=_clone_state_dict(self.target_net.state_dict()),
            optimizer_state=copy.deepcopy(self.optimizer.state_dict()),
            epsilon=float(self.epsilon),
            update_steps=int(self.update_steps),
            torch_rng_state=torch.get_rng_state().clone(),
            python_rng_state=copy.deepcopy(random.getstate()),
        )

    def _training_state_is_finite(self) -> bool:
        for network in (self.q_net, self.target_net):
            if any(not torch.isfinite(value).all().item() for value in network.state_dict().values()):
                return False
        for state in self.optimizer.state.values():
            for value in state.values():
                if isinstance(value, Tensor) and not torch.isfinite(value).all().item():
                    return False
        return True

    def _apply_shadow_checkpoint(self, candidate: ShadowCheckpoint) -> None:
        model_backup = _clone_state_dict(self.q_net.state_dict())
        target_backup = _clone_state_dict(self.target_net.state_dict())
        optimizer_backup = copy.deepcopy(self.optimizer.state_dict())
        scalar_backup = (self.epsilon, self.update_steps)
        torch_rng_backup = torch.get_rng_state()
        python_rng_backup = random.getstate()
        try:
            with self._state_lock:
                self.q_net.load_state_dict(candidate.model_state, strict=True)
                self.target_net.load_state_dict(candidate.target_state, strict=True)
                if candidate.optimizer_state is not None:
                    self.optimizer.load_state_dict(candidate.optimizer_state)
                self.epsilon = candidate.epsilon
                self.update_steps = candidate.update_steps
                if candidate.torch_rng_state is not None:
                    torch.set_rng_state(candidate.torch_rng_state)
                if candidate.python_rng_state is not None:
                    random.setstate(candidate.python_rng_state)
        except Exception:
            with self._state_lock:
                self.q_net.load_state_dict(model_backup, strict=True)
                self.target_net.load_state_dict(target_backup, strict=True)
                self.optimizer.load_state_dict(optimizer_backup)
                self.epsilon, self.update_steps = scalar_backup
                torch.set_rng_state(torch_rng_backup)
                random.setstate(python_rng_backup)
            raise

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


def _clone_state_dict(payload: Mapping[str, Tensor]) -> dict[str, Tensor]:
    return {str(name): value.detach().clone() for name, value in payload.items()}


def _validate_python_rng_state(state: object) -> None:
    if not isinstance(state, tuple) or len(state) != 3:
        raise CheckpointValidationError("checkpoint Python RNG state is invalid")
    try:
        random.Random().setstate(state)
    except (TypeError, ValueError) as exc:
        raise CheckpointValidationError("checkpoint Python RNG state is invalid") from exc
