"""Empirical motor-control distributions for offline research and replay."""

from __future__ import annotations

import json
import math
import random
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Iterable, Literal

from .adapters import KinematicAction


@dataclass(frozen=True)
class BehaviorSample:
    dwell: float
    interval: float
    velocity: float
    jerk: float
    session: str = ""
    participant: str = ""


class BehaviorModel:
    """Seeded empirical sampler fitted from recorded JSONL session traces."""

    def __init__(self, samples: Iterable[BehaviorSample], seed: int = 0) -> None:
        self.samples = tuple(samples)
        if not self.samples:
            raise ValueError("behavior model requires at least one valid sample")
        self._random = random.Random(seed)
        self.seed = seed

    @classmethod
    def fit(cls, paths: Iterable[Path | str], seed: int = 0) -> BehaviorModel:
        samples = [sample for path in paths for sample in read_trace(path)]
        return cls(samples, seed)

    def sample_action(self, action_id: str = "WAIT", kind: str = "wait", pointer_delta: tuple[int, int] = (0, 0)) -> BehaviorSample:
        return self._random.choice(self.samples)

    def sample_kinematic_action(
        self,
        action_id: str,
        kind: str = "key",
        pointer_delta: tuple[int, int] = (0, 0),
    ) -> KinematicAction:
        sample = self.sample_action(action_id, kind, pointer_delta)
        return KinematicAction(
            action_id=action_id,
            kind=kind,
            dwell_duration=max(0.0, min(5.0, sample.dwell)),
            inter_action_delay=max(0.0, min(30.0, sample.interval)),
            pointer_delta=pointer_delta,
        )

    def save(self, path: Path | str) -> None:
        payload = {"schema_version": 1, "seed": self.seed, "samples": [asdict(item) for item in self.samples]}
        destination = Path(path)
        destination.parent.mkdir(parents=True, exist_ok=True)
        destination.write_text(json.dumps(payload, sort_keys=True, indent=2, allow_nan=False) + "\n", encoding="utf-8")

    @classmethod
    def load(cls, path: Path | str, seed: int | None = None) -> BehaviorModel:
        payload = json.loads(Path(path).read_text(encoding="utf-8"))
        if payload.get("schema_version") != 1 or not isinstance(payload.get("samples"), list):
            raise ValueError("behavior model schema is invalid")
        samples = [_checked_sample(item) for item in payload["samples"]]
        selected_seed = int(payload.get("seed", 0)) if seed is None else seed
        return cls(samples, selected_seed)


def read_trace(path: Path | str) -> list[BehaviorSample]:
    samples: list[BehaviorSample] = []
    with Path(path).open("r", encoding="utf-8") as stream:
        for line_number, line in enumerate(stream, start=1):
            if not line.strip():
                continue
            try:
                payload = json.loads(line)
                if payload.get("event", "action") != "action":
                    continue
                sample = _checked_sample(payload)
            except (json.JSONDecodeError, TypeError, ValueError, KeyError) as exc:
                raise ValueError(f"invalid behavior trace row {line_number} in {path}") from exc
            samples.append(sample)
    return samples


def _checked_sample(payload: object) -> BehaviorSample:
    if not isinstance(payload, dict):
        raise ValueError("behavior sample must be an object")
    raw_values = [payload[name] for name in ("dwell", "interval", "velocity", "jerk")]
    if any(isinstance(value, bool) or not isinstance(value, (int, float)) for value in raw_values):
        raise ValueError("behavior sample values must be numeric and must not be booleans")
    try:
        values = [float(value) for value in raw_values]
    except (OverflowError, TypeError, ValueError) as exc:
        raise ValueError("behavior sample values must be finite") from exc
    if any(not math.isfinite(value) for value in values):
        raise ValueError("behavior sample values must be finite")
    if values[0] < 0 or values[1] < 0:
        raise ValueError("dwell and interval values must not be negative")
    return BehaviorSample(
        *values,
        session=str(payload.get("session", "")),
        participant=str(payload.get("participant", "")),
    )


