"""Wirg Governance Synchronous Idle Guard, Fallback Recursion & Circuit Breaker.

Hexagonal design:
- Functional Core: `IdleBudgetPolicy`, `IdleCircuitBreaker`, `WirgIdleGuard`
  (pure state transitions, zero direct wall-clock sleep or network I/O).
- Thin Adapters: `ClockPort`, `SystemClockAdapter`, `VirtualClockAdapter`.

Governance Invariants (Fail-Closed & Bounded Autonomy):
1. LLM may autonomously choose `delay_sec` / `poll_interval_sec` ONLY within
   hard Wirg bounds (`1.0s <= delay_sec <= 30.0s`, cumulative `<= 90.0s`,
   recursion depth `<= 3`). Non-finite or out-of-range inputs fail closed.
2. When a wait budget expires without convergence, the guard NEVER performs a
   blind identical retry; it descends recursively to the next fallback strategy
   tier (L0 primary sync wait -> L1 alternative/diagnostic -> L2 safe halt).
3. An embedded 3-state Circuit Breaker (`CLOSED` / `OPEN` / `HALF_OPEN`) halts
   identical-state spin loops and repeated non-convergence immediately,
   escalating cleanly to HITL.
"""

from __future__ import annotations

import math
import time
from dataclasses import dataclass, field
from enum import Enum
from typing import Any, Callable, Dict, List, Optional, Protocol, Sequence


# Hard Wirg Governance Bounds (non-negotiable Fail-Closed limits)
HARD_MIN_DELAY_SEC: float = 1.0
HARD_MAX_DELAY_SEC: float = 30.0
HARD_MIN_POLL_SEC: float = 0.25
HARD_MAX_TOTAL_BUDGET_SEC: float = 90.0
HARD_MAX_RECURSION_DEPTH: int = 3


class GovernanceBoundsError(ValueError):
    """Raised fail-closed when LLM parameters violate Wirg governance limits."""


class CircuitState(str, Enum):
    CLOSED = "CLOSED"
    OPEN = "OPEN"
    HALF_OPEN = "HALF_OPEN"


class GuardVerdict(str, Enum):
    RESOLVED = "RESOLVED"
    FALLBACK_RESOLVED = "FALLBACK_RESOLVED"
    CIRCUIT_OPEN_HALT = "CIRCUIT_OPEN_HALT"
    BUDGET_EXHAUSTED_HALT = "BUDGET_EXHAUSTED_HALT"
    REJECTED_INVALID_PARAMS = "REJECTED_INVALID_PARAMS"


class ClockPort(Protocol):
    """Thin I/O port for wall-clock timing and synchronous wait."""

    def now(self) -> float: ...

    def sleep(self, seconds: float) -> None: ...


class SystemClockAdapter:
    """Production synchronous clock adapter."""

    def now(self) -> float:
        return time.monotonic()

    def sleep(self, seconds: float) -> None:
        if seconds > 0:
            time.sleep(seconds)


class VirtualClockAdapter:
    """Deterministic zero-sleep clock adapter for unit tests and simulations."""

    def __init__(self, start_sec: float = 0.0) -> None:
        self._now = float(start_sec)
        self.sleep_log: List[float] = []

    def now(self) -> float:
        return self._now

    def sleep(self, seconds: float) -> None:
        if seconds > 0:
            self.sleep_log.append(seconds)
            self._now += seconds


