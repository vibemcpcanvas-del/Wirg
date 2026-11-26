"""Runtime composition and authority-gated runner loop."""

from __future__ import annotations

import threading
import time
from dataclasses import dataclass
from typing import Callable, Protocol

from .adapters import (
    ControllerAdapter,
    EnvironmentStateFeeder,
    PynputControllerAdapter,
    PynputSensorAdapter,
    SensorAdapter,
    SensorCallbacks,
    SimulationGate,
    StateFeeder,
)
from .authority import AuthorityState, ControlAuthority
from .config import (
    ACTIONS,
    ACTION_SETTLE_SECONDS,
    OBSERVATION_RATE_HZ,
    REWARD_MAXIMUM,
    REWARD_MINIMUM,
)
from .environment import GameEnv, validate_state_values
from .learning import DualStreamOnlineAgent
from .presentation import PresentationEvent, PresentationScheduler, RunnerStatus, TkPresentation


class PresentationRuntime(PresentationScheduler, Protocol):
    def run(self) -> None: ...


@dataclass(frozen=True)
class _Transition:
    state: tuple[float, ...]
    time_series: object
    action_index: int
    value: float
    authority_generation: int


class RunnerApplication:
    """Coordinates adapters while keeping presentation and OS calls injectable."""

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
    ) -> None:
        if loop_interval <= 0:
            raise ValueError("loop interval must be positive")
        self.sensor = sensor
        self.controller = controller
        self.presentation = presentation
        self.environment = GameEnv() if environment is None else environment
        self.agent = DualStreamOnlineAgent() if agent is None else agent
        self.state_feeder = (
            EnvironmentStateFeeder(self.environment) if state_feeder is None else state_feeder
        )
        self.authority = ControlAuthority(clock)
        self.simulation = SimulationGate()
        self._clock = clock
        self._sleeper = sleeper
        self._loop_interval = loop_interval
        self._observation_interval = 1.0 / OBSERVATION_RATE_HZ
        self._next_observation_at = float("-inf")
        self._last_transition: _Transition | None = None
        self._stop_requested = threading.Event()
        self._worker: threading.Thread | None = None
        self._started = False
        self._worker_error: BaseException | None = None

    @property
    def failure(self) -> BaseException | None:
        return self._worker_error

    def arm(self) -> None:
        self.authority.arm()
        self._post_status()

    def disarm(self) -> None:
        self.authority.disarm()
        self._post_status()

    def toggle_arm(self) -> None:
        current = self.authority.state
        if current is AuthorityState.ARMED:
            self.disarm()
        elif current is AuthorityState.DISARMED:
            self.arm()
            self.environment.sync_after_human(self._clock())
            self._post_status()

    def human_input(self) -> None:
        if self.simulation.is_suppressing():
            return
        now = self._clock()
        if self.authority.human_input(now):
            self.environment.apply_human_intervention()
        self._post_status()

    def step(self) -> bool:
        if self._stop_requested.is_set():
            return False

        now = self._clock()
        state_before_timers = self.authority.state
        state_after_timers = self.authority.advance(now)
        if (
            state_before_timers is AuthorityState.HUMAN_TAKEOVER_DEBOUNCE
            and state_after_timers is AuthorityState.HANDOFF_COOLDOWN
        ):
            cooldown_deadline = self.authority.deadline
            if cooldown_deadline is None:
                self.authority.fail_closed()
                raise RuntimeError("handoff cooldown has no deadline")
            self.environment.sync_after_human(now, cooldown_deadline)
        if state_before_timers is not state_after_timers:
            self._post_status()

        self._sample_if_due(now)
        with self.authority.authorized_step() as authorization:
            if authorization is None:
                self._last_transition = None
                return True

            try:
                state = validate_state_values(self.state_feeder.read())
                self.environment.update_raw_state(state)
                time_series = self.agent.get_current_time_series_tensor()
                current_value = self.environment.tick(now)
                previous = self._last_transition
                if previous is not None and previous.authority_generation == self.authority.generation:
                    reward = current_value - previous.value
                    reward = max(REWARD_MINIMUM, min(REWARD_MAXIMUM, reward))
                    self.agent.online_learn(
                        previous.state,
                        previous.time_series,
                        previous.action_index,
                        reward,
                        state,
                        time_series,
                        authorization,
                    )
                self._last_transition = None

                if self.environment.action_ready(now):
                    action_index = self.agent.choose_action(state, time_series, authorization)
                    action_name = ACTIONS[action_index]
                    with self.simulation.suppressing():
                        self.controller.dispatch(action_name, authorization)
                        self._sleeper(ACTION_SETTLE_SECONDS)
                    self.environment.record_action(action_name, now)
                    self._last_transition = _Transition(
                        state=state,
                        time_series=time_series,
                        action_index=action_index,
                        value=current_value,
                        authority_generation=self.authority.generation,
                    )
                self._post_status()
                return True
            except Exception:
                self._last_transition = None
                self.authority.fail_closed()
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
        callbacks = SensorCallbacks(
            on_human_input=self.human_input,
            on_arm_toggle=self.toggle_arm,
            on_shutdown=self.shutdown,
        )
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
            raise RuntimeError("runner worker failed") from self._worker_error

    def _sample_if_due(self, now: float) -> None:
        if now < self._next_observation_at:
            return
        try:
            observation = self.sensor.sample()
            self.agent.append_observation(observation)
        except Exception:
            self.authority.fail_closed()
            self._last_transition = None
            self._post_status()
            raise
        self._next_observation_at = now + self._observation_interval

    def _run_worker(self) -> None:
        while not self._stop_requested.is_set():
            started_at = self._clock()
            try:
                self.step()
            except BaseException as exc:
                self._worker_error = exc
                self.authority.fail_closed()
                self._last_transition = None
                self._post_status()
                self.presentation.post(PresentationEvent("close"))
                self._stop_requested.set()
                return
            elapsed = max(0.0, self._clock() - started_at)
            self._stop_requested.wait(max(0.0, self._loop_interval - elapsed))

    def _post_status(self) -> None:
        snapshot = self.environment.snapshot()
        reason = snapshot.last_reason
        if self._worker_error is not None:
            reason = f"Error: {self._worker_error}"
        self.presentation.post(
            PresentationEvent(
                "status",
                RunnerStatus(
                    active=self.authority.active,
                    score=snapshot.score,
                    epsilon=self.agent.epsilon,
                    reason=reason,
                ),
            )
        )


def main() -> None:
    environment = GameEnv()
    agent = DualStreamOnlineAgent()
    controller = PynputControllerAdapter()
    presentation = TkPresentation()
    screen_width, screen_height = presentation.screen_size
    sensor = PynputSensorAdapter(
        screen_width=screen_width,
        screen_height=screen_height,
    )
    application = RunnerApplication(
        sensor=sensor,
        controller=controller,
        presentation=presentation,
        state_feeder=EnvironmentStateFeeder(environment),
        environment=environment,
        agent=agent,
    )
    application.run()
