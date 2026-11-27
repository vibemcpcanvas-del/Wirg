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


def evaluate_delete_pending_lifecycle(events: Sequence[dict[str, object]]) -> dict[str, object]:
    """Correlate an offline file/image/process trace and fail closed on ambiguity."""
    rows = [dict(row) for row in events]
    names = [str(row.get("event", row.get("type", ""))).upper() for row in rows]
    allowed = ("T0_FILE_OPEN", "T1_DELETE_MARKED", "T2_IMAGE_SECTION",
               "T3_NAMESPACE_UNLINKED", "T4_ANOMALOUS_PROCESS")
    if any(name not in allowed for name in names):
        raise ValueError("lifecycle trace contains an unknown event")
    positions = {name: [i for i, value in enumerate(names) if value == name] for name in allowed}
    reasons: list[str] = []
    for name, indexes in positions.items():
        if len(indexes) > 1:
            reasons.append(f"ambiguous duplicate event {name}")
    first = {name: indexes[0] for name, indexes in positions.items() if indexes}
    if not all(name in first for name in ("T0_FILE_OPEN", "T2_IMAGE_SECTION", "T4_ANOMALOUS_PROCESS")):
        reasons.append("required open, image-section, or process event is missing")
    if all(name in first for name in ("T0_FILE_OPEN", "T2_IMAGE_SECTION", "T4_ANOMALOUS_PROCESS")):
        if not first["T0_FILE_OPEN"] < first["T2_IMAGE_SECTION"] < first["T4_ANOMALOUS_PROCESS"]:
            reasons.append("open, image-section, and process events are out of order")
    if "T3_NAMESPACE_UNLINKED" in first and "T2_IMAGE_SECTION" in first:
        if not first["T2_IMAGE_SECTION"] < first["T3_NAMESPACE_UNLINKED"]:
            reasons.append("namespace-unlink event precedes image-section creation")
    if "T1_DELETE_MARKED" in first and "T0_FILE_OPEN" in first:
        if first["T1_DELETE_MARKED"] < first["T0_FILE_OPEN"]:
            reasons.append("delete-marked event precedes file open")
    if "T3_NAMESPACE_UNLINKED" in first and "T4_ANOMALOUS_PROCESS" in first:
        if not first["T3_NAMESPACE_UNLINKED"] < first["T4_ANOMALOUS_PROCESS"]:
            reasons.append("process event precedes namespace unlink")

    values: dict[str, list[str]] = {"FILE_OBJECT": [], "CONTROL_AREA": [], "ParentPID": []}
    required = {"T0_FILE_OPEN": ("FILE_OBJECT",), "T1_DELETE_MARKED": ("FILE_OBJECT",),
                "T2_IMAGE_SECTION": ("FILE_OBJECT", "CONTROL_AREA"),
                "T3_NAMESPACE_UNLINKED": ("FILE_OBJECT",),
                "T4_ANOMALOUS_PROCESS": ("CONTROL_AREA", "ParentPID")}
    aliases = {"FILE_OBJECT": ("FILE_OBJECT",), "CONTROL_AREA": ("CONTROL_AREA",),
               "ParentPID": ("ParentPID", "parent_pid")}
    for name, row in zip(names, rows):
        for field, field_aliases in aliases.items():
            supplied = [row[alias] for alias in field_aliases
                        if alias in row and row[alias] is not None and str(row[alias]).strip()]
            if not supplied:
                if field in required[name]:
                    reasons.append(f"{name} is missing {field}")
                continue
            normalized = [str(value).strip() for value in supplied]
            if len(set(normalized)) != 1:
                reasons.append(f"{name} has contradictory {field} aliases")
            values[field].extend(normalized)
    for field, observed in values.items():
        if not observed or len(set(observed)) != 1:
            reasons.append(f"{field} linkage is missing or contradictory")
    if "T3_NAMESPACE_UNLINKED" in first and "T4_ANOMALOUS_PROCESS" in first:
        if first["T3_NAMESPACE_UNLINKED"] < first["T4_ANOMALOUS_PROCESS"]:
            if "FileOpenNameAvailable" not in rows[first["T4_ANOMALOUS_PROCESS"]]:
                reasons.append("process event is missing FileOpenNameAvailable")

    image_index = first.get("T2_IMAGE_SECTION", -1)
    delete_indexes = positions["T1_DELETE_MARKED"]
    d01 = any(index < image_index for index in delete_indexes)
    unlink_index = first.get("T3_NAMESPACE_UNLINKED", -1)
    process_index = first.get("T4_ANOMALOUS_PROCESS", -1)
    process = rows[process_index] if process_index >= 0 else {}
    d02 = (unlink_index >= 0 and process_index > unlink_index
           and process.get("FileOpenNameAvailable") is False)
    path_failures = sorted({str(row.get(key)).upper() for row in rows
                            for key in ("status", "path_status", "status_code")
                            if str(row.get(key, "")).upper() in
                            {"STATUS_DELETE_PENDING", "STATUS_OBJECT_NAME_NOT_FOUND"}})
    linkage_complete = not reasons
    violations = [code for code, active in (("D-01", d01), ("D-02", d02)) if active]
    fail_closed_reasons = [*reasons, *(f"{code} invariant violated" for code in violations)]
    fail_closed = bool(fail_closed_reasons)
    decision = "fail_closed" if not linkage_complete else "anomalous" if violations else "clean"
    evidence = [{**row} for row in rows]
    return {
        "decision": decision, "fail_closed": fail_closed, "linkage_complete": linkage_complete,
        "fail_closed_reasons": fail_closed_reasons, "violations": violations, "evidence": evidence,
        "path_lookup_failures": path_failures,
        "invariants": {
            "D-01": {"status": "violation" if d01 else "pass", "description": "Delete-before-image-section"},
            "D-02": {"status": "violation" if d02 else "pass", "description": "Unlinked image process without open name"},
            "D-03": {"status": "pass", "description": "Path lookup failures do not suppress correlated findings"},
            "D-04": {"status": "pass" if linkage_complete else "fail_closed",
                     "description": "FILE_OBJECT, CONTROL_AREA, and parent PID linkage",
                     "reasons": reasons},
        },
    }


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