@dataclass(frozen=True)
class IdleBudgetPolicy:
    """Bounded autonomous delay and fallback recursion parameters."""

    delay_sec: float = 10.0
    poll_interval_sec: float = 2.0
    max_total_budget_sec: float = 60.0
    max_depth: int = HARD_MAX_RECURSION_DEPTH
    max_identical_spins: int = 2

    def __post_init__(self) -> None:
        for name, val in (
            ("delay_sec", self.delay_sec),
            ("poll_interval_sec", self.poll_interval_sec),
            ("max_total_budget_sec", self.max_total_budget_sec),
        ):
            if not isinstance(val, (int, float)) or not math.isfinite(val):
                raise GovernanceBoundsError(f"{name} must be a finite number")

        if not (HARD_MIN_DELAY_SEC <= self.delay_sec <= HARD_MAX_DELAY_SEC):
            raise GovernanceBoundsError(
                f"delay_sec={self.delay_sec} outside Wirg bounds "
                f"[{HARD_MIN_DELAY_SEC}, {HARD_MAX_DELAY_SEC}]"
            )
        if not (HARD_MIN_POLL_SEC <= self.poll_interval_sec <= self.delay_sec):
            raise GovernanceBoundsError(
                f"poll_interval_sec={self.poll_interval_sec} must be within "
                f"[{HARD_MIN_POLL_SEC}, delay_sec={self.delay_sec}]"
            )
        if not (self.delay_sec <= self.max_total_budget_sec <= HARD_MAX_TOTAL_BUDGET_SEC):
            raise GovernanceBoundsError(
                f"max_total_budget_sec={self.max_total_budget_sec} outside Wirg bounds "
                f"[{self.delay_sec}, {HARD_MAX_TOTAL_BUDGET_SEC}]"
            )
        if not isinstance(self.max_depth, int) or not (1 <= self.max_depth <= HARD_MAX_RECURSION_DEPTH):
            raise GovernanceBoundsError(
                f"max_depth={self.max_depth} outside Wirg bounds [1, {HARD_MAX_RECURSION_DEPTH}]"
            )
        if not isinstance(self.max_identical_spins, int) or self.max_identical_spins < 1:
            raise GovernanceBoundsError("max_identical_spins must be >= 1")


@dataclass(frozen=True)
class ProbeObservation:
    """Result returned by a single probe or fallback strategy evaluation."""

    converged: bool
    fingerprint: str
    payload: Optional[Dict[str, Any]] = None
    detail: str = ""


@dataclass(frozen=True)
class FallbackStrategy:
    """One level in the Fallback Recursion chain (never a blind identical retry)."""

    name: str
    probe: Callable[[int, float], ProbeObservation]
    delay_scale: float = 1.0


@dataclass(frozen=True)
class RecursionTraceEntry:
    depth: int
    strategy_name: str
    polls: int
    elapsed_sec: float
    converged: bool
    halt_reason: Optional[str] = None


@dataclass(frozen=True)
class IdleGuardOutcome:
    verdict: GuardVerdict
    resolved_depth: Optional[int]
    total_elapsed_sec: float
    circuit_state: CircuitState
    escalate_hitl: bool
    reason: str
    payload: Optional[Dict[str, Any]] = None
    trace: Sequence[RecursionTraceEntry] = field(default_factory=tuple)

    def to_dict(self) -> Dict[str, Any]:
        return {
            "verdict": self.verdict.value,
            "resolved_depth": self.resolved_depth,
            "total_elapsed_sec": round(self.total_elapsed_sec, 3),
            "circuit_state": self.circuit_state.value,
            "escalate_hitl": self.escalate_hitl,
            "reason": self.reason,
            "payload": self.payload,
            "trace": [
                {
                    "depth": e.depth,
                    "strategy_name": e.strategy_name,
                    "polls": e.polls,
                    "elapsed_sec": round(e.elapsed_sec, 3),
                    "converged": e.converged,
                    "halt_reason": e.halt_reason,
                }
                for e in self.trace
            ],
        }


