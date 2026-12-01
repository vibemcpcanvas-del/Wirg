import math
import unittest

from scripts.wirg_idle_guard import (
    CircuitState,
    FallbackStrategy,
    GovernanceBoundsError,
    GuardVerdict,
    IdleBudgetPolicy,
    IdleCircuitBreaker,
    ProbeObservation,
    VirtualClockAdapter,
    WirgIdleGuard,
    build_llm_tool_schema,
    invoke_llm_idle_guard,
)


class TestWirgIdleGuard(unittest.TestCase):
    def test_l0_resolves_within_autonomous_delay(self) -> None:
        clock = VirtualClockAdapter()
        guard = WirgIdleGuard(clock=clock)
        calls = {"count": 0}

        def primary_probe(_depth: int, elapsed: float) -> ProbeObservation:
            calls["count"] += 1
            if elapsed >= 4.0:
                return ProbeObservation(True, "done", {"status": "green"})
            return ProbeObservation(False, f"progress-{calls['count']}")

        policy = IdleBudgetPolicy(delay_sec=10.0, poll_interval_sec=2.0, max_total_budget_sec=30.0)
        outcome = guard.execute([FallbackStrategy("L0_PRIMARY", primary_probe)], policy)

        self.assertEqual(outcome.verdict, GuardVerdict.RESOLVED)
        self.assertEqual(outcome.resolved_depth, 0)
        self.assertFalse(outcome.escalate_hitl)
        self.assertEqual(outcome.circuit_state, CircuitState.CLOSED)
        self.assertEqual(outcome.payload, {"status": "green"})
        self.assertAlmostEqual(outcome.total_elapsed_sec, 4.0)

    def test_rejects_out_of_bounds_or_non_finite_llm_params_fail_closed(self) -> None:
        bad_configs = [
            {"delay_sec": 0.1},
            {"delay_sec": 45.0},
            {"delay_sec": math.nan},
            {"delay_sec": math.inf},
            {"delay_sec": 10.0, "max_total_budget_sec": 120.0},
            {"delay_sec": 10.0, "max_depth": 4},
            {"delay_sec": 10.0, "max_depth": 0},
            {"delay_sec": 10.0, "poll_interval_sec": 0.05},
        ]
        for kwargs in bad_configs:
            with self.assertRaises(GovernanceBoundsError):
                IdleBudgetPolicy(**kwargs)

    def test_fallback_recursion_descends_strategies_instead_of_simple_retry(self) -> None:
        clock = VirtualClockAdapter()
        guard = WirgIdleGuard(clock=clock)
        visited = []
        tick = {"n": 0}

        def l0_stalled(_depth: int, _elapsed: float) -> ProbeObservation:
            tick["n"] += 1
            visited.append("L0")
            return ProbeObservation(False, f"pending-{tick['n']}")

        def l1_alt_diagnostic(_depth: int, _elapsed: float) -> ProbeObservation:
            visited.append("L1")
            return ProbeObservation(True, "alt-ok", {"source": "alternative_probe"})

        policy = IdleBudgetPolicy(delay_sec=4.0, poll_interval_sec=2.0, max_total_budget_sec=30.0, max_depth=3)
        outcome = guard.execute(
            [
                FallbackStrategy("L0_PRIMARY_SYNC_WAIT", l0_stalled),
                FallbackStrategy("L1_ALTERNATIVE_DIAGNOSTIC", l1_alt_diagnostic),
            ],
            policy,
        )

        self.assertEqual(outcome.verdict, GuardVerdict.FALLBACK_RESOLVED)
        self.assertEqual(outcome.resolved_depth, 1)
        self.assertFalse(outcome.escalate_hitl)
        self.assertIn("L0", visited)
        self.assertIn("L1", visited)
        self.assertEqual(len(outcome.trace), 2)
        self.assertEqual(outcome.trace[0].strategy_name, "L0_PRIMARY_SYNC_WAIT")
        self.assertEqual(outcome.trace[1].strategy_name, "L1_ALTERNATIVE_DIAGNOSTIC")
        self.assertEqual(outcome.circuit_state, CircuitState.CLOSED)

    def test_exhausted_fallback_recursion_trips_circuit_breaker_and_halts_for_hitl(self) -> None:
        clock = VirtualClockAdapter()
        breaker = IdleCircuitBreaker(failure_threshold=3, cooldown_sec=30.0)
        guard = WirgIdleGuard(clock=clock, breaker=breaker)
        counter = {"n": 0}

        def never_converges(_depth: int, _elapsed: float) -> ProbeObservation:
            counter["n"] += 1
            return ProbeObservation(False, f"state-{counter['n']}")

        strategies = [
            FallbackStrategy("L0_PRIMARY", never_converges),
            FallbackStrategy("L1_DIAGNOSTIC", never_converges),
            FallbackStrategy("L2_SAFE_HALT", never_converges),
        ]
        policy = IdleBudgetPolicy(delay_sec=2.0, poll_interval_sec=1.0, max_total_budget_sec=30.0, max_depth=3)
        outcome = guard.execute(strategies, policy)

        self.assertEqual(outcome.verdict, GuardVerdict.CIRCUIT_OPEN_HALT)
        self.assertTrue(outcome.escalate_hitl)
        self.assertEqual(outcome.circuit_state, CircuitState.OPEN)
        self.assertEqual(len(outcome.trace), 3)

    def test_circuit_breaker_blocks_useless_spin_and_supports_half_open_recovery(self) -> None:
        clock = VirtualClockAdapter()
        breaker = IdleCircuitBreaker(failure_threshold=2, cooldown_sec=20.0)
        guard = WirgIdleGuard(clock=clock, breaker=breaker)

        def frozen_spin(_depth: int, _elapsed: float) -> ProbeObservation:
            return ProbeObservation(False, "identical_frozen_state")

        strategies = [
            FallbackStrategy("L0_PRIMARY", frozen_spin),
            FallbackStrategy("L1_DIAGNOSTIC", frozen_spin),
        ]
        policy = IdleBudgetPolicy(
            delay_sec=10.0,
            poll_interval_sec=2.0,
            max_total_budget_sec=30.0,
            max_identical_spins=1,
        )

        # First call detects identical spins across L0 & L1 and opens circuit early (before 10s each)
        first = guard.execute(strategies, policy)
        self.assertEqual(first.verdict, GuardVerdict.CIRCUIT_OPEN_HALT)
        self.assertEqual(first.circuit_state, CircuitState.OPEN)
        self.assertLess(first.total_elapsed_sec, 10.0)

        # Immediate second call is short-circuited with 0s wait
        second = guard.execute(strategies, policy)
        self.assertEqual(second.verdict, GuardVerdict.CIRCUIT_OPEN_HALT)
        self.assertEqual(second.total_elapsed_sec, 0.0)

        # Advance virtual clock past cooldown -> HALF_OPEN probe succeeds and closes breaker
        clock.sleep(21.0)
        recovered = guard.execute(
            [FallbackStrategy("L0_RECOVERY", lambda _d, _e: ProbeObservation(True, "ok", {"ok": True}))],
            policy,
        )
        self.assertEqual(recovered.verdict, GuardVerdict.RESOLVED)
        self.assertEqual(recovered.circuit_state, CircuitState.CLOSED)

    def test_cumulative_budget_ceiling_stops_recursion_fail_closed(self) -> None:
        clock = VirtualClockAdapter()
        breaker = IdleCircuitBreaker(failure_threshold=5, cooldown_sec=30.0)
        guard = WirgIdleGuard(clock=clock, breaker=breaker)
        counter = {"n": 0}

        def slow_probe(_depth: int, _elapsed: float) -> ProbeObservation:
            counter["n"] += 1
            return ProbeObservation(False, f"tick-{counter['n']}")

        strategies = [
            FallbackStrategy("L0_PRIMARY", slow_probe),
            FallbackStrategy("L1_DIAGNOSTIC", slow_probe),
        ]
        policy = IdleBudgetPolicy(delay_sec=5.0, poll_interval_sec=2.5, max_total_budget_sec=5.0, max_depth=2)
        outcome = guard.execute(strategies, policy)

        self.assertEqual(outcome.verdict, GuardVerdict.BUDGET_EXHAUSTED_HALT)
        self.assertTrue(outcome.escalate_hitl)
        self.assertAlmostEqual(outcome.total_elapsed_sec, 5.0)

    def test_llm_tool_schema_and_invocation_contract(self) -> None:
        schema = build_llm_tool_schema()
        self.assertEqual(schema["name"], "wirg_sync_idle_wait")
        self.assertFalse(schema["parameters"]["additionalProperties"])

        clock = VirtualClockAdapter()
        guard = WirgIdleGuard(clock=clock)
        strategies = [FallbackStrategy("L0", lambda _d, _e: ProbeObservation(True, "ok", {"ready": True}))]

        # Unknown parameter rejected fail-closed
        bad = invoke_llm_idle_guard({"delay_sec": 5, "reason": "ci wait", "evil": 1}, strategies, guard)
        self.assertEqual(bad["verdict"], GuardVerdict.REJECTED_INVALID_PARAMS.value)

        # Valid call succeeds
        ok = invoke_llm_idle_guard({"delay_sec": 5, "reason": "wait for Wirg CI build"}, strategies, guard)
        self.assertEqual(ok["verdict"], GuardVerdict.RESOLVED.value)
        self.assertFalse(ok["escalate_hitl"])


if __name__ == "__main__":
    unittest.main()
