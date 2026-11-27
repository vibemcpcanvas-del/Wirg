"""Runtime composition and authority-gated statistical research runner."""

from __future__ import annotations

import math
import threading
import time
from dataclasses import dataclass, replace
from typing import Callable, Protocol

from .adapters import (
    ControllerAdapter,
    EventAttribution,
    InputTelemetryBuffer,
    KinematicAction,
    SensorAdapter,
    SensorCallbacks,
    SimulationGate,
    StateFeeder,
    TelemetryContextStateFeeder,
    FocusMismatchError,
    Win32ControllerAdapter,
    Win32SensorAdapter,
)
from .authority import AuthorityState, ControlAuthority
from .config import (
    ACTIONS,
    OBSERVATION_RATE_HZ,
    REWARD_MAXIMUM,
    REWARD_MINIMUM,
    KeymapConfig,
    default_keymap,
)
from .environment import GameEnv, ObservationStatus, StateObservation, validate_state_values
from .integrity_critic import CircuitBreaker, IntegrityCritic
from .learning import DualStreamOnlineAgent
from .presentation import PresentationEvent, PresentationScheduler, RunnerStatus


class PresentationRuntime(PresentationScheduler, Protocol):
    def run(self) -> None: ...


@dataclass(frozen=True)
class _Transition:
    state: tuple[float, ...]
    time_series: object
    action_index: int
    authority_generation: int


@dataclass(frozen=True)
class _InputPolicy:
    action_indices: tuple[int, ...]
    action_keys: dict[str, tuple[str, ...]]
    refresh_intervals: dict[str, float]