class IdleCircuitBreaker:
    """3-state Fail-Closed Circuit Breaker preventing idle spin loops."""

    def __init__(
        self,
        failure_threshold: int = 3,
        cooldown_sec: float = 30.0,
    ) -> None:
        if failure_threshold < 1:
            raise GovernanceBoundsError("failure_threshold must be >= 1")
        if not math.isfinite(cooldown_sec) or cooldown_sec <= 0:
            raise GovernanceBoundsError("cooldown_sec must be > 0 and finite")
        self.failure_threshold = failure_threshold
        self.cooldown_sec = cooldown_sec
        self._state: CircuitState = CircuitState.CLOSED
        self._consecutive_failures: int = 0
        self._opened_at: Optional[float] = None
        self._last_trip_reason: str = ""

    @property
    def state(self) -> CircuitState:
        return self._state

    @property
    def last_trip_reason(self) -> str:
        return self._last_trip_reason

    def allow_call(self, now_sec: float) -> bool:
        if self._state == CircuitState.CLOSED:
            return True
        if self._state == CircuitState.OPEN:
            if self._opened_at is not None and (now_sec - self._opened_at) >= self.cooldown_sec:
                self._state = CircuitState.HALF_OPEN
                return True
            return False
        # HALF_OPEN allows a single recovery probe
        return True

    def record_success(self) -> None:
        self._state = CircuitState.CLOSED
        self._consecutive_failures = 0
        self._opened_at = None
        self._last_trip_reason = ""

    def record_failure(self, now_sec: float, reason: str) -> CircuitState:
        self._consecutive_failures += 1
        if self._state == CircuitState.HALF_OPEN or self._consecutive_failures >= self.failure_threshold:
            self.trip(now_sec, reason)
        return self._state

    def trip(self, now_sec: float, reason: str) -> None:
        self._state = CircuitState.OPEN
        self._opened_at = now_sec
        self._last_trip_reason = reason

    def reset(self) -> None:
        self.record_success()


