from __future__ import annotations

import json
import socket
import socketserver
import threading

from .core import Simulator


def _error(exc):
    return {"ok": False, "error": {"type": type(exc).__name__, "message": str(exc)}}


class JsonIpcDispatcher:
    def __init__(self, simulator, on_event=None):
        if not isinstance(simulator, Simulator):
            raise TypeError("simulator must be a Simulator")
        if on_event is not None and not callable(on_event):
            raise TypeError("on_event must be callable")
        self.simulator = simulator
        self.on_event = on_event
        self._lock = threading.RLock()

    def dispatch(self, request):
        with self._lock:
            return self._dispatch(request)

    def _dispatch(self, request):
        try:
            if not isinstance(request, dict):
                raise TypeError("request must be a JSON object")
            operation = request.get("op")
            if operation == "ping":
                return {"ok": True, "result": "pong"}
            if operation == "snapshot":
                return {"ok": True, "snapshot": self.simulator.snapshot()}
            if operation == "reset":
                return {"ok": True, "snapshot": self.simulator.reset()}
            if operation == "event":
                return {"ok": True, "event": self._event(request.get("event"))}
            if operation == "batch":
                events = request.get("events")
                if not isinstance(events, list):
                    raise TypeError("events must be a list")
                return {"ok": True, "events": [self._event(item) for item in events]}
            if operation == "shutdown":
                return {"ok": True, "shutdown": True}
            raise ValueError(f"unknown operation: {operation!r}")
        except (TypeError, ValueError, KeyError) as exc:
            return _error(exc)

    def _event(self, event):
        if not isinstance(event, dict):
            raise TypeError("event must be a JSON object")
        payload = dict(event)
        event_type = payload.pop("type", None)
        record = self.simulator.process_event(event_type, **payload)
        if self.on_event is not None:
            self.on_event(record)
        return record

    def handle_line(self, line):
        try:
            request = json.loads(line)
        except (ValueError, TypeError, RecursionError) as exc:
            return json.dumps(_error(exc), separators=(",", ":"))
        return json.dumps(self.dispatch(request), separators=(",", ":"))


def serve_stdio(sim, stdin, stdout, on_event=None):
    dispatcher = JsonIpcDispatcher(sim, on_event=on_event)
    for line in stdin:
        response = dispatcher.handle_line(line)
        stdout.write(response + "\n")
        if hasattr(stdout, "flush"):
            stdout.flush()
        if json.loads(response).get("shutdown"):
            break


class _TcpServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, address, simulator, on_event=None):
        self.dispatcher = JsonIpcDispatcher(simulator, on_event=on_event)
        super().__init__(address, _TcpHandler)


class _TcpHandler(socketserver.BaseRequestHandler):
    def handle(self):
        reader = self.request.makefile("rb")
        for raw in reader:
            response = self.server.dispatcher.handle_line(raw.decode("utf-8", "replace"))
            self.request.sendall((response + "\n").encode("utf-8"))
            if json.loads(response).get("shutdown"):
                self.server.shutdown()
                break


class LocalTcpIpcServer:
    def __init__(self, sim, host="127.0.0.1", port=0, on_event=None):
        self.host = host
        self._server = _TcpServer((host, port), sim, on_event=on_event)
        self.port = self._server.server_address[1]
        self._started = threading.Event()
        self._active = False
        self._thread = None

    def serve_forever(self):
        self._active = True
        self._started.set()
        try:
            self._server.serve_forever()
        finally:
            self._active = False

    def shutdown(self):
        if self._active:
            self._server.shutdown()
        self._server.server_close()
        if self._thread and self._thread is not threading.current_thread():
            self._thread.join(timeout=2)

    def __enter__(self):
        self._thread = threading.Thread(target=self.serve_forever, daemon=True)
        self._thread.start()
        self._started.wait(timeout=2)
        return self

    def __exit__(self, exc_type, exc_value, traceback):
        self.shutdown()


def send_tcp_request(host, port, request, timeout=2.0):
    line = request if isinstance(request, str) else json.dumps(request)
    with socket.create_connection((host, port), timeout=timeout) as connection:
        connection.sendall((line.rstrip("\r\n") + "\n").encode("utf-8"))
        with connection.makefile("r", encoding="utf-8") as reader:
            response = reader.readline()
    if not response:
        raise ConnectionError("IPC server closed without a response")
    return json.loads(response)