def evaluate_held_out(
    model: BehaviorModel,
    paths: Iterable[Path | str],
    bootstrap_samples: int = 500,
    seed: int = 0,
) -> dict[str, object]:
    held_out = [sample for path in paths for sample in read_trace(path)]
    if not held_out:
        raise ValueError("held-out evaluation requires at least one sample")
    training_sessions = {sample.session for sample in model.samples}
    held_out_sessions = {sample.session for sample in held_out}
    if not training_sessions or "" in training_sessions or "" in held_out_sessions:
        raise ValueError("held-out evaluation requires explicit non-empty session identifiers")
    if training_sessions & held_out_sessions:
        raise ValueError("held-out sessions overlap behavior-model training sessions")
    if bootstrap_samples <= 0:
        raise ValueError("bootstrap sample count must be positive")
    generator = random.Random(seed)
    features = {}
    feature_names = {
        "dwell": "dwell",
        "inter_action_interval": "interval",
        "velocity": "velocity",
        "jerk": "jerk",
    }
    for report_name, sample_name in feature_names.items():
        training = [getattr(sample, sample_name) for sample in model.samples]
        observed = [getattr(sample, sample_name) for sample in held_out]
        features[report_name] = _distribution_summary(training, observed, bootstrap_samples, generator)
    sessions: dict[str, int] = {}
    participants: dict[str, int] = {}
    for sample in held_out:
        if sample.session:
            sessions[sample.session] = sessions.get(sample.session, 0) + 1
        if sample.participant:
            participants[sample.participant] = participants.get(sample.participant, 0) + 1
    return {
        "sample_count": len(held_out),
        **features["dwell"],
        "features": features,
        "sessions": sessions,
        "participants": participants,
    }


def split_by_group(
    samples: Iterable[BehaviorSample],
    group: Literal["session", "participant"],
    held_out_fraction: float = 0.2,
    seed: int = 0,
) -> tuple[tuple[BehaviorSample, ...], tuple[BehaviorSample, ...]]:
    """Split complete sessions or participants to prevent row-level leakage."""
    if group not in {"session", "participant"}:
        raise ValueError("group must be session or participant")
    if isinstance(held_out_fraction, bool) or not math.isfinite(held_out_fraction) or not 0.0 < held_out_fraction < 1.0:
        raise ValueError("held-out fraction must be between zero and one")
    values = tuple(samples)
    identifiers = {getattr(sample, group) for sample in values}
    if "" in identifiers or len(identifiers) < 2:
        raise ValueError(f"at least two non-empty {group} groups are required")
    ordered = sorted(identifiers)
    random.Random(seed).shuffle(ordered)
    held_out_count = min(len(ordered) - 1, max(1, round(len(ordered) * held_out_fraction)))
    held_out_groups = set(ordered[:held_out_count])
    training = tuple(sample for sample in values if getattr(sample, group) not in held_out_groups)
    held_out = tuple(sample for sample in values if getattr(sample, group) in held_out_groups)
    return training, held_out


def _distribution_summary(
    training: list[float],
    observed: list[float],
    bootstrap_samples: int,
    generator: random.Random,
) -> dict[str, object]:
    quantile_error = sum(
        abs(_quantile(training, probability) - _quantile(observed, probability))
        for probability in (0.25, 0.5, 0.75)
    ) / 3.0
    errors = []
    for _ in range(bootstrap_samples):
        draw = [generator.choice(observed) for _ in observed]
        errors.append(sum(
            abs(_quantile(training, probability) - _quantile(draw, probability))
            for probability in (0.25, 0.5, 0.75)
        ) / 3.0)
    return {
        "quantile_error": quantile_error,
        "ks_statistic": _ks_statistic(training, observed),
        "bootstrap_ci": [_quantile(errors, 0.025), _quantile(errors, 0.975)],
    }


def _quantile(values: list[float], probability: float) -> float:
    ordered = sorted(values)
    position = (len(ordered) - 1) * probability
    lower = int(position)
    upper = min(lower + 1, len(ordered) - 1)
    fraction = position - lower
    return ordered[lower] * (1.0 - fraction) + ordered[upper] * fraction


def _ks_statistic(left: list[float], right: list[float]) -> float:
    support = sorted(set(left) | set(right))
    maximum = 0.0
    for value in support:
        left_cdf = sum(item <= value for item in left) / len(left)
        right_cdf = sum(item <= value for item in right) / len(right)
        maximum = max(maximum, abs(left_cdf - right_cdf))
    return maximum
