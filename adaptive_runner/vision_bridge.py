"""Pluggable Safety Gate adapter & thin HTTP watcher client (`myoi`-compatible)."""

from __future__ import annotations

import ipaddress
import json
import socket
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass, field
from typing import Any, Callable, Protocol
from uuid import uuid4

DEFAULT_WATCHER_BASE_URL = "http://127.0.0.1:8000"


def _is_loopback_http_url(url: str) -> bool:
    cleaned = url.strip()
    if not cleaned or "\\" in cleaned:
        return False
    parsed = urllib.parse.urlparse(cleaned)
    if parsed.scheme not in ("http", "https"):
        return False
    if parsed.username is not None or parsed.password is not None:
        return False
    if parsed.query or parsed.fragment:
        return False
    try:
        _ = parsed.port
    except ValueError:
        return False
    host = (parsed.hostname or "").lower()
    if host in ("127.0.0.1", "::1"):
        return True
    if host == "localhost":
        try:
            infos = socket.getaddrinfo(host, None, type=socket.SOCK_STREAM)
        except OSError:
            return False
        if not infos:
            return False
        for info in infos:
            raw_ip = str(info[4][0]).split("%", 1)[0]
            try:
                if not ipaddress.ip_address(raw_ip).is_loopback:
                    return False
            except ValueError:
                return False
        return True
    return False


class _NoRedirectHandler(urllib.request.HTTPRedirectHandler):
    """Fail-Closed redirect handler preventing loopback-to-external SSRF redirects."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):  # type: ignore[override]
        raise ValueError(f"watcher HTTP redirects are disabled (Fail-Closed): {code} -> {newurl!r}")


# Explicitly disable ProxyHandler so HTTP_PROXY/HTTPS_PROXY cannot exfiltrate loopback traffic.
_NO_REDIRECT_OPENER = urllib.request.build_opener(
    urllib.request.ProxyHandler({}),
    _NoRedirectHandler,
)


@dataclass(frozen=True)
class GateDecision:
    halt: bool
    source: str = ""
    reason: str = ""
    metadata: dict[str, Any] = field(default_factory=dict)


class SafetyGateAdapter(Protocol):
    def is_online(self) -> bool: ...
    def evaluate_gate(self) -> GateDecision: ...


class HttpWatcherGateAdapter:
    """Thin HTTP client delegating detection interpretation to caller predicate."""

    def __init__(
        self,
        base_url: str = DEFAULT_WATCHER_BASE_URL,
        *,
        gate_id: str = "http_watcher",
        timeout_seconds: float = 1.5,
        use_cloud: bool = False,
        use_onnx: bool = True,
        conf: float = 0.25,
        imgsz: int = 640,
        fail_closed_on_error: bool = True,
        evaluator: Callable[[dict[str, Any]], GateDecision] | None = None,
        opener: Callable[..., object] | None = None,
    ) -> None:
        cleaned = base_url.strip().rstrip("/")
        if not _is_loopback_http_url(cleaned):
            raise ValueError(f"watcher base_url must target loopback only (Fail-Closed): {base_url!r}")
        self.gate_id = gate_id
        self.base_url = cleaned
        self.timeout_seconds = float(timeout_seconds)
        self.use_cloud = bool(use_cloud)
        self.use_onnx = bool(use_onnx)
        self.conf = float(conf)
        self.imgsz = int(imgsz)
        self.fail_closed_on_error = bool(fail_closed_on_error)
        self._evaluator = evaluator or (lambda _pred: GateDecision(halt=False))
        self._opener = opener

    def _http(self, path: str, *, data: bytes | None = None, headers: dict[str, str] | None = None) -> bytes:
        req = urllib.request.Request(
            f"{self.base_url}{path}",
            data=data,
            method="POST" if data is not None else "GET",
            headers=headers or {},
        )
        if self._opener is not None:
            return self._opener(req, timeout=self.timeout_seconds)
        with _NO_REDIRECT_OPENER.open(req, timeout=self.timeout_seconds) as resp:
            return resp.read()

    def probe_status(self) -> dict[str, Any]:
        return json.loads(self._http("/api/status").decode("utf-8"))

    def is_online(self) -> bool:
        try:
            st = self.probe_status()
            return str(st.get("status", "")).lower() == "online"
        except (urllib.error.URLError, TimeoutError, OSError, ValueError, json.JSONDecodeError):
            return False

    def evaluate_gate(self) -> GateDecision:
        try:
            frame = self._http("/api/capture/frame")
            boundary = f"ar_py_gate_{uuid4().hex}"
            parts = [
                f"--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n".encode("utf-8")
                for k, v in (
                    ("imgsz", str(self.imgsz)),
                    ("conf", str(self.conf)),
                    ("useCloud", "true" if self.use_cloud else "false"),
                    ("useOnnx", "true" if self.use_onnx else "false"),
                )
            ]
            parts.append(
                f"--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"frame.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n".encode("utf-8")
                + frame
                + f"\r\n--{boundary}--\r\n".encode("utf-8")
            )
            raw_pred = self._http(
                "/api/predict",
                data=b"".join(parts),
                headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
            )
            pred = json.loads(raw_pred.decode("utf-8"))
            if not pred.get("success", False):
                return self._error_decision("watcher inference returned success=false")
            return self._evaluator(pred)
        except (urllib.error.URLError, TimeoutError, OSError, ValueError, json.JSONDecodeError) as exc:
            return self._error_decision(f"watcher request or payload failed: {exc}")

    def _error_decision(self, reason: str) -> GateDecision:
        if self.fail_closed_on_error:
            return GateDecision(
                halt=True,
                source=self.gate_id,
                reason=reason,
                metadata={"fail_closed_on_error": True},
            )
        return GateDecision(halt=False)
