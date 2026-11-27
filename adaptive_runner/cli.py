"""Offline-first CLI for simulation, fitting, audit, replay and scoped live use."""

from __future__ import annotations

import argparse
import ipaddress
import json
import math
import platform
import random
import sys
import time
from pathlib import Path
from typing import Sequence

from .adapters import (
    CtypesWin32InputAPI,
    CtypesWin32SensorAPI,
    EventAttribution,
    ExternalStateFeeder,
    InputTelemetryBuffer,
    JsonlStateSource,
    TelemetryContextStateFeeder,
    Win32ControllerAdapter,
    Win32SensorAdapter,
)
from .behavior_model import BehaviorModel, evaluate_held_out
from .config import KeymapConfig, default_keymap, load_keymap
from .integrity_critic import (
    IntegrityCritic,
    evaluate_delete_pending_lifecycle,
    score_integrity_windows,
)


def build_parser(*, include_sandbox: bool = True) -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="adaptive_runner",
        description="Offline statistical input research and behavioral-integrity runner.",
    )
    modes = ("sim", "fit", "audit", "replay", "live")
    parser.add_argument("--mode", choices=modes + (("sandbox",) if include_sandbox else ()), default="sim")
    parser.add_argument("--keymap", type=Path, help="JSON keymap configuration")
    parser.add_argument(
        "--print-default-keymap",
        action="store_true",
        help="Print a customizable JSON keymap template and exit",
    )
    parser.add_argument("--trace", action="append", type=Path, help="JSONL trace path. Repeat for multiple traces.")
    parser.add_argument("--lifecycle-trace", type=Path, help="Offline JSON or JSONL delete-pending lifecycle trace for audit")
    parser.add_argument("--output", type=Path, help="Output JSONL, model JSON, or report JSON path.")
    parser.add_argument("--model", type=Path, help="Fitted empirical behavior model JSON")
    parser.add_argument("--state-source", type=Path, help="Timestamped JSONL external state source")
    parser.add_argument("--mechanical-trace", action="append", type=Path, help="Mechanical baseline trace. Repeat for more sessions.")
    parser.add_argument("--human-trace", action="append", type=Path, help="Held-out research trace. Repeat for more sessions.")
    parser.add_argument("--calibration-window-size", type=int, default=32, help="Actions per calibration window")
    parser.add_argument("--checkpoint-candidate", action="append", type=Path, default=[], help="Checkpoint file to validate and shadow-swap during replay")
    parser.add_argument("--seed", type=int, default=13)
    parser.add_argument("--steps", type=int, default=96, help="Number of deterministic sandbox actions or live loop interval budget")
    parser.add_argument("--confirm-live", action="store_true", help="Confirm live input in an authorized local test environment")
    parser.add_argument("--authorized-window", help="Exact foreground title of the authorized local test window")
    if include_sandbox:
        parser.add_argument("--title", default="Adaptive Runner Verification Sandbox", help="Sandbox window title")
        parser.add_argument("--host", type=_loopback_host, default="127.0.0.1", help="Loopback IPC bind host")
        parser.add_argument("--port", type=_port, default=0, help="Sandbox IPC port from 0 through 65535")
        parser.add_argument("--enable-ipc", action="store_true", help="Enable loopback TCP IPC for the sandbox")
        parser.add_argument("--state-output", type=Path, help="Append live 14-D sandbox observations to JSONL")
    return parser


def main(argv: Sequence[str] | None = None, *, include_sandbox: bool = True) -> int:
    parser = build_parser(include_sandbox=include_sandbox)
    args = parser.parse_args(argv)
    try:
        if args.print_default_keymap:
            encoded_keymap = json.dumps(default_keymap().to_mapping(), indent=2, sort_keys=True)
            if args.output is None:
                print(encoded_keymap)
            else:
                args.output.parent.mkdir(parents=True, exist_ok=True)
                args.output.write_text(encoded_keymap + "\n", encoding="utf-8")
                print(json.dumps({"keymap": str(args.output)}, sort_keys=True))
            return 0
        keymap = load_keymap(args.keymap) if args.keymap else default_keymap()
        if args.mode == "sandbox":
            from .sandbox_app import launch_sandbox

            launch_sandbox(
                keymap=keymap, title=args.title, host=args.host,
                ipc_port=args.port if args.enable_ipc else None,
                state_output=args.state_output,
                workspace=Path.cwd(),
            )
            return 0
        if args.mode == "sim":
            return _run_sim(args)
        if args.mode == "fit":
            return _run_fit(args, parser)
        if args.mode == "audit":
            return _run_audit(args, parser)
        if args.mode == "replay":
            return _run_replay(args, parser)
        return _run_live(args, parser, keymap)
    except (OSError, TypeError, ValueError, RuntimeError) as exc:
        parser.exit(2, f"{parser.prog}: {exc}\n")


