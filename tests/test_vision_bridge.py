"""Contract tests for the dimensionless AR Hub telemetry & extensible gate adapters."""

from __future__ import annotations

import json
import math
from urllib.error import URLError

import pytest

from adaptive_runner.telemetry_bridge import HubTelemetryFrame, decode_maple_telemetry_v1
from adaptive_runner.vision_bridge import GateDecision, HttpWatcherGateAdapter


def test_decode_maple_telemetry_v1_preserves_open_signals_without_dim_cap() -> None:
    fixture = (
        '{"events":[{"event":{"payload":{"foothold_id":8101,"x":145.5,"y":320.0},"type":"foothold_land"},'
        '"schema_version":1,"sequence":91,"tick":418},'
        '{"event":{"payload":{"skill_id":"attack_1","target_entity_id":7001},"type":"skill_cast"},'
        '"schema_version":1,"sequence":92,"tick":419}],'
        '"info":{"cooldowns":{"attack_1":3,"heal":0,"custom_dash":12},'
        '"frame":{"sequence":42,"tick":420},'
        '"map_id":"hidden_street_42",'
        '"mobs":['
        '{"attributes":{"armor":0.25,"elite":1},"entity_id":7001,"hp":12,"max_hp":20,"state":"alive","x":150.25,"y":319.5},'
        '{"attributes":{"shield":80.0},"entity_id":7002,"hp":0,"max_hp":50,"state":"dead","x":210.0,"y":319.5}'
        '],'
        '"player":{"hp":85,"max_hp":100,"max_mp":80,"mp":52,"state":"attacking","x":145.5,"y":320.0},'
        '"schema_version":1}}'
    )

    frame = decode_maple_telemetry_v1(fixture)
    assert isinstance(frame, HubTelemetryFrame)
    assert frame.sequence == 42
    assert frame.tick == 420
    assert frame.state_labels["player.state"] == "attacking"

    assert math.isclose(frame.signals["player.hp_ratio"], 0.85, abs_tol=1e-6)
    assert math.isclose(frame.signals["player.mp_ratio"], 52.0 / 80.0, abs_tol=1e-6)
    assert frame.signals["cooldown.attack_1"] == 3.0
    assert frame.signals["cooldown.custom_dash"] == 12.0
    assert frame.signals["mob.total_count"] == 2.0
    assert frame.signals["mob.alive_count"] == 1.0
    assert frame.signals["mob.7001.armor"] == 0.25
    assert frame.signals["mob.7001.elite"] == 1.0
    assert frame.signals["mob.7002.shield"] == 80.0
    assert frame.signals["event.foothold_land"] == 1.0
    assert frame.signals["event.skill_cast"] == 1.0
    assert frame.extra["map_id"] == "hidden_street_42"
    assert len(frame.events) == 2


def test_decode_maple_telemetry_v1_rejects_non_finite_values() -> None:
    bad_payload = {
        "info": {
            "schema_version": 1,
            "frame": {"sequence": 1, "tick": 2},
            "player": {"hp": 10, "max_hp": 10, "mp": 5, "max_mp": 5, "x": float("nan"), "y": 0.0},
        },
        "events": [],
    }
    with pytest.raises(ValueError, match="non-finite player position"):
        decode_maple_telemetry_v1(bad_payload)


def test_http_watcher_gate_adapter_delegates_to_injected_evaluator_and_handles_offline() -> None:
    calls: list[str] = []

    def fake_opener(req, timeout=1.5):
        calls.append(req.full_url)
        if req.full_url.endswith("/api/status"):
            return json.dumps({"status": "online"}).encode("utf-8")
        if req.full_url.endswith("/api/capture/frame"):
            return b"\xff\xd8\xff\xd9"
        if req.full_url.endswith("/api/predict"):
            return json.dumps({
                "success": True,
                "inferenceWidth": 640,
                "inferenceHeight": 640,
                "results": [
                    {"class": 99, "name": "arbitrary_custom_trigger", "confidence": 0.92},
                ],
            }).encode("utf-8")
        raise AssertionError(f"Unexpected URL: {req.full_url}")

    def custom_evaluator(pred: dict) -> GateDecision:
        for item in pred.get("results", []):
            if item.get("name") == "arbitrary_custom_trigger" and item.get("confidence", 0.0) >= 0.8:
                return GateDecision(
                    halt=True,
                    source="custom_rule",
                    reason="arbitrary_custom_trigger",
                    metadata={"confidence": item["confidence"]},
                )
        return GateDecision(halt=False)

    halt_gate = HttpWatcherGateAdapter(
        gate_id="custom_watcher",
        evaluator=custom_evaluator,
        opener=fake_opener,
    )
    assert halt_gate.is_online() is True
    decision = halt_gate.evaluate_gate()
    assert decision.halt is True
    assert decision.source == "custom_rule"
    assert decision.reason == "arbitrary_custom_trigger"
    assert decision.metadata["confidence"] == 0.92

    allow_gate = HttpWatcherGateAdapter(opener=fake_opener)
    allow_decision = allow_gate.evaluate_gate()
    assert allow_decision.halt is False
    assert calls == [
        "http://127.0.0.1:8000/api/status",
        "http://127.0.0.1:8000/api/capture/frame",
        "http://127.0.0.1:8000/api/predict",
        "http://127.0.0.1:8000/api/capture/frame",
        "http://127.0.0.1:8000/api/predict",
    ]

    def failing_opener(req, timeout=1.5):
        raise URLError("connection refused")

    offline_gate = HttpWatcherGateAdapter(evaluator=custom_evaluator, opener=failing_opener)
    assert offline_gate.is_online() is False
    offline_decision = offline_gate.evaluate_gate()
    assert offline_decision.halt is True
    assert offline_decision.source == "http_watcher"
    assert offline_decision.metadata["fail_closed_on_error"] is True

    permissive_gate = HttpWatcherGateAdapter(
        evaluator=custom_evaluator,
        opener=failing_opener,
        fail_closed_on_error=False,
    )
    assert permissive_gate.evaluate_gate() == GateDecision(halt=False)


def test_http_watcher_inference_failure_is_fail_closed_by_default() -> None:
    def failed_inference_opener(req, timeout=1.5):
        if req.full_url.endswith("/api/capture/frame"):
            return b"jpeg"
        if req.full_url.endswith("/api/predict"):
            return json.dumps({"success": False}).encode("utf-8")
        raise AssertionError(f"Unexpected URL: {req.full_url}")

    adapter = HttpWatcherGateAdapter(opener=failed_inference_opener)
    decision = adapter.evaluate_gate()
    assert decision.halt is True
    assert decision.source == "http_watcher"
    assert "success=false" in decision.reason
