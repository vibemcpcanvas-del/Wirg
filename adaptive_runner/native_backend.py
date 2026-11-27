"""In-memory consumer model synthesis, calibration, and fail-closed pre-flight."""

from __future__ import annotations

import math
from dataclasses import dataclass
from pathlib import Path

from .authority import ControlAuthority
from .behavior_model import BehaviorModel, BehaviorSample
from .config import ACTIONS, STATE_DIM
from .integrity_critic import IntegrityCritic, evaluate_delete_pending_lifecycle
from .learning import DualStreamOnlineAgent


class NativeBackendError(RuntimeError):
    """Raised when internal model preparation or a safety invariant fails."""


@dataclass(frozen=True)
class NativeBackend:
    behavior_model: BehaviorModel
    agent: DualStreamOnlineAgent
    preflight: dict[str, str]


def build_native_backend(*, workspace: Path | str | None = None) -> NativeBackend:
    """Create and verify the consumer's models without reading or writing files."""
    del workspace
    try:
        behavior_model = _calibrate_behavior_model()
        _verify_behavior_model(behavior_model)
        _verify_integrity_baseline()
        _verify_lifecycle_baseline()
        agent = _adapt_agent_in_memory()
    except NativeBackendError:
        raise
    except Exception as exc:
        raise NativeBackendError("내부 모델 준비 또는 사전 검증에 실패했습니다.") from exc
    return NativeBackend(
        behavior_model=behavior_model,
        agent=agent,
        preflight={"behavior_model": "pass", "integrity": "pass", "lifecycle": "pass"},
    )


def _calibrate_behavior_model() -> BehaviorModel:
    samples = tuple(
        BehaviorSample(
            dwell=0.035 + (index % 5) * 0.009,
            interval=0.24 + (index % 7) * 0.027,
            velocity=0.18 + (index % 6) * 0.11,
            jerk=0.04 + (index % 4) * 0.17,
            session="native-consumer-calibration",
            participant="internal",
        )
        for index in range(28)
    )
    return BehaviorModel(samples, seed=17)


def _verify_behavior_model(model: BehaviorModel) -> None:
    if len(model.samples) < 8:
        raise NativeBackendError("내부 동작 모델의 보정 표본이 부족합니다.")
    for action in ACTIONS:
        sample = model.sample_action(action)
        values = (sample.dwell, sample.interval, sample.velocity, sample.jerk)
        if any(not math.isfinite(value) or value < 0 for value in values):
            raise NativeBackendError("내부 동작 모델의 검증에 실패했습니다.")


def _verify_integrity_baseline() -> None:
    telemetry = {
        "intervals": [0.23 + (index % 9) * 0.031 for index in range(28)],
        "actions": [ACTIONS[index % len(ACTIONS)] for index in range(28)],
        "feeder_statuses": ["VALID"] * 28,
        "lock_jitter": [0.0] * 28,
        "step_jitter": [0.0] * 28,
        "model_values": [0.0] * 28,
    }
    result = IntegrityCritic().analyze(telemetry)
    if result["trip"]:
        raise NativeBackendError("내부 무결성 사전 검증에 실패했습니다.")


def _verify_lifecycle_baseline() -> None:
    identity = {"FILE_OBJECT": "native-file", "CONTROL_AREA": "native-image"}
    events = [
        {"event": "T0_FILE_OPEN", "FILE_OBJECT": identity["FILE_OBJECT"]},
        {"event": "T2_IMAGE_SECTION", **identity},
        {"event": "T3_NAMESPACE_UNLINKED", "FILE_OBJECT": identity["FILE_OBJECT"]},
        {
            "event": "T4_ANOMALOUS_PROCESS",
            "CONTROL_AREA": identity["CONTROL_AREA"],
            "ParentPID": 1,
            "FileOpenNameAvailable": True,
        },
    ]
    result = evaluate_delete_pending_lifecycle(events)
    checks = result.get("invariants", result.get("checks", {}))
    if result.get("fail_closed", False) or result.get("decision") != "clean" or any(
        item["status"] != "pass" for item in checks.values()
    ):
        raise NativeBackendError("lifecycle pre-flight 내부 수명주기 검증에 실패했습니다.")


def _adapt_agent_in_memory() -> DualStreamOnlineAgent:
    # Native consumers must never restore a developer or user checkpoint.
    agent = DualStreamOnlineAgent(
        checkpoint_path=None,
        load_checkpoint=False,
    )

    authority = ControlAuthority()
    authority.arm()
    state = [0.0] * STATE_DIM
    sequence = agent.get_current_time_series_tensor()
    try:
        with authority.authorized_step() as authorization:
            if authorization is None:
                raise NativeBackendError("내부 학습 권한을 만들 수 없습니다.")
            agent.online_learn(
                state,
                sequence,
                ACTIONS.index("WAIT"),
                0.0,
                state,
                sequence,
                authorization,
            )
    finally:
        authority.fail_closed()
    if agent.update_steps != 1:
        raise NativeBackendError("내부 모델 적응 검증에 실패했습니다.")
    return agent