def main_sandbox(argv: Sequence[str] | None = None) -> int:
    arguments = list(sys.argv[1:] if argv is None else argv)
    if not any(value == "--mode" or value.startswith("--mode=") for value in arguments):
        arguments[:0] = ["--mode", "sandbox"]
    return main(arguments)


def _port(value: str) -> int:
    try:
        port = int(value)
    except ValueError as exc:
        raise argparse.ArgumentTypeError("port must be an integer from 0 through 65535") from exc
    if not 0 <= port <= 65535:
        raise argparse.ArgumentTypeError("port must be from 0 through 65535")
    return port


def _loopback_host(value: str) -> str:
    if value.casefold() == "localhost":
        return value
    try:
        address = ipaddress.ip_address(value)
    except ValueError as exc:
        raise argparse.ArgumentTypeError("sandbox IPC host must be a loopback address") from exc
    if address.version != 4 or not address.is_loopback:
        raise argparse.ArgumentTypeError("sandbox IPC host must be an IPv4 loopback address")
    return value


def _run_sim(args: argparse.Namespace) -> int:
    if args.steps <= 0:
        raise ValueError("steps must be positive")
    output = args.output or Path("artifacts/sim_trace.jsonl")
    generator = random.Random(args.seed)
    class SimClock:
        now = 1.0

        def __call__(self) -> float:
            return self.now

    simulation_clock = SimClock()
    telemetry = InputTelemetryBuffer(capacity=max(256, args.steps * 3))
    feeder = TelemetryContextStateFeeder(telemetry, clock=simulation_clock)
    feeder.update_context(focus_valid=True, screen_bounds_valid=True, caps_lock=False, ime=False)
    rows = []
    timestamp = 1.0
    action_names = ("TURN_LEFT", "WAIT", "BATTERY", "REST", "TURN_RIGHT", "SNACK")
    for index in range(args.steps):
        interval = 0.25 + generator.randrange(0, 13) * 0.019
        dwell = 0.045 + generator.randrange(0, 10) * 0.014
        timestamp += interval
        rows.append({
            "event": "action",
            "timestamp": round(timestamp, 6),
            "action_id": action_names[index % len(action_names)],
            "dwell": round(dwell, 6),
            "interval": round(interval, 6),
            "velocity": round(0.12 + generator.random() * 0.8, 6),
            "jerk": round(generator.random() * 1.1, 6),
            "session": f"deterministic-sandbox-{args.seed}",
            "participant": "sandbox-simulator",
        })
        telemetry.record(
            "action", timestamp, action_id=action_names[index % len(action_names)],
            dwell=dwell, interval=interval, velocity=rows[-1]["velocity"], jerk=rows[-1]["jerk"],
        )
        telemetry.record("sample", timestamp, observation=[0.0] * 17)
        simulation_clock.now = timestamp
        observation = feeder.read()
        rows.append({
            "event": "state", "timestamp": round(timestamp, 6),
            "status": observation.status.value, "state": list(observation.values or ()),
        })
        if index % 8 == 0:
            rows.append({
                "event": "status", "timestamp": round(timestamp, 6),
                "active": False, "score": 0.0, "feeder_status": "VALID",
                "breaker_margin": 1.0,
            })
    _write_jsonl(output, rows)
    print(json.dumps({"mode": "sim", "output": str(output), "actions": args.steps, "status_rows": (args.steps + 7) // 8}, sort_keys=True))
    return 0


def _run_fit(args: argparse.Namespace, parser: argparse.ArgumentParser) -> int:
    traces = _require_traces(args, parser)
    model = BehaviorModel.fit(traces, seed=args.seed)
    output = args.output or Path("behavior_model.json")
    model.save(output)
    print(json.dumps({"mode": "fit", "model": str(output), "training_samples": len(model.samples)}, sort_keys=True))
    return 0


def _run_audit(args: argparse.Namespace, parser: argparse.ArgumentParser) -> int:
    traces = _require_traces(args, parser)
    if args.model is None:
        parser.error("--mode audit requires --model fitted on separate training sessions")
    model = BehaviorModel.load(args.model, seed=args.seed)
    evaluation = evaluate_held_out(model, traces, seed=args.seed)
    rows = [row for trace in traces for row in _read_jsonl(trace)]
    telemetry = _trace_telemetry(rows)
    integrity = IntegrityCritic().analyze(telemetry)
    distinguishability: dict[str, object] = {
        "status": "requires labeled mechanical and held-out human traces",
        "metrics": None,
    }
    if args.mechanical_trace or args.human_trace:
        if not args.mechanical_trace or not args.human_trace:
            parser.error("distinguishability audit requires both mechanical and human traces")
        if args.calibration_window_size <= 0:
            parser.error("--calibration-window-size must be positive")
        calibration_paths = args.mechanical_trace + args.human_trace
        for path in calibration_paths:
            if not path.is_file():
                raise FileNotFoundError(f"calibration trace does not exist: {path}")
        mechanical_scores = [
            score
            for path in args.mechanical_trace
            for score in score_integrity_windows(
                _trace_telemetry(_read_jsonl(path)), args.calibration_window_size
            )
        ]
        human_scores = [
            score
            for path in args.human_trace
            for score in score_integrity_windows(
                _trace_telemetry(_read_jsonl(path)), args.calibration_window_size
            )
        ]
        distinguishability = {
            "status": "windowed internal behavioral-integrity calibration",
            "window_size": args.calibration_window_size,
            "mechanical_windows": len(mechanical_scores),
            "human_windows": len(human_scores),
            "metrics": IntegrityCritic().evaluate_distinguishability(
                mechanical_scores, human_scores
            ),
        }
    report = {
        "mode": "audit",
        "behavior_model": evaluation,
        "integrity": integrity,
        "distinguishability": distinguishability,
    }
    if args.lifecycle_trace is not None:
        if not args.lifecycle_trace.is_file():
            raise FileNotFoundError(f"lifecycle trace does not exist: {args.lifecycle_trace}")
        report["lifecycle"] = evaluate_delete_pending_lifecycle(
            _read_lifecycle_trace(args.lifecycle_trace)
        )
    _emit_report(report, args.output)
    return 0


def _run_replay(args: argparse.Namespace, parser: argparse.ArgumentParser) -> int:
    traces = _require_traces(args, parser)
    model = BehaviorModel.load(args.model, seed=args.seed) if args.model else BehaviorModel.fit(traces, seed=args.seed)
    rows = [row for trace in traces for row in _read_jsonl(trace)]
    actions = [row for row in rows if row.get("event", "action") == "action"]
    replayed = [model.sample_action(str(row.get("action_id", "WAIT"))) for row in actions]
    integrity = IntegrityCritic().analyze(_trace_telemetry(rows))
    sampled_rows = [
        {**row, "action_id": sampled_action}
        for row, sampled_action in zip(actions, replayed)
    ]
    sampled_action_integrity = IntegrityCritic().analyze(_trace_telemetry(sampled_rows))
    checkpoint_swaps = _validate_shadow_candidates(args.checkpoint_candidate)
    report = {
        "mode": "replay",
        "source_actions": len(actions),
        "sampled_actions": len(replayed),
        "integrity": integrity,
        "sampled_action_integrity": sampled_action_integrity,
        "circuit_breaker_tripped": bool(integrity["trip"]),
        "shadow_checkpoint_swaps": checkpoint_swaps,
    }
    _emit_report(report, args.output)
    return 0


def _run_live(args: argparse.Namespace, parser: argparse.ArgumentParser, keymap: KeymapConfig) -> int:
    if not args.confirm_live:
        parser.error("--mode live requires --confirm-live")
    if not args.authorized_window:
        parser.error("--mode live requires --authorized-window with the exact local test window title")
    if not args.model:
        parser.error("--mode live requires a fitted --model from authorized research traces")
    if platform.system() != "Windows":
        raise RuntimeError("--mode live is available only on Windows")

    from .application import RunnerApplication
    from .learning import DualStreamOnlineAgent
    from .presentation import TkPresentation

    model = BehaviorModel.load(args.model, seed=args.seed)
    attribution = EventAttribution()
    sensor = Win32SensorAdapter(CtypesWin32SensorAPI(keymap), attribution=attribution, keymap=keymap)
    controller = Win32ControllerAdapter(
        CtypesWin32InputAPI(keymap), args.authorized_window, attribution=attribution, keymap=keymap
    )
    clock = time.time if args.state_source else time.monotonic
    feeder = ExternalStateFeeder(JsonlStateSource(args.state_source), clock=clock) if args.state_source else None
    application = RunnerApplication(
        sensor=sensor,
        controller=controller,
        presentation=TkPresentation(),
        state_feeder=feeder,
        agent=DualStreamOnlineAgent(),
        behavior_model=model,
        clock=clock,
        keymap=keymap,
    )
    application.run()
    return 0


def _validate_shadow_candidates(paths: Sequence[Path]) -> list[dict[str, object]]:
    if not paths:
        return []
    from .learning import DualStreamOnlineAgent
    import torch

    agent = DualStreamOnlineAgent(checkpoint_path=Path(".adaptive-runner-replay-missing.pth"))
    results = []
    for path in paths:
        payload = torch.load(path, map_location="cpu", weights_only=True)
        candidate = agent.validate_checkpoint_candidate(payload)
        agent._apply_shadow_checkpoint(candidate)
        results.append({"path": str(path), "status": "shadow_swap_validated", "update_steps": candidate.update_steps})
    return results


def _trace_telemetry(rows: Sequence[dict[str, object]]) -> dict[str, list[object]]:
    actions = [row for row in rows if row.get("event", "action") == "action"]
    intervals = [float(row["interval"]) for row in actions if _finite(row.get("interval"))]
    statuses = [str(row.get("feeder_status", "VALID")) for row in rows if row.get("event") == "status"]
    return {
        "intervals": intervals,
        "actions": [str(row.get("action_id", "")) for row in actions],
        "feeder_statuses": statuses,
        "lock_jitter": [float(row["lock_jitter"]) for row in rows if _finite(row.get("lock_jitter"))],
        "step_jitter": [float(row["step_jitter"]) for row in rows if _finite(row.get("step_jitter"))],
        "model_values": [float(row["model_value"]) for row in rows if _finite(row.get("model_value"))],
    }


def _read_jsonl(path: Path) -> list[dict[str, object]]:
    rows = []
    with path.open("r", encoding="utf-8") as stream:
        for line_number, line in enumerate(stream, start=1):
            if not line.strip():
                continue
            try:
                value = json.loads(line)
            except json.JSONDecodeError as exc:
                raise ValueError(f"invalid JSONL in {path} at line {line_number}") from exc
            if not isinstance(value, dict):
                raise ValueError(f"JSONL row {line_number} in {path} must be an object")
            rows.append(value)
    return rows


def _read_lifecycle_trace(path: Path) -> list[dict[str, object]]:
    text = path.read_text(encoding="utf-8")
    try:
        value = json.loads(text)
    except json.JSONDecodeError:
        value = []
        for line_number, line in enumerate(text.splitlines(), start=1):
            if not line.strip():
                continue
            try:
                value.append(json.loads(line))
            except json.JSONDecodeError as exc:
                raise ValueError(f"invalid lifecycle JSONL in {path} at line {line_number}") from exc
    if isinstance(value, dict):
        value = value.get("events", [value])
    if not isinstance(value, list) or any(not isinstance(row, dict) for row in value):
        raise ValueError("lifecycle trace must contain event objects or an events array")
    return value


def _write_jsonl(path: Path, rows: Sequence[dict[str, object]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(row, sort_keys=True, allow_nan=False) + "\n" for row in rows), encoding="utf-8")


def _emit_report(report: dict[str, object], output: Path | None) -> None:
    encoded = json.dumps(report, indent=2, sort_keys=True, allow_nan=False)
    if output is None:
        print(encoded)
    else:
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(encoded + "\n", encoding="utf-8")
        print(json.dumps({"report": str(output), "mode": report["mode"]}, sort_keys=True))


def _require_traces(args: argparse.Namespace, parser: argparse.ArgumentParser) -> list[Path]:
    if not args.trace:
        parser.error(f"--mode {args.mode} requires at least one --trace")
    for path in args.trace:
        if not path.is_file():
            raise FileNotFoundError(f"trace does not exist: {path}")
    return args.trace


def _finite(value: object) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(float(value))
