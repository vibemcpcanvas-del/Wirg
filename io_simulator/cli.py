from __future__ import annotations

import argparse
import sys
from contextlib import nullcontext

from ._event_log import EventLog
from .core import Simulator
from .ipc import LocalTcpIpcServer, serve_stdio


def _port(value):
    try:
        port = int(value)
    except ValueError as exc:
        raise argparse.ArgumentTypeError("port must be an integer") from exc
    if not 0 <= port <= 65535:
        raise argparse.ArgumentTypeError("port must be between 0 and 65535")
    return port


def _parser():
    parser = argparse.ArgumentParser(description="Standalone deterministic I/O verification sandbox")
    parser.add_argument("--mode", choices=("window", "stdio", "tcp"), default="window")
    parser.add_argument("--title", default="I/O Verification Sandbox")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=_port, default=0)
    parser.add_argument("--enable-ipc", action="store_true", help="bind loopback TCP IPC alongside the window")
    parser.add_argument("--output-log", help="write processed events as NDJSON to this path")
    return parser


def _log_context(path):
    return EventLog(path) if path else nullcontext(None)


def main(argv=None):
    parser = _parser()
    args = parser.parse_args(argv)
    if args.enable_ipc and args.mode != "window":
        parser.error("--enable-ipc applies to --mode window; --mode tcp already starts IPC")
    simulator = Simulator()
    with _log_context(args.output_log) as event_log:
        if args.mode == "stdio":
            serve_stdio(simulator, sys.stdin, sys.stdout, on_event=event_log)
            return 0
        if args.mode == "tcp":
            server = LocalTcpIpcServer(simulator, host=args.host, port=args.port, on_event=event_log)
            print(f"Listening on {args.host}:{server.port}", file=sys.stderr, flush=True)
            try:
                server.serve_forever()
            except KeyboardInterrupt:
                pass
            finally:
                server.shutdown()
            return 0
        from .gui import SandboxTargetWindow

        window = SandboxTargetWindow(
            title=args.title, simulator=simulator, on_event=event_log,
            ipc_port=args.port if args.enable_ipc else None,
        )
        try:
            window.run()
        finally:
            window.close()
    return 0