class WirgIdleGuard:
    """Synchronous Idle Guard combining bounded delay, Fallback Recursion, and Circuit Breaker."""

    def __init__(
        self,
        clock: Optional[ClockPort] = None,
        breaker: Optional[IdleCircuitBreaker] = None,
    ) -> None:
        self._clock: ClockPort = clock or SystemClockAdapter()
        self._breaker: IdleCircuitBreaker = breaker or IdleCircuitBreaker()

    @property
    def breaker(self) -> IdleCircuitBreaker:
        return self._breaker

    def execute(
        self,
        strategies: Sequence[FallbackStrategy],
        policy: IdleBudgetPolicy,
    ) -> IdleGuardOutcome:
        if not strategies:
            raise GovernanceBoundsError("At least one FallbackStrategy is required")

        start_sec = self._clock.now()
        if not self._breaker.allow_call(start_sec):
            return IdleGuardOutcome(
                verdict=GuardVerdict.CIRCUIT_OPEN_HALT,
                resolved_depth=None,
                total_elapsed_sec=0.0,
                circuit_state=self._breaker.state,
                escalate_hitl=True,
                reason=f"Circuit breaker OPEN ({self._breaker.last_trip_reason}); skipped idle spin.",
                trace=(),
            )

        trace: List[RecursionTraceEntry] = []
        max_levels = min(len(strategies), policy.max_depth)
        return self._recurse(
            strategies=strategies[:max_levels],
            policy=policy,
            depth=0,
            global_start=start_sec,
            trace=trace,
        )

    def _recurse(
        self,
        strategies: Sequence[FallbackStrategy],
        policy: IdleBudgetPolicy,
        depth: int,
        global_start: float,
        trace: List[RecursionTraceEntry],
    ) -> IdleGuardOutcome:
        now = self._clock.now()
        total_elapsed = now - global_start

        # Base Case 1: Recursion depth exhausted -> trip breaker & escalate to HITL
        if depth >= len(strategies):
            reason = f"Fallback recursion exhausted after {len(strategies)} tiers without convergence."
            self._breaker.trip(now, reason)
            return IdleGuardOutcome(
                verdict=GuardVerdict.CIRCUIT_OPEN_HALT,
                resolved_depth=None,
                total_elapsed_sec=total_elapsed,
                circuit_state=self._breaker.state,
                escalate_hitl=True,
                reason=reason,
                trace=tuple(trace),
            )

        # Base Case 2: Cumulative budget exhausted -> Fail-Closed halt
        remaining_budget = policy.max_total_budget_sec - total_elapsed
        if remaining_budget <= 0:
            reason = f"Cumulative idle budget ({policy.max_total_budget_sec}s) exhausted before depth {depth}."
            self._breaker.record_failure(now, reason)
            return IdleGuardOutcome(
                verdict=GuardVerdict.BUDGET_EXHAUSTED_HALT,
                resolved_depth=None,
                total_elapsed_sec=total_elapsed,
                circuit_state=self._breaker.state,
                escalate_hitl=True,
                reason=reason,
                trace=tuple(trace),
            )

        strategy = strategies[depth]
        level_budget = min(max(HARD_MIN_DELAY_SEC, policy.delay_sec * strategy.delay_scale), remaining_budget)
        level_start = now
        polls = 0
        last_fp: Optional[str] = None
        identical_spins = 0
        halt_reason: Optional[str] = None

        while True:
            polls += 1
            elapsed_level = self._clock.now() - level_start
            obs = strategy.probe(depth, elapsed_level)

            if obs.converged:
                self._breaker.record_success()
                trace.append(
                    RecursionTraceEntry(
                        depth=depth,
                        strategy_name=strategy.name,
                        polls=polls,
                        elapsed_sec=self._clock.now() - level_start,
                        converged=True,
                    )
                )
                verdict = GuardVerdict.RESOLVED if depth == 0 else GuardVerdict.FALLBACK_RESOLVED
                return IdleGuardOutcome(
                    verdict=verdict,
                    resolved_depth=depth,
                    total_elapsed_sec=self._clock.now() - global_start,
                    circuit_state=self._breaker.state,
                    escalate_hitl=False,
                    reason=f"Converged at depth {depth} ({strategy.name}).",
                    payload=obs.payload,
                    trace=tuple(trace),
                )

            # Anti-spin detection: repeated identical non-progressing fingerprints
            if last_fp is not None and obs.fingerprint == last_fp:
                identical_spins += 1
            else:
                identical_spins = 0
                last_fp = obs.fingerprint

            if identical_spins >= policy.max_identical_spins:
                halt_reason = f"identical_spin_detected({obs.fingerprint})"
                self._breaker.record_failure(self._clock.now(), halt_reason)
                if self._breaker.state == CircuitState.OPEN:
                    trace.append(
                        RecursionTraceEntry(
                            depth=depth,
                            strategy_name=strategy.name,
                            polls=polls,
                            elapsed_sec=self._clock.now() - level_start,
                            converged=False,
                            halt_reason=halt_reason,
                        )
                    )
                    return IdleGuardOutcome(
                        verdict=GuardVerdict.CIRCUIT_OPEN_HALT,
                        resolved_depth=None,
                        total_elapsed_sec=self._clock.now() - global_start,
                        circuit_state=self._breaker.state,
                        escalate_hitl=True,
                        reason=f"Circuit tripped at depth {depth} due to {halt_reason}.",
                        trace=tuple(trace),
                    )
                # Escalate immediately to next fallback strategy instead of spinning
                break

            now_after = self._clock.now()
            elapsed_level = now_after - level_start
            if elapsed_level >= level_budget:
                halt_reason = f"delay_threshold_reached({level_budget:.2f}s)"
                self._breaker.record_failure(now_after, halt_reason)
                break

            step_sleep = min(policy.poll_interval_sec, level_budget - elapsed_level)
            self._clock.sleep(step_sleep)

        trace.append(
            RecursionTraceEntry(
                depth=depth,
                strategy_name=strategy.name,
                polls=polls,
                elapsed_sec=self._clock.now() - level_start,
                converged=False,
                halt_reason=halt_reason,
            )
        )

        if self._breaker.state == CircuitState.OPEN:
            return IdleGuardOutcome(
                verdict=GuardVerdict.CIRCUIT_OPEN_HALT,
                resolved_depth=None,
                total_elapsed_sec=self._clock.now() - global_start,
                circuit_state=self._breaker.state,
                escalate_hitl=True,
                reason=f"Circuit breaker tripped at depth {depth} ({halt_reason}).",
                trace=tuple(trace),
            )

        # Recursive descent to the next distinct fallback strategy tier
        return self._recurse(
            strategies=strategies,
            policy=policy,
            depth=depth + 1,
            global_start=global_start,
            trace=trace,
        )


