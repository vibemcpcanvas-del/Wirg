"""Internal behavioral-integrity diagnostics and fail-closed circuit breaker."""

from __future__ import annotations

import math
import threading
from collections import Counter
from typing import Sequence


class IntegrityCritic:
    def __init__(
        self,
        periodic_tolerance: float = 0.005,
        minimum_samples: int = 8,
        jitter_limit: float = 0.05,
    ) -> None:
        self.periodic_tolerance = periodic_tolerance
        self.minimum_samples = minimum_samples
        self.jitter_limit = jitter_limit

    def analyze(self, telemetry: dict[str, Sequence[object]]) -> dict[str, object]:
        intervals = _finite_values(telemetry.get("intervals", ()))
        actions = [str(value) for value in telemetry.get("actions", ())]
        statuses = [str(value).upper() for value in telemetry.get("feeder_statuses", ())]
        lock_jitter = _finite_values(telemetry.get("lock_jitter", ()))
        step_jitter = _finite_values(telemetry.get("step_jitter", ()))
        model_values = _finite_values(telemetry.get("model_values", ()))
        model_non_finite = any(not _is_finite(value) for value in telemetry.get("model_values", ()))

        periodic_fraction = 0.0
        if intervals:
            periodic_fraction = sum(abs(value - 0.35) <= self.periodic_tolerance for value in intervals) / len(intervals)
        periodic_collapse = len(intervals) >= self.minimum_samples and _coefficient_of_variation(intervals) <= 0.02
        fixed_artifact = len(intervals) >= self.minimum_samples and periodic_fraction >= 0.9
        entropy = _entropy(actions)
        entropy_collapse = len(actions) >= self.minimum_samples and entropy <= 1.0e-12
        unavailable = [status for status in statuses if status in {"MISSING", "STALE", "INVALID"}]
        missing_rate = len(unavailable) / max(1, len(statuses))
        max_jitter = max(lock_jitter + step_jitter, default=0.0)
        model_divergence = model_non_finite or any(abs(value) > 1.0e6 for value in model_values)
        reasons = []
        if fixed_artifact or periodic_collapse:
            reasons.append("cadence periodicity collapse")
        if entropy_collapse:
            reasons.append("action entropy collapse")
        if missing_rate > 0.2:
            reasons.append("state feeder unavailable or stale")
        if max_jitter > self.jitter_limit:
            reasons.append("lock or step jitter exceeded limit")
        if model_divergence:
            reasons.append("model NaN or divergence")
        return {
            "periodic_collapse": periodic_collapse,
            "fixed_035_artifact": fixed_artifact,
            "fixed_interval_fraction": periodic_fraction,
            "action_entropy": entropy,
            "entropy_collapse": entropy_collapse,
            "missing_stale_rate": missing_rate,
            "max_lock_step_jitter": max_jitter,
            "model_divergence": model_divergence,
            "trip": bool(reasons),
            "reasons": reasons,
        }

    def evaluate_distinguishability(
        self,
        mechanical_scores: Sequence[float],
        held_out_human_scores: Sequence[float],
    ) -> dict[str, float]:
        mechanical = _finite_values(mechanical_scores)
        human = _finite_values(held_out_human_scores)
        if not mechanical or not human:
            raise ValueError("mechanical and held-out human score sets must both be non-empty")
        labels = [0] * len(mechanical) + [1] * len(human)
        scores = [max(0.0, min(1.0, value)) for value in mechanical + human]
        pairs = [(score, label) for score, label in zip(scores, labels)]
        auc = _roc_auc(pairs)
        auprc = _average_precision(pairs)
        brier = sum((score - label) ** 2 for score, label in pairs) / len(pairs)
        threshold = 0.5
        false_alarm_rate = sum(score >= threshold for score in scores[:len(mechanical)]) / len(mechanical)
        return {
            "auroc": auc,
            "auprc": auprc,
            "brier_score": brier,
            "false_alarm_rate": false_alarm_rate,
        }


class CircuitBreaker:
    """One-way fail-closed trip state requiring explicit human reset."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._tripped = False
        self._reason = ""

    @property
    def tripped(self) -> bool:
        with self._lock:
            return self._tripped

    @property
    def reason(self) -> str:
        with self._lock:
            return self._reason

    @property
    def margin(self) -> float:
        return 0.0 if self.tripped else 1.0

    def trip(self, reason: str) -> None:
        with self._lock:
            self._tripped = True
            self._reason = reason

    def reset(self) -> None:
        with self._lock:
            self._tripped = False
            self._reason = ""


def score_integrity_trace(telemetry: dict[str, Sequence[object]]) -> float:
    intervals = _finite_values(telemetry.get("intervals", ()))
    actions = [str(value) for value in telemetry.get("actions", ())]
    entropy = _entropy(actions)
    periodicity = _coefficient_of_variation(intervals) if intervals else 1.0
    score = 0.65 * min(1.0, entropy) + 0.35 * min(1.0, periodicity / 0.25)
    return max(0.0, min(1.0, score))


def score_integrity_windows(
    telemetry: dict[str, Sequence[object]],
    window_size: int = 32,
) -> list[float]:
    """Score contiguous action windows for internal integrity calibration."""
    if isinstance(window_size, bool) or not isinstance(window_size, int) or window_size <= 0:
        raise ValueError("window size must be a positive integer")
    actions = list(telemetry.get("actions", ()))
    intervals = list(telemetry.get("intervals", ()))
    if not actions:
        return []
    if len(actions) <= window_size:
        return [score_integrity_trace({"actions": actions, "intervals": intervals})]
    return [
        score_integrity_trace({
            "actions": actions[start:start + window_size],
            "intervals": intervals[start:start + window_size],
        })
        for start in range(0, len(actions) - window_size + 1, window_size)
    ]


def _finite_values(values: Sequence[object]) -> list[float]:
    return [float(value) for value in values if _is_finite(value)]


def _is_finite(value: object) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(float(value))


def _coefficient_of_variation(values: Sequence[float]) -> float:
    if len(values) < 2:
        return 1.0
    mean = sum(values) / len(values)
    if mean == 0:
        return 0.0 if all(value == 0 for value in values) else 1.0
    deviation = math.sqrt(sum((value - mean) ** 2 for value in values) / len(values))
    return deviation / abs(mean)


def _entropy(values: Sequence[str]) -> float:
    if len(values) < 2:
        return 0.0
    counts = Counter(values)
    return -sum((count / len(values)) * math.log(count / len(values)) for count in counts.values())


def _roc_auc(pairs: Sequence[tuple[float, int]]) -> float:
    positive = [score for score, label in pairs if label == 1]
    negative = [score for score, label in pairs if label == 0]
    wins = sum(1.0 if high > low else 0.5 if high == low else 0.0 for high in positive for low in negative)
    return wins / (len(positive) * len(negative))


def _average_precision(pairs: Sequence[tuple[float, int]]) -> float:
    ordered = sorted(pairs, key=lambda item: item[0], reverse=True)
    positives = sum(label for _, label in ordered)
    if positives == 0:
        return 0.0
    found = 0
    seen = 0
    previous_recall = 0.0
    precision_sum = 0.0
    index = 0
    while index < len(ordered):
        score = ordered[index][0]
        group_end = index + 1
        while group_end < len(ordered) and ordered[group_end][0] == score:
            group_end += 1
        found += sum(label for _, label in ordered[index:group_end])
        seen += group_end - index
        recall = found / positives
        precision_sum += (recall - previous_recall) * (found / seen)
        previous_recall = recall
        index = group_end
    return precision_sum
