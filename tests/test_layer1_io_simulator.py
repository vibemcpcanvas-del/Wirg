from __future__ import annotations

import ast
import io
import json
import subprocess
import sys
from pathlib import Path

import pytest

from io_simulator import Simulator
from io_simulator.ipc import LocalTcpIpcServer, send_tcp_request, serve_stdio


ROOT = Path(__file__).resolve().parents[1]


def test_layer_one_modules_are_import_isolated():
    paths = [ROOT / "io_simulator" / name for name in ("core.py", "ipc.py")]
    forbidden = {"adaptive_runner", "torch", "tkinter"}
    for path in paths:
        tree = ast.parse(path.read_text(encoding="utf-8"))
        imported = {
            node.module.split(".")[0]
            for node in ast.walk(tree)
            if isinstance(node, ast.ImportFrom) and node.module
        }
        imported.update(alias.name.split(".")[0] for node in ast.walk(tree)
                         if isinstance(node, ast.Import) for alias in node.names)
        assert not imported & forbidden
    code = "import io_simulator.core, io_simulator.ipc, sys; assert not {'adaptive_runner','torch','tkinter'} & sys.modules.keys()"
    subprocess.run([sys.executable, "-B", "-c", code], cwd=ROOT, check=True, timeout=3)


@pytest.mark.parametrize("event", [
    {"type": "unknown"}, {"type": "key_down", "key": ""},
    {"type": "mouse_button", "button": ""},
    {"type": "key_down", "key": 12}, {"type": "mouse_button", "button": 4},
    {"type": "mouse_move", "dx": True},
    {"type": "mouse_move", "dx": float("nan")},
    {"type": "mouse_move", "dy": float("inf")},
    {"type": "key_down", "key": "q", "timestamp": True},
    {"type": "key_down", "key": "q", "timestamp": -1},
])
def test_malformed_events_fail_closed(event):
    with pytest.raises((TypeError, ValueError)):
        Simulator().process_event(event.pop("type"), **event)


def _requests():
    events = [
        {"type": "key_down", "key": "q", "vk": 81, "timestamp": 1.0},
        {"type": "key_down", "key": "w", "timestamp": 1.25},
        {"type": "key_up", "key": "q", "timestamp": 1.5},
        {"type": "key_up", "key": "w", "timestamp": 1.75},
        {"type": "mouse_move", "dx": 3, "dy": -2, "timestamp": 2.0},
        {"type": "mouse_button", "button": "left", "action": "click", "timestamp": 2.1},
    ]
    lines = [json.dumps({"op": "ping"})]
    lines += [json.dumps({"op": "event", "event": event}) for event in events]
    batch = {"op": "batch", "events": [{"type": "key_tap", "key": "?", "keycode": "slash", "timestamp": 2.2}]}
    return lines + [json.dumps(batch), "{bad json", "9" * 5000,
                    json.dumps({"op": "event", "event": {"type": "unknown"}}),
                    json.dumps({"op": "snapshot"}), json.dumps({"op": "reset"}),
                    json.dumps({"op": "snapshot"}), json.dumps({"op": "shutdown"})]


def _direct_core_responses(lines):
    sim, responses = Simulator(), []
    for line in lines:
        try:
            request = json.loads(line)
            op = request["op"]
            if op == "ping":
                result = {"ok": True, "result": "pong"}
            elif op == "event":
                event = request["event"]
                record = sim.process_event(event.pop("type"), **event)
                result = {"ok": True, "event": record}
            elif op == "batch":
                records = [sim.process_event(item.pop("type"), **item) for item in request["events"]]
                result = {"ok": True, "events": records}
            elif op == "snapshot":
                result = {"ok": True, "snapshot": sim.snapshot()}
            elif op == "reset":
                sim.reset()
                result = {"ok": True, "snapshot": sim.snapshot()}
            elif op == "shutdown":
                result = {"ok": True, "shutdown": True}
            else:
                raise ValueError("unknown operation")
        except (ValueError, TypeError, KeyError) as exc:
            result = {"ok": False, "error": {"type": type(exc).__name__, "message": str(exc)}}
        responses.append(result)
    return responses


def test_direct_stdio_and_loopback_tcp_have_identical_ndjson_results():
    lines = _requests()
    expected = _direct_core_responses(lines)
    stdio_out = io.StringIO()
    serve_stdio(Simulator(), io.StringIO("\n".join(lines) + "\n"), stdio_out)
    stdio = [json.loads(line) for line in stdio_out.getvalue().splitlines()]
    with LocalTcpIpcServer(Simulator(), host="127.0.0.1", port=0) as server:
        tcp = [send_tcp_request(server.host, server.port, line) for line in lines]
    assert len(expected) == len(stdio) == len(tcp) == len(lines)
    assert expected == stdio == tcp
    snapshot = expected[-4]["snapshot"]
    assert snapshot["keys"]["last_dwell"]["q"] == 0.5
    assert expected[2]["event"]["inter_event_interval"] == 0.25
    assert snapshot["keys"]["press_count"] == {"q": 1, "w": 1, "?": 1}
    assert snapshot["keys"]["release_count"] == {"q": 1, "w": 1, "?": 1}
    assert snapshot["mouse"]["dx"] == 3
    assert snapshot["mouse"]["press_count"]["left"] == 1
    assert expected[-3]["snapshot"]["event_count"] == 0


def test_clock_event_log_bound_and_non_monotonic_validation():
    times = iter((1.0, 2.0, 3.0))
    sim = Simulator(clock=lambda: next(times), max_events=2)
    sim.process_event("key_down", key="a")
    sim.process_event("key_up", key="a")
    sim.process_event("key_tap", key="b")
    assert [event["timestamp"] for event in sim.events()] == [2.0, 3.0]
    assert sim.snapshot()["retained_events"] == 2
    sim.process_event("mouse_move", x=10, y=20, timestamp=4.0)
    assert sim.snapshot()["mouse"]["x"] == 10 and sim.snapshot()["mouse"]["y"] == 20
    with pytest.raises(ValueError, match="monotonic"):
        sim.process_event("mouse_move", dx=1, timestamp=0.5)