def build_llm_tool_schema() -> Dict[str, Any]:
    """Strict JSON Schema for LLM tool-calling with Wirg Fail-Closed bounds."""
    return {
        "name": "wirg_sync_idle_wait",
        "description": (
            "Synchronous bounded idle wait with Fallback Recursion and Circuit Breaker "
            "for long-running external operations (CI builds, remote releases, probes)."
        ),
        "parameters": {
            "type": "object",
            "additionalProperties": False,
            "required": ["delay_sec", "reason"],
            "properties": {
                "delay_sec": {
                    "type": "number",
                    "minimum": HARD_MIN_DELAY_SEC,
                    "maximum": HARD_MAX_DELAY_SEC,
                    "description": "Autonomous per-tier wait budget in seconds (1-30s).",
                },
                "poll_interval_sec": {
                    "type": "number",
                    "minimum": HARD_MIN_POLL_SEC,
                    "maximum": HARD_MAX_DELAY_SEC,
                    "default": 2.0,
                    "description": "Probe interval in seconds (0.25s..delay_sec).",
                },
                "max_total_budget_sec": {
                    "type": "number",
                    "minimum": HARD_MIN_DELAY_SEC,
                    "maximum": HARD_MAX_TOTAL_BUDGET_SEC,
                    "default": 60.0,
                    "description": "Cumulative wait ceiling across all fallback tiers (<=90s).",
                },
                "max_depth": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": HARD_MAX_RECURSION_DEPTH,
                    "default": HARD_MAX_RECURSION_DEPTH,
                    "description": "Maximum fallback recursion depth (1-3).",
                },
                "reason": {
                    "type": "string",
                    "minLength": 3,
                    "description": "Concise operational reason for synchronous waiting.",
                },
            },
        },
    }


def invoke_llm_idle_guard(
    params: Dict[str, Any],
    strategies: Sequence[FallbackStrategy],
    guard: Optional[WirgIdleGuard] = None,
) -> Dict[str, Any]:
    """Fail-Closed entry point for LLM tool calls."""
    allowed_keys = {"delay_sec", "poll_interval_sec", "max_total_budget_sec", "max_depth", "reason"}
    unknown = set(params.keys()) - allowed_keys
    if unknown:
        return IdleGuardOutcome(
            verdict=GuardVerdict.REJECTED_INVALID_PARAMS,
            resolved_depth=None,
            total_elapsed_sec=0.0,
            circuit_state=CircuitState.CLOSED,
            escalate_hitl=False,
            reason=f"Unknown parameters rejected fail-closed: {sorted(unknown)}",
        ).to_dict()

    reason = params.get("reason")
    if not isinstance(reason, str) or len(reason.strip()) < 3:
        return IdleGuardOutcome(
            verdict=GuardVerdict.REJECTED_INVALID_PARAMS,
            resolved_depth=None,
            total_elapsed_sec=0.0,
            circuit_state=CircuitState.CLOSED,
            escalate_hitl=False,
            reason="Parameter 'reason' must be a non-empty string (>=3 chars).",
        ).to_dict()

    try:
        delay_sec = float(params["delay_sec"])
        poll_sec = float(params.get("poll_interval_sec", min(2.0, delay_sec)))
        budget_sec = float(params.get("max_total_budget_sec", min(HARD_MAX_TOTAL_BUDGET_SEC, max(delay_sec * 3.0, delay_sec))))
        max_depth = int(params.get("max_depth", HARD_MAX_RECURSION_DEPTH))
        policy = IdleBudgetPolicy(
            delay_sec=delay_sec,
            poll_interval_sec=poll_sec,
            max_total_budget_sec=budget_sec,
            max_depth=max_depth,
        )
    except (KeyError, TypeError, ValueError, GovernanceBoundsError) as exc:
        return IdleGuardOutcome(
            verdict=GuardVerdict.REJECTED_INVALID_PARAMS,
            resolved_depth=None,
            total_elapsed_sec=0.0,
            circuit_state=CircuitState.CLOSED,
            escalate_hitl=False,
            reason=f"Invalid LLM parameters: {exc}",
        ).to_dict()

    active_guard = guard or WirgIdleGuard()
    return active_guard.execute(strategies=strategies, policy=policy).to_dict()