class RunnerApplication:
    """Coordinates offline telemetry, model work, supervision and adapters."""

    def __init__(
        self,
        sensor: SensorAdapter,
        controller: ControllerAdapter,
        presentation: PresentationRuntime,
        state_feeder: StateFeeder | None = None,
        environment: GameEnv | None = None,
        agent: DualStreamOnlineAgent | None = None,
        clock: Callable[[], float] = time.monotonic,
        sleeper: Callable[[float], object] = time.sleep,
        loop_interval: float = 0.05,
        behavior_model: object | None = None,
        integrity_critic: IntegrityCritic | None = None,
        observation_max_age: float = 2.0,
        keymap: KeymapConfig | None = None,
    ) -> None:
        if not math.isfinite(loop_interval) or loop_interval <= 0:
            raise ValueError("loop interval must be positive and finite")
        if not math.isfinite(observation_max_age) or observation_max_age <= 0:
            raise ValueError("observation maximum age must be positive and finite")
        self.sensor = sensor
        self.controller = controller
        self.presentation = presentation
        self.keymap = default_keymap() if keymap is None else keymap
        self.environment = GameEnv() if environment is None else environment
        self.agent = DualStreamOnlineAgent() if agent is None else agent
        sensor_telemetry = getattr(sensor, "telemetry", None)
        feeder_telemetry = getattr(state_feeder, "telemetry", None)
        self.telemetry = sensor_telemetry or feeder_telemetry or InputTelemetryBuffer()
        self.state_feeder = (
            TelemetryContextStateFeeder(self.telemetry, clock=clock)
            if state_feeder is None else state_feeder
        )
        self.behavior_model = behavior_model
        self.integrity_critic = IntegrityCritic() if integrity_critic is None else integrity_critic
        self.breaker = CircuitBreaker()
        self.authority = ControlAuthority(clock)
        self.simulation = SimulationGate()
        self.attribution = controller.attribution if isinstance(controller, Win32ControllerAdapter) else EventAttribution(clock)
        if isinstance(sensor, Win32SensorAdapter) and isinstance(controller, Win32ControllerAdapter):
            sensor.attribution = self.attribution
        self._clock = clock
        self._input_rules_started_at = float(clock())
        self._last_key_dispatch: dict[str, float] = {}
        refresh_intervals = [
            rule.refresh_interval_seconds
            for rule in self.keymap.input_rules
            if rule.refresh_interval_seconds is not None
        ]
        self._maximum_input_rule_duration = min(refresh_intervals) if refresh_intervals else None
        self._sleeper = sleeper
        self._loop_interval = loop_interval
        self._observation_max_age = observation_max_age
        self._observation_interval = 1.0 / OBSERVATION_RATE_HZ
        self._next_observation_at = float("-inf")
        self._last_transition: _Transition | None = None
        self._stop_requested = threading.Event()
        self._worker: threading.Thread | None = None
        self._started = False
        self._worker_error: BaseException | None = None
        self._diagnostic = "idle"
        self._feeder_statuses: list[str] = []
        self._step_jitter: list[float] = []
        self._lock_jitter: list[float] = []
        self._last_authority_lock_wait: float | None = None
        self._candidate_lock = threading.Lock()
        self._pending_checkpoint_candidate: object | None = None

    @property
    def failure(self) -> BaseException | None:
        return self._worker_error

    @property
    def diagnostic(self) -> str:
        return self._diagnostic

    def arm(self) -> None:
        self.authority.arm()
        self.breaker.reset()
        self._worker_error = None
        self._last_transition = None
        self._diagnostic = "armed by operator"
        self._sync_context_margin()
        self._post_status()

    def disarm(self) -> None:
        self.authority.disarm()
        self._last_transition = None
        self._diagnostic = "disarmed by operator"
        self._post_status()

    def toggle_arm(self) -> None:
        current = self.authority.toggle_arm()
        if current is AuthorityState.ARMED:
            self.breaker.reset()
            self._worker_error = None
            self.environment.sync_after_human(self._clock())
            self._diagnostic = "armed by operator"
        elif current is AuthorityState.DISARMED:
            self._last_transition = None
            self._diagnostic = "disarmed by operator"
        self._sync_context_margin()
        self._post_status()

    def human_input(self) -> None:
        now = self._clock()
        if self.authority.human_input(now):
            self.environment.apply_human_intervention()
            self.telemetry.record("human_override", now, authority="revoked")
            self._last_transition = None
            self._diagnostic = "human input observed. Authority revoked for handoff"
        self._post_status()

    def queue_checkpoint_candidate(self, payload: object) -> None:
        """Queue an untrusted candidate for shadow validation at the next step boundary."""
        with self._candidate_lock:
            self._pending_checkpoint_candidate = payload

    def step(self) -> bool:
        if self._stop_requested.is_set():
            return False
        now = self._clock()
        before = self.authority.state
        after = self.authority.advance(now)
        if before is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE and after is AuthorityState.HANDOFF_COOLDOWN:
            deadline = self.authority.deadline
            if deadline is None:
                self._trip("handoff cooldown deadline missing")
                return True
            self.environment.sync_after_human(now, deadline)
        if before is not after:
            self._post_status()

        try:
            self._apply_queued_checkpoint_candidate()
            self._sample_if_due(now)
            if self.breaker.tripped:
                return True
            lock_started_at = time.perf_counter()
            with self.authority.authorized_step() as authorization:
                lock_wait = time.perf_counter() - lock_started_at
                if self._last_authority_lock_wait is not None:
                    self._lock_jitter.append(abs(lock_wait - self._last_authority_lock_wait))
                    self._lock_jitter = self._lock_jitter[-128:]
                self._last_authority_lock_wait = lock_wait
                if authorization is None:
                    self._last_transition = None
                    return True
                observation = self._read_observation(now)
                self._feeder_statuses.append(observation.status.value)
                self._feeder_statuses = self._feeder_statuses[-128:]
                if observation.status is not ObservationStatus.VALID:
                    raise ValueError(observation.detail or f"state observation is {observation.status.value.lower()}")
                state = validate_state_values(observation.values or ())
                self.environment.update_raw_state(state)
                time_series = self.agent.get_current_time_series_tensor()

                previous = self._last_transition
                if (
                    previous is not None
                    and previous.authority_generation == self.authority.generation
                    and observation.task_reward is not None
                ):
                    reward = observation.task_reward
                    if isinstance(reward, bool) or not isinstance(reward, (int, float)) or not math.isfinite(reward):
                        raise ValueError("external task reward must be finite numeric data")
                    clipped_reward = max(REWARD_MINIMUM, min(REWARD_MAXIMUM, float(reward)))
                    self.agent.online_learn(
                        previous.state, previous.time_series, previous.action_index,
                        clipped_reward, state, time_series, authorization,
                    )
                self._last_transition = None

                if self.environment.action_ready(now):
                    policy = self._input_policy(state, now)
                    if policy is None:
                        action_index = self.agent.choose_action(state, time_series, authorization)
                        selected_key = None
                        duration_limit = self._maximum_input_rule_duration
                    else:
                        action_index = self.agent.choose_action(
                            state, time_series, authorization,
                            allowed_action_indices=policy.action_indices,
                        )
                        if isinstance(action_index, bool) or not isinstance(action_index, int):
                            raise ValueError("agent selected an invalid action index")
                        if action_index not in policy.action_indices:
                            raise ValueError("agent selected an action rejected by applicable input rules")
                        action_name = ACTIONS[action_index]
                        candidate_keys = policy.action_keys[action_name]
                        selected_key = candidate_keys[0] if candidate_keys else None
                        duration_limit = self._rule_duration_limit(now, selected_key, policy.refresh_intervals)
                    if isinstance(action_index, bool) or not isinstance(action_index, int) or not 0 <= action_index < len(ACTIONS):
                        raise ValueError("agent selected an action outside the configured action set")
                    action_name = ACTIONS[action_index]
                    action = self._make_action(action_name, selected_key, duration_limit)
                    marker = self.attribution.issue()
                    authorization.assert_current()
                    if isinstance(self.controller, Win32ControllerAdapter):
                        self.controller.dispatch(action, authorization, marker)
                    else:
                        self.controller.dispatch(action, authorization)
                    try:
                        authorization.assert_current()
                    except PermissionError:
                        self._last_transition = None
                        self._post_status()
                        return True
                    if selected_key is not None:
                        self._last_key_dispatch[selected_key] = now
                    self.environment.record_action(action_name, now, action.inter_action_delay)
                    if isinstance(self.state_feeder, TelemetryContextStateFeeder):
                        self.state_feeder.record_action(action, now)
                    self._last_transition = _Transition(
                        state, time_series, action_index, self.authority.generation,
                    )
                    self._evaluate_integrity()
                self._sync_context_margin()
                if self._diagnostic.startswith("waiting for authorized target focus"):
                    self._diagnostic = "armed by operator"
                self._post_status()
                return True
        except FocusMismatchError as exc:
            self._last_transition = None
            self._diagnostic = f"waiting for authorized target focus: {exc}"
            self._post_status()
            return True
        except Exception as exc:
            self._last_transition = None
            if self.authority.state is AuthorityState.ARMED:
                self._trip(f"step validation or dispatch fault: {exc}")
            self._post_status()
            raise

    def shutdown(self) -> None:
        try:
            self.authority.shutdown(self.agent.save_model)
        finally:
            self._stop_requested.set()
            try:
                self.sensor.stop()
            finally:
                self.presentation.post(PresentationEvent("close"))

    def run(self) -> None:
        if self._started:
            raise RuntimeError("application is already running")
        self._started = True
        callbacks = SensorCallbacks(self.human_input, self.toggle_arm, self.shutdown)
        try:
            self.sensor.start(callbacks, self.simulation)
            self._worker = threading.Thread(target=self._run_worker, name="adaptive-runner", daemon=True)
            self._worker.start()
            self.presentation.run()
        except Exception:
            self.shutdown()
            raise
        finally:
            self.shutdown()
            if self._worker is not None and self._worker is not threading.current_thread():
                self._worker.join(timeout=2.0)
        if self._worker_error is not None:
            raise RuntimeError("runner stopped after a runtime fault") from self._worker_error

    def _read_observation(self, now: float) -> StateObservation:
        raw = self.state_feeder.read()
        if isinstance(raw, StateObservation):
            try:
                status = ObservationStatus(raw.status)
                if status is not ObservationStatus.VALID:
                    return StateObservation(None, now, status, detail=raw.detail)
                if isinstance(raw.timestamp, bool) or not isinstance(raw.timestamp, (int, float)):
                    raise ValueError("state timestamp is invalid")
                timestamp = float(raw.timestamp)
                if not math.isfinite(timestamp):
                    raise ValueError("state timestamp is invalid")
                age = now - timestamp
                if age < 0:
                    raise ValueError("state timestamp is in the future")
                if age > self._observation_max_age:
                    return StateObservation(None, now, ObservationStatus.STALE, detail="state observation is stale")
                values = validate_state_values(raw.values or ())
                reward = raw.task_reward
                if reward is not None and (
                    isinstance(reward, bool)
                    or not isinstance(reward, (int, float))
                    or not math.isfinite(float(reward))
                ):
                    raise ValueError("task reward must be finite numeric data")
                return StateObservation(values, timestamp, status, None if reward is None else float(reward))
            except (TypeError, ValueError, OverflowError) as exc:
                return StateObservation(None, now, ObservationStatus.INVALID, detail=str(exc))
        try:
            values = validate_state_values(raw)
        except (TypeError, ValueError) as exc:
            return StateObservation(None, now, ObservationStatus.INVALID, detail=str(exc))
        return StateObservation(values, now, ObservationStatus.VALID)

    def _sample_if_due(self, now: float) -> None:
        if now < self._next_observation_at:
            return
        observation = self.sensor.sample()
        self.agent.append_observation(observation)
        sensor_telemetry = getattr(self.sensor, "telemetry", None)
        if sensor_telemetry is not self.telemetry:
            self.telemetry.record("sample", now, observation=[float(value) for value in observation])
        context_reader = getattr(self.sensor, "context", None)
        if callable(context_reader):
            context = context_reader()
            updater = getattr(self.state_feeder, "update_context", None)
            if callable(updater):
                updater(
                    focus_valid=bool(context.get("focus_valid")),
                    screen_bounds_valid=bool(context.get("screen_bounds_valid")),
                    caps_lock=bool(context.get("caps_lock")),
                    ime=bool(context.get("ime")),
                    breaker_margin=self.breaker.margin,
                )
            if isinstance(self.controller, Win32ControllerAdapter) and (
                not context.get("focus_valid") or not context.get("screen_bounds_valid")
            ):
                raise FocusMismatchError("foreground focus or screen bounds are invalid")
        if isinstance(self.state_feeder, TelemetryContextStateFeeder):
            if self.state_feeder.telemetry is not self.telemetry:
                self.state_feeder.record_sample(now, observation)
        self._next_observation_at = now + self._observation_interval

    def _input_policy(self, state: tuple[float, ...], now: float) -> _InputPolicy | None:
        active_rules = tuple(rule for rule in self.keymap.input_rules if rule.applies(state))
        if not active_rules:
            return None

        allowed_keys = set(active_rules[0].keys)
        for rule in active_rules[1:]:
            allowed_keys.intersection_update(rule.keys)
        if not allowed_keys:
            raise ValueError("conflict between applicable input rules leaves no allowed keys")

        minimum_intervals: dict[str, float] = {}
        refresh_intervals: dict[str, float] = {}
        for rule in active_rules:
            for key in rule.keys:
                minimum_intervals[key] = max(
                    minimum_intervals.get(key, 0.0), rule.minimum_interval_seconds,
                )
                if rule.refresh_interval_seconds is not None:
                    refresh_intervals[key] = min(
                        refresh_intervals.get(key, rule.refresh_interval_seconds),
                        rule.refresh_interval_seconds,
                    )
        if any(minimum_intervals[key] > interval for key, interval in refresh_intervals.items()):
            raise ValueError("conflict between applicable input timing rules")

        due_keys = {
            key for key, interval in refresh_intervals.items()
            if now - self._last_key_dispatch.get(key, self._input_rules_started_at) >= interval
        }
        if due_keys - allowed_keys:
            raise ValueError("conflict between a required key refresh and applicable key restrictions")
        selected_keys = due_keys if due_keys else allowed_keys
        action_keys: dict[str, tuple[str, ...]] = {}
        for action_name in ACTIONS:
            if action_name == "WAIT":
                if not due_keys:
                    action_keys[action_name] = ()
                continue
            possible = self.keymap.noise_keys if action_name == "NOISE" else (self.keymap.action_keys[action_name],)
            eligible = tuple(
                key for key in possible
                if key in selected_keys
                and (
                    key not in self._last_key_dispatch
                    or now - self._last_key_dispatch[key] >= minimum_intervals.get(key, 0.0)
                )
            )
            if eligible:
                action_keys[action_name] = eligible
        action_indices = tuple(ACTIONS.index(name) for name in action_keys)
        if not action_indices:
            raise ValueError("conflict between applicable input rules leaves no eligible action")
        return _InputPolicy(action_indices, action_keys, refresh_intervals)

    def _rule_duration_limit(
        self, now: float, selected_key: str | None, refresh_intervals: dict[str, float],
    ) -> float | None:
        limits = []
        if self._maximum_input_rule_duration is not None:
            limits.append(self._maximum_input_rule_duration)
        for key, interval in refresh_intervals.items():
            last_action = now if key == selected_key else self._last_key_dispatch.get(
                key, self._input_rules_started_at,
            )
            limits.append(max(0.0, last_action + interval - now))
        return min(limits) if limits else None

    def _make_action(
        self, action_name: str, key_name: str | None = None, maximum_duration: float | None = None,
    ) -> KinematicAction:
        kind = "wait" if action_name == "WAIT" else "key"
        if self.behavior_model is not None:
            action = self.behavior_model.sample_kinematic_action(action_name, kind)
        else:
            action = KinematicAction(action_name, kind, 0.08, 0.35)
        if maximum_duration is not None:
            dwell = min(action.dwell_duration, maximum_duration)
            delay = min(action.inter_action_delay, max(0.0, maximum_duration - dwell))
            action = replace(action, dwell_duration=dwell, inter_action_delay=delay)
        return replace(action, key=key_name)

    def _evaluate_integrity(self) -> None:
        summary = self.telemetry.summary()
        model_values: list[object] = []
        network = getattr(self.agent, "q_net", None)
        if network is not None:
            for value in network.state_dict().values():
                if not bool(value.isfinite().all()):
                    model_values.append(float("nan"))
                    break
        report = self.integrity_critic.analyze({
            "intervals": summary.get("intervals", ()),
            "actions": summary.get("actions", ()),
            "feeder_statuses": self._feeder_statuses,
            "lock_jitter": self._lock_jitter,
            "step_jitter": self._step_jitter,
            "model_values": model_values,
        })
        if report["trip"]:
            if report["model_divergence"]:
                rollback = getattr(self.agent, "rollback_to_last_valid_checkpoint", None)
                if callable(rollback):
                    rollback()
            self._trip("integrity critic: " + ", ".join(report["reasons"]))

    def _apply_queued_checkpoint_candidate(self) -> None:
        with self._candidate_lock:
            payload = self._pending_checkpoint_candidate
            self._pending_checkpoint_candidate = None
        if payload is None:
            return
        restore = getattr(self.agent, "restore_checkpoint_candidate", None)
        if not callable(restore):
            self._trip("agent does not support versioned checkpoint recovery")
            return
        try:
            candidate = restore(payload)
        except Exception as exc:
            self._trip(f"checkpoint candidate rejected in shadow validation: {exc}")
            return
        self._diagnostic = f"checkpoint shadow swap validated at update {candidate.update_steps}"
        self._post_status()

    def _trip(self, reason: str) -> None:
        self.breaker.trip(reason)
        self.authority.fail_closed()
        self._last_transition = None
        self._diagnostic = reason
        self._sync_context_margin()
        self._post_status()

    def _sync_context_margin(self) -> None:
        updater = getattr(self.state_feeder, "update_context", None)
        if not callable(updater):
            return
        try:
            reader = getattr(self.sensor, "context", None)
            context = reader() if callable(reader) else {}
            updater(
                focus_valid=bool(context.get("focus_valid", True)),
                screen_bounds_valid=bool(context.get("screen_bounds_valid", True)),
                caps_lock=bool(context.get("caps_lock", False)),
                ime=bool(context.get("ime", False)),
                breaker_margin=self.breaker.margin,
            )
        except Exception:
            self.breaker.trip("system context could not be refreshed")

    def _run_worker(self) -> None:
        while not self._stop_requested.is_set():
            started_at = self._clock()
            try:
                self.step()
            except BaseException as exc:
                self._worker_error = exc
                if self.authority.state is AuthorityState.ARMED:
                    self._trip(f"worker fault: {exc}")
                else:
                    self._diagnostic = f"paused after worker fault: {exc}"
                    self._post_status()
            elapsed = max(0.0, self._clock() - started_at)
            self._step_jitter.append(abs(elapsed - self._loop_interval))
            self._step_jitter = self._step_jitter[-128:]
            self._stop_requested.wait(max(0.0, self._loop_interval - elapsed))

    def _post_status(self) -> None:
        snapshot = self.environment.snapshot()
        reason = self.breaker.reason if self.breaker.tripped else snapshot.last_reason
        if self._diagnostic and self._diagnostic != "idle":
            reason = self._diagnostic
        if self._worker_error is not None:
            reason = f"Paused: {self._worker_error}"
        self.presentation.post(PresentationEvent(
            "status",
            RunnerStatus(
                active=self.authority.active and not self.breaker.tripped,
                score=snapshot.score,
                epsilon=self.agent.epsilon,
                reason=reason,
            ),
        ))


def main(argv: list[str] | None = None) -> int:
    from .cli import main as cli_main

    return cli_main(argv, include_sandbox=False)
