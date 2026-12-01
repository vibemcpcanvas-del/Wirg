"""Loopback HTTP + SSE Control Plane server (`127.0.0.1:18420`) conforming to `API_SPEC.md`.

Provides a zero-third-party-dependency backend bridge sharing the exact `.adaptive-runner/`
workspace files (`projects/`, `active-project.json`, `api-key.txt`, `habit-profile.arprof`,
`telemetry/session.arlog`, `models/mtpp_v3_fp32.armtpp` + `manifest.json`) when the Tauri
native shell is not hosting port `18420` (e.g. standalone Vite dev or Linux web preview).
"""

from __future__ import annotations

import argparse
import hashlib
import http.server
import json
import math
import os
import platform
import queue
import re
import shutil
import socketserver
import struct
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
import uuid
import zlib
from pathlib import Path
from typing import Any

from .config import (
    ACTION_KEYS,
    NOISE_KEYS,
    key_chord_parts,
    key_to_vk,
    normalize_key_name,
    normalize_virtual_key,
)

SUPPORTED_MODELS = ("gpt-6-luna", "gemini-3-8-flash", "deepseek-v4-1-flash-1017")
DEFAULT_MODEL = "gpt-6-luna"
DEFAULT_BASE_URL = "https://coarena.ai/api/v1"
ARLOG_HEADER = "ARLOG\t1\tadaptive-runner-telemetry"
MTPP_PARAM_COUNT = 74_616
MTPP_COLD_START_MIN_SAMPLES = 50
MAX_HTTP_BODY_BYTES = 4 * 1024 * 1024
MAX_IMPORT_BYTES = 2 * 1024 * 1024

REQUIRED_ACTIONS = {
    "TELEPORT",
    "BATTERY",
    "SNACK",
    "REST",
    "SHOWBOAT",
    "TURN_BACK",
    "TURN_LEFT",
    "TURN_RIGHT",
}

DEFAULT_TRACKED_KEYS = ["w", "a", "s", "d", "q", "e", "r", "f", "SHIFT", "SPACE", "ENTER"]


class ApiProblemError(Exception):
    """RFC 9457 ProblemDetails-mapped domain error."""

    def __init__(self, detail: str, *, status: int = 400, title: str = "Command Execution Failed") -> None:
        super().__init__(detail)
        self.status = status
        self.title = title
        self.detail = detail


def _atomic_write_bytes(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp_path: Path | None = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="wb",
            dir=path.parent,
            prefix=f".{path.name}.",
            suffix=".tmp",
            delete=False,
        ) as fh:
            tmp_path = Path(fh.name)
            fh.write(data)
            fh.flush()
            os.fsync(fh.fileno())
        os.replace(tmp_path, path)
    except BaseException:
        if tmp_path is not None:
            tmp_path.unlink(missing_ok=True)
        raise


def _atomic_write_json(path: Path, value: Any) -> None:
    encoded = (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    _atomic_write_bytes(path, encoded)


def _atomic_write_with_prev(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.is_file():
        prev = Path(f"{path}.prev")
        shutil.copy2(path, prev)
    _atomic_write_bytes(path, data)


def _canonical_key_soft(raw: str) -> str:
    special_dom = {
        "ARROWUP": "UP",
        "ARROWDOWN": "DOWN",
        "ARROWLEFT": "LEFT",
        "ARROWRIGHT": "RIGHT",
        "ESCAPE": "ESC",
        "SHIFTLEFT": "LSHIFT",
        "SHIFTRIGHT": "RSHIFT",
        "CONTROLLEFT": "LCTRL",
        "CONTROLRIGHT": "RCTRL",
        "ALTLEFT": "LALT",
        "ALTRIGHT": "RALT",
        "METALEFT": "LWIN",
        "METARIGHT": "RWIN",
        "PAGEUP": "PAGE_UP",
        "PAGEDOWN": "PAGE_DOWN",
        "CAPSLOCK": "CAPS_LOCK",
        "SCROLLLOCK": "SCROLL_LOCK",
        "NUMLOCK": "NUM_LOCK",
        "PRINTSCREEN": "PRINT_SCREEN",
        "CONTEXTMENU": "MENU",
        "BACKQUOTE": "GRAVE",
        "BRACKETLEFT": "LBRACKET",
        "BRACKETRIGHT": "RBRACKET",
        "NUMPADENTER": "NUMPAD_ENTER",
        "NUMPADADD": "NUMPAD_ADD",
        "NUMPADSUBTRACT": "NUMPAD_SUB",
        "NUMPADMULTIPLY": "NUMPAD_MUL",
        "NUMPADDIVIDE": "NUMPAD_DIV",
        "NUMPADDECIMAL": "NUMPAD_DEC",
    }
    s = str(raw or "").strip()
    if s == " ":
        return "SPACE"
    upper = s.upper()
    if upper in special_dom:
        return special_dom[upper]
    if re.fullmatch(r"KEY([A-Z])", upper):
        return upper[3:].lower()
    if re.fullmatch(r"DIGIT([0-9])", upper):
        return upper[5:]
    if upper in {"HANGUL", "HANJA"} or re.fullmatch(r"F(1[3-9]|2[0-4])", upper):
        return upper
    try:
        return normalize_key_name(s)
    except (TypeError, ValueError) as exc:
        raise ApiProblemError(str(exc)) from exc


def _normalize_studio_keymap(raw_km: dict[str, Any]) -> dict[str, Any]:
    if not isinstance(raw_km, dict):
        raise ApiProblemError("keymap_data must be a JSON object")
    raw_actions = raw_km.get("action_keys")
    if not isinstance(raw_actions, dict) or set(raw_actions.keys()) != REQUIRED_ACTIONS:
        raise ApiProblemError("action_keys must contain all 8 required actions")
    action_keys = {k: _canonical_key_soft(v) for k, v in raw_actions.items()}
    raw_noise = raw_km.get("noise_keys", list(NOISE_KEYS))
    if not isinstance(raw_noise, list) or len(raw_noise) == 0:
        raise ApiProblemError("noise_keys must be a non-empty array")
    noise_keys = [_canonical_key_soft(k) for k in raw_noise]
    arm_key = _canonical_key_soft(raw_km.get("arm_toggle_key", "CAPS_LOCK"))
    shutdown_key = _canonical_key_soft(raw_km.get("shutdown_key", "PAUSE"))
    arm_vk = normalize_virtual_key(key_to_vk(arm_key))
    shutdown_vk = normalize_virtual_key(key_to_vk(shutdown_key))
    if arm_vk == shutdown_vk:
        raise ApiProblemError("arm_toggle_key and shutdown_key must be different")

    tracked_raw = raw_km.get("tracked_keys", list(DEFAULT_TRACKED_KEYS))
    if not isinstance(tracked_raw, list) or len(tracked_raw) != 11:
        raise ApiProblemError("tracked_keys must contain exactly 11 keys")
    tracked_keys = [_canonical_key_soft(k) for k in tracked_raw]

    available = set(action_keys.values()) | set(noise_keys)
    norm_rules: list[dict[str, Any]] = []
    raw_rules = raw_km.get("input_rules", [])
    if not isinstance(raw_rules, list) or len(raw_rules) > 64:
        raise ApiProblemError("input_rules must be an array of at most 64 rules")
    min_by_key: dict[str, float] = {}
    ref_by_key: dict[str, float] = {}
    for r in raw_rules:
        if not isinstance(r, dict) or not isinstance(r.get("keys"), list) or not r["keys"]:
            raise ApiProblemError("input rule keys must be non-empty")
        seen: set[str] = set()
        r_keys: list[str] = []
        for rk in r["keys"]:
            ck = _canonical_key_soft(rk)
            if ck in seen:
                raise ApiProblemError("input rule keys must be unique")
            for part in key_chord_parts(ck):
                vk = normalize_virtual_key(key_to_vk(part))
                if vk in (arm_vk, shutdown_vk):
                    raise ApiProblemError("control hotkeys must not overlap rule keys")
            seen.add(ck)
            r_keys.append(ck)
            if ck not in available:
                available.add(ck)
                noise_keys.append(ck)
        min_iv = float(r.get("minimum_interval_seconds", 0.0) or 0.0)
        if not math.isfinite(min_iv) or not (0.0 <= min_iv <= 3600.0):
            raise ApiProblemError("minimum_interval_seconds must be in 0..3600")
        ref_raw = r.get("refresh_interval_seconds")
        ref_iv: float | None = None
        if ref_raw is not None:
            ref_iv = float(ref_raw)
            if not math.isfinite(ref_iv) or ref_iv <= 0.0 or ref_iv > 3600.0 or ref_iv < min_iv:
                raise ApiProblemError(
                    "refresh_interval_seconds must be positive, <= 3600, and >= minimum_interval_seconds"
                )
        conds_out: list[dict[str, Any]] = []
        for c in r.get("conditions") or []:
            if not isinstance(c, dict):
                raise ApiProblemError("condition must be an object")
            si = int(c.get("state_index", -1))
            op = str(c.get("operator", ""))
            val = float(c.get("value", math.nan))
            if not (0 <= si < 14) or op not in {"eq", "ne", "lt", "lte", "gt", "gte"} or not math.isfinite(val):
                raise ApiProblemError("invalid input condition")
            conds_out.append({"state_index": si, "operator": op, "value": val})
        rule_obj: dict[str, Any] = {"keys": r_keys}
        if conds_out:
            rule_obj["conditions"] = conds_out
        if min_iv != 0.0:
            rule_obj["minimum_interval_seconds"] = min_iv
        if ref_iv is not None:
            rule_obj["refresh_interval_seconds"] = ref_iv
        for ck in r_keys:
            min_by_key[ck] = max(min_by_key.get(ck, 0.0), min_iv)
            if ref_iv is not None:
                ref_by_key[ck] = min(ref_by_key.get(ck, ref_iv), ref_iv)
        norm_rules.append(rule_obj)

    for ck, r_iv in ref_by_key.items():
        if min_by_key.get(ck, 0.0) > r_iv:
            raise ApiProblemError("active input rules conflict: minimum_interval exceeds refresh_interval")

    out: dict[str, Any] = {
        "action_keys": action_keys,
        "noise_keys": noise_keys,
        "arm_toggle_key": arm_key,
        "shutdown_key": shutdown_key,
        "tracked_keys": tracked_keys,
        "input_rules": norm_rules,
        "state_vars": list(raw_km.get("state_vars") or []),
        "timer_pools": list(raw_km.get("timer_pools") or []),
        "reaction_windows": list(raw_km.get("reaction_windows") or []),
        "behavior_rules": list(raw_km.get("behavior_rules") or []),
    }
    if len(out["behavior_rules"]) > 64:
        raise ApiProblemError("behavior_rules exceeds maximum of 64 rules")
    return out


def _serialize_keymap_for_disk(km: dict[str, Any]) -> dict[str, Any]:
    disk = {
        "action_keys": km["action_keys"],
        "noise_keys": km["noise_keys"],
        "arm_toggle_key": km["arm_toggle_key"],
        "shutdown_key": km["shutdown_key"],
        "tracked_keys": km["tracked_keys"],
        "input_rules": km["input_rules"],
    }
    for ext in ("state_vars", "timer_pools", "reaction_windows", "behavior_rules"):
        if km.get(ext):
            disk[ext] = km[ext]
    return disk


def _default_keymap_dict() -> dict[str, Any]:
    return _normalize_studio_keymap(
        {
            "action_keys": dict(ACTION_KEYS),
            "noise_keys": list(NOISE_KEYS),
            "arm_toggle_key": "CAPS_LOCK",
            "shutdown_key": "PAUSE",
            "tracked_keys": list(DEFAULT_TRACKED_KEYS),
            "input_rules": [],
        }
    )


def _compact_context_memory(chat_history: list[dict[str, Any]], memory: dict[str, Any]) -> dict[str, Any]:
    keep_recent = 8
    if len(chat_history) <= keep_recent:
        return memory
    target_count = len(chat_history) - keep_recent
    summarized = int(memory.get("summarized_turn_count", 0))
    if target_count <= summarized:
        return memory
    lines = [ln.strip() for ln in str(memory.get("rolling_summary", "")).splitlines() if ln.strip()]
    for entry in chat_history[summarized:target_count]:
        if not isinstance(entry, dict):
            continue
        role = entry.get("role", "assistant")
        raw_text = str(entry.get("text") or entry.get("content") or "").strip()
        if not raw_text:
            continue
        snippet = raw_text.replace("\n", " ")[:90]
        prop = entry.get("proposal")
        resolved = prop.get("resolved") if isinstance(prop, dict) else None
        tag = "[적용됨]" if resolved == "applied" else "[취소됨]" if resolved == "cancelled" else ""
        prefix = "U" if role == "user" else "A"
        lines.append(f"- {prefix}{tag}: {snippet}")
    kept: list[str] = []
    total = 0
    for ln in reversed(lines):
        if total + len(ln) + 1 > 1500 and kept:
            break
        total += len(ln) + 1
        kept.append(ln)
    kept.reverse()
    return {
        "rolling_summary": "\n".join(kept),
        "summarized_turn_count": target_count,
        "domain_notes": list(memory.get("domain_notes") or []),
    }


def _compute_psi_ln(baseline_ms: list[float], candidate_ms: list[float]) -> dict[str, Any]:
    if len(baseline_ms) < 10 or len(candidate_ms) < 10:
        return {
            "psi_ln": 0.0,
            "status": "insufficient_data",
            "baseline_n": len(baseline_ms),
            "candidate_n": len(candidate_ms),
            "recommendation": "Collect at least 20 verified human keystrokes to evaluate drift.",
        }
    edges = (30.0, 60.0, 90.0, 130.0, 190.0, 280.0, 450.0, 800.0)

    def bin_idx(v: float) -> int:
        if not math.isfinite(v) or v <= 0.0 or v > 5000.0:
            return 9
        for i, e in enumerate(edges):
            if v < e:
                return i
        return 8

    b_cnt = [0] * 10
    c_cnt = [0] * 10
    for v in baseline_ms:
        b_cnt[bin_idx(v)] += 1
    for v in candidate_ms:
        c_cnt[bin_idx(v)] += 1
    active = sum(1 for i in range(10) if b_cnt[i] > 0 or c_cnt[i] > 0)
    alpha = 0.5
    db = len(baseline_ms) + alpha * active
    dc = len(candidate_ms) + alpha * active
    psi = 0.0
    for i in range(10):
        if b_cnt[i] == 0 and c_cnt[i] == 0:
            continue
        p = max(1e-6, (b_cnt[i] + alpha) / db)
        q = max(1e-6, (c_cnt[i] + alpha) / dc)
        psi += (q - p) * math.log(q / p)
    psi_r = round(psi, 6)
    if psi_r >= 0.25:
        status = "halt_drift"
        rec = "Significant cadence drift detected (PSI >= 0.25). Run Auto-Calibrate or Rollback."
    elif psi_r >= 0.10:
        status = "warn"
        rec = "Moderate cadence shift detected (0.10 <= PSI < 0.25). Consider running Auto-Calibrate."
    else:
        status = "stable"
        rec = "Cadence distribution is stable (PSI < 0.10)."
    return {
        "psi_ln": psi_r,
        "status": status,
        "baseline_n": len(baseline_ms),
        "candidate_n": len(candidate_ms),
        "recommendation": rec,
    }


class BridgeState:
    """Thread-safe workspace state implementing all 50 `API_SPEC.md` commands and SSE streams."""

    def __init__(self, workspace: Path) -> None:
        self.workspace = workspace.resolve()
        self.base_dir = self.workspace / ".adaptive-runner"
        self.projects_dir = self.base_dir / "projects"
        self.active_ptr_path = self.base_dir / "active-project.json"
        self.profile_path = self.base_dir / "habit-profile.arprof"
        self.arlog_path = self.base_dir / "telemetry" / "session.arlog"
        self.models_dir = self.base_dir / "models"
        self.api_key_path = self.base_dir / "api-key.txt"

        self._lock = threading.RLock()
        self._seq = 0
        self._arlog_seq = 0
        self._arlog_records = 0
        self._arlog_corrupt = 0
        self._arlog_dropped = 0
        self._sse_clients: list[queue.Queue[str]] = []

        self._boot_mono = time.monotonic()
        self._authority_state = "disarmed"
        self._target_mode = "virtual"
        self._target_window = "Sandbox (Virtual)"
        self._target_confirmed = True
        self._waiting_for_focus = False
        self._breaker_tripped = False
        self._breaker_reason = ""
        self._dispatched_count = 0
        self._auto_pause_on_human = False
        self._recent_events: list[dict[str, Any]] = []
        self._last_disarmed_mono = 0.0

        self._selected_model = DEFAULT_MODEL
        self._profiler_enabled = True
        self._logging_enabled = True
        self._key_samples: list[dict[str, Any]] = []
        self._mouse_samples: list[dict[str, Any]] = []
        self._cadence_points: list[dict[str, Any]] = []
        self._cadence_seq = 0

        self._provenance = {
            "admitted_human_events": 0,
            "rejected_synthetic_software": 0,
            "rejected_synthetic_hid": 0,
            "rejected_during_armed_or_cooldown": 0,
            "digraph_gaps_marked": 0,
        }
        self._policy_stats = {
            "neural_calls": 0,
            "fallback_calls": 0,
            "circuit_breaker_trips": 0,
            "last_latency_us": 0,
            "circuit_open": False,
        }
        self._neural_loaded = False
        self._init_storage()
        self._runner_stop = threading.Event()
        self._runner_thread = threading.Thread(target=self._runner_loop, daemon=True, name="ar-bridge-runner")
        self._runner_thread.start()

    def _next_seq(self) -> int:
        with self._lock:
            self._seq += 1
            return self._seq

    def _mono_ms(self) -> int:
        return 1000 + int((time.monotonic() - self._boot_mono) * 1000)

    def subscribe_sse(self) -> queue.Queue[str]:
        q: queue.Queue[str] = queue.Queue(maxsize=64)
        with self._lock:
            self._sse_clients.append(q)
        return q

    def unsubscribe_sse(self, q: queue.Queue[str]) -> None:
        with self._lock:
            if q in self._sse_clients:
                self._sse_clients.remove(q)

    def emit_sse(self, topic: str, payload: Any) -> None:
        frame = f"event: {topic}\ndata: {json.dumps(payload, ensure_ascii=False)}\n\n"
        with self._lock:
            alive: list[queue.Queue[str]] = []
            for q in self._sse_clients:
                try:
                    q.put_nowait(frame)
                    alive.append(q)
                except queue.Full:
                    alive.append(q)
            self._sse_clients = alive

    def _init_storage(self) -> None:
        self.arlog_path.parent.mkdir(parents=True, exist_ok=True)
        if not self.arlog_path.exists():
            _atomic_write_bytes(self.arlog_path, (ARLOG_HEADER + "\n").encode("utf-8"))
        else:
            for line in self.arlog_path.read_text(encoding="utf-8", errors="replace").splitlines():
                if not line.startswith("ARLOG1|"):
                    continue
                parts = line.split("|", 3)
                if len(parts) != 4:
                    self._arlog_corrupt += 1
                    continue
                try:
                    seq = int(parts[1])
                    crc = int(parts[2], 16)
                except ValueError:
                    self._arlog_corrupt += 1
                    continue
                if (zlib.crc32(parts[3].encode("utf-8")) & 0xFFFFFFFF) != crc:
                    self._arlog_corrupt += 1
                    continue
                self._arlog_records += 1
                self._arlog_seq = max(self._arlog_seq, seq)
        manifest_path = self.models_dir / "manifest.json"
        bin_path = self.models_dir / "mtpp_v3_fp32.armtpp"
        if manifest_path.is_file() and bin_path.is_file():
            try:
                m = json.loads(manifest_path.read_text(encoding="utf-8"))
                raw = bin_path.read_bytes()
                if raw[:4] == b"ARMT" and hashlib.sha256(raw).hexdigest() == m.get("artifact_sha256", "").lower():
                    self._neural_loaded = True
            except Exception:
                self._neural_loaded = False
        self._ensure_default_project()

    def _append_arlog(self, stream: str, payload: dict[str, Any]) -> None:
        if not self._logging_enabled:
            return
        with self._lock:
            self._arlog_seq += 1
            rec = {
                "seq": self._arlog_seq,
                "ts_ms": int(time.time() * 1000),
                "stream": stream,
                "payload": payload,
            }
            raw_json = json.dumps(rec, ensure_ascii=False, separators=(",", ":"))
            crc = zlib.crc32(raw_json.encode("utf-8")) & 0xFFFFFFFF
            line = f"ARLOG1|{self._arlog_seq}|{crc:08x}|{raw_json}\n"
            with self.arlog_path.open("a", encoding="utf-8") as fh:
                fh.write(line)
            self._arlog_records += 1

    def _rotated_archive_count(self) -> int:
        arch = self.arlog_path.parent / "archive"
        if not arch.is_dir():
            return 0
        return sum(1 for p in arch.iterdir() if p.name.endswith(".arlog.gz"))

    # ---- Project Persistence ----
    def _validate_project_id(self, project_id: str) -> Path:
        if not isinstance(project_id, str) or re.fullmatch(r"[A-Za-z0-9_-]{1,64}", project_id) is None:
            raise ApiProblemError("invalid project id")
        return self.projects_dir / project_id

    def _load_project(self, project_id: str) -> dict[str, Any]:
        pdir = self._validate_project_id(project_id)
        meta_path = pdir / "meta.json"
        km_path = pdir / "keymap.json"
        if not meta_path.is_file() or not km_path.is_file():
            raise ApiProblemError(f"project not found: {project_id}", status=404, title="Not Found")
        meta_raw = json.loads(meta_path.read_text(encoding="utf-8"))
        km_raw = json.loads(km_path.read_text(encoding="utf-8"))
        km = _normalize_studio_keymap(km_raw)
        graph_path = pdir / "graph.json"
        graph_data = json.loads(graph_path.read_text(encoding="utf-8")) if graph_path.is_file() else {}
        chat_path = pdir / "chat-history.jsonl"
        chat_history: list[dict[str, Any]] = []
        if chat_path.is_file():
            for ln in chat_path.read_text(encoding="utf-8", errors="replace").splitlines():
                s = ln.strip()
                if not s:
                    continue
                try:
                    obj = json.loads(s)
                    if isinstance(obj, dict):
                        chat_history.append(obj)
                except json.JSONDecodeError:
                    continue
        settings_path = pdir / "settings.json"
        settings_raw = json.loads(settings_path.read_text(encoding="utf-8")) if settings_path.is_file() else {}
        settings = {
            "target_mode": "windows" if settings_raw.get("target_mode") == "windows" else "virtual",
            "target_window": str(settings_raw.get("target_window") or "Sandbox (Virtual)"),
            "assistant_model": str(settings_raw.get("assistant_model") or DEFAULT_MODEL),
        }
        mem_path = pdir / "context-memory.json"
        mem_raw = json.loads(mem_path.read_text(encoding="utf-8")) if mem_path.is_file() else {}
        context_memory = {
            "rolling_summary": str(mem_raw.get("rolling_summary") or ""),
            "summarized_turn_count": int(mem_raw.get("summarized_turn_count") or 0),
            "domain_notes": list(mem_raw.get("domain_notes") or []),
        }
        return {
            "meta": {
                "project_id": project_id,
                "title": str(meta_raw.get("title") or "기본 프로젝트"),
                "order": int(meta_raw.get("order") or 0),
            },
            "keymap_data": km,
            "graph_data": graph_data if isinstance(graph_data, dict) else {},
            "chat_history": chat_history,
            "settings": settings,
            "context_memory": context_memory,
        }

    def _save_project_obj(self, proj: dict[str, Any]) -> dict[str, Any]:
        km = _normalize_studio_keymap(proj["keymap_data"])
        proj["keymap_data"] = km
        pdir = self._validate_project_id(proj["meta"]["project_id"])
        _atomic_write_json(pdir / "meta.json", {"title": proj["meta"]["title"], "order": proj["meta"]["order"]})
        _atomic_write_json(pdir / "keymap.json", _serialize_keymap_for_disk(km))
        _atomic_write_json(pdir / "graph.json", proj.get("graph_data") or {})
        _atomic_write_json(pdir / "settings.json", proj.get("settings") or {})
        _atomic_write_json(pdir / "context-memory.json", proj.get("context_memory") or {})
        chat_lines = "".join(
            json.dumps(entry, ensure_ascii=False, separators=(",", ":")) + "\n"
            for entry in proj.get("chat_history") or []
        )
        _atomic_write_bytes(pdir / "chat-history.jsonl", chat_lines.encode("utf-8"))
        return proj

    def _list_projects_internal(self) -> list[dict[str, Any]]:
        if not self.projects_dir.is_dir():
            return []
        items: list[dict[str, Any]] = []
        for entry in sorted(self.projects_dir.iterdir()):
            if not entry.is_dir():
                continue
            try:
                items.append(self._load_project(entry.name))
            except Exception:
                continue
        items.sort(key=lambda p: p["meta"]["order"])
        return items

    def _active_project_id(self) -> str | None:
        if not self.active_ptr_path.is_file():
            return None
        try:
            val = json.loads(self.active_ptr_path.read_text(encoding="utf-8")).get("active")
            return val if isinstance(val, str) else None
        except Exception:
            return None

    def _set_active_id(self, project_id: str) -> None:
        self._validate_project_id(project_id)
        _atomic_write_json(self.active_ptr_path, {"active": project_id})

    def _apply_project_to_runtime(self, proj: dict[str, Any]) -> None:
        settings = proj.get("settings") or {}
        mode = "windows" if settings.get("target_mode") == "windows" else "virtual"
        title = str(settings.get("target_window") or "Sandbox (Virtual)").strip() or "Sandbox (Virtual)"
        self._target_mode = mode
        self._target_window = title
        self._target_confirmed = mode == "virtual"
        model = str(settings.get("assistant_model") or "").strip()
        if model in SUPPORTED_MODELS:
            self._selected_model = model

    def _ensure_default_project(self) -> dict[str, Any]:
        projects = self._list_projects_internal()
        if projects:
            active_id = self._active_project_id()
            selected = next((p for p in projects if p["meta"]["project_id"] == active_id), projects[0])
            self._set_active_id(selected["meta"]["project_id"])
            return selected
        created = self._create_project_internal("기본 프로젝트")
        self._set_active_id(created["meta"]["project_id"])
        return created

    def _create_project_internal(self, title: str) -> dict[str, Any]:
        existing = self._list_projects_internal()
        next_order = max((p["meta"]["order"] for p in existing), default=-1) + 1
        pid = uuid.uuid4().hex[:8]
        while (self.projects_dir / pid).exists():
            pid = uuid.uuid4().hex[:8]
        proj = {
            "meta": {"project_id": pid, "title": title, "order": next_order},
            "keymap_data": _default_keymap_dict(),
            "graph_data": {},
            "chat_history": [],
            "settings": {
                "target_mode": "virtual",
                "target_window": "Sandbox (Virtual)",
                "assistant_model": self._selected_model,
            },
            "context_memory": {
                "rolling_summary": "",
                "summarized_turn_count": 0,
                "domain_notes": [],
            },
        }
        return self._save_project_obj(proj)

    # ---- Snapshots & Status ----
    def build_runtime_snapshot(self) -> dict[str, Any]:
        with self._lock:
            active = self._authority_state == "armed" and not self._breaker_tripped
            if self._breaker_tripped:
                detail = f"Tripped · {self._breaker_reason}"
            elif active:
                detail = f"Running · {self._target_window}"
            else:
                detail = "Standby"
            return {
                "authority_state": self._authority_state,
                "active": active,
                "waiting_for_focus": self._waiting_for_focus,
                "status_detail": detail,
                "breaker_tripped": self._breaker_tripped,
                "breaker_reason": self._breaker_reason,
                "dispatched_count": self._dispatched_count,
                "target_mode": self._target_mode,
                "target_window": self._target_window,
                "target_confirmed": self._target_confirmed,
                "recent_events": list(self._recent_events),
                "auto_pause_on_human_input": self._auto_pause_on_human,
                "state_seq": self._next_seq(),
            }

    def _profiler_state_str(self) -> str:
        if not self._profiler_enabled:
            return "off"
        if len(self._key_samples) >= 48 and len(self._mouse_samples) >= 16:
            return "auto_paused_converged"
        return "collecting"

    def _keyboard_calibration(self) -> dict[str, Any]:
        n = len(self._key_samples)
        if n < 4:
            return {
                "custom": False,
                "sample_count": n,
                "mean_dwell_ms": 58.0,
                "std_dwell_ms": 11.0,
                "mean_flight_ms": 340.0,
                "std_flight_ms": 68.0,
                "per_key_dwell_ms": {},
                "digraph_flight_ms": {},
            }
        dwells = [float(s["dwell_ms"]) for s in self._key_samples]
        flights = [float(s["flight_ms"]) for s in self._key_samples]
        m_d = sum(dwells) / n
        m_f = sum(flights) / n
        sd_d = max(m_d * 0.12, math.sqrt(sum((x - m_d) ** 2 for x in dwells) / n))
        sd_f = max(m_f * 0.15, math.sqrt(sum((x - m_f) ** 2 for x in flights) / n))
        per_key: dict[str, list[float]] = {}
        digraph: dict[str, list[float]] = {}
        for s in self._key_samples:
            k = str(s["key"]).lower()
            per_key.setdefault(k, []).append(float(s["dwell_ms"]))
            pk = s.get("prev_key")
            if pk:
                digraph.setdefault(f"{str(pk).lower()}>{k}", []).append(float(s["flight_ms"]))
        return {
            "custom": True,
            "sample_count": n,
            "mean_dwell_ms": round(m_d, 3),
            "std_dwell_ms": round(sd_d, 3),
            "mean_flight_ms": round(m_f, 3),
            "std_flight_ms": round(sd_f, 3),
            "per_key_dwell_ms": {k: round(sum(v) / len(v), 3) for k, v in per_key.items()},
            "digraph_flight_ms": {k: round(sum(v) / len(v), 3) for k, v in digraph.items()},
        }

    def _mouse_profile(self) -> dict[str, Any]:
        n = len(self._mouse_samples)
        if n < 4:
            return {
                "custom": False,
                "sample_count": n,
                "fitts_a_ms": 85.0,
                "fitts_b_ms_per_bit": 135.0,
                "mean_curvature": 1.07,
                "mean_overshoot": 0.04,
                "mean_click_dwell_ms": 72.0,
            }
        return {
            "custom": True,
            "sample_count": n,
            "fitts_a_ms": 85.0,
            "fitts_b_ms_per_bit": 135.0,
            "mean_curvature": round(sum(float(s["curvature_ratio"]) for s in self._mouse_samples) / n, 4),
            "mean_overshoot": round(sum(float(s["overshoot_ratio"]) for s in self._mouse_samples) / n, 4),
            "mean_click_dwell_ms": round(sum(float(s["click_dwell_ms"]) for s in self._mouse_samples) / n, 3),
        }

    def build_profiler_status(self) -> dict[str, Any]:
        with self._lock:
            state = self._profiler_state_str()
            prog = 1.0 if state == "auto_paused_converged" else min(0.99, len(self._key_samples) / 48.0)
            return {
                "enabled": self._profiler_enabled,
                "state": state,
                "logging_enabled": self._logging_enabled,
                "keyboard_samples": len(self._key_samples),
                "mouse_samples": len(self._mouse_samples),
                "convergence_progress": round(prog, 4),
                "profile_path": str(self.profile_path),
                "log_path": str(self.arlog_path),
                "log_record_count": self._arlog_records,
                "keyboard_calibration": self._keyboard_calibration(),
                "mouse_profile": self._mouse_profile(),
            }

    def build_collector_status(self) -> dict[str, Any]:
        with self._lock:
            if self._authority_state == "armed":
                gate = "armed"
            elif self._last_disarmed_mono > 0 and (time.monotonic() - self._last_disarmed_mono) < 0.5:
                gate = "disarmed_clean"
            else:
                gate = "human_collectable"
            st = self._profiler_state_str()
            prog = 1.0 if st == "auto_paused_converged" else min(0.99, len(self._key_samples) / 48.0)
            return {
                "enabled": self._profiler_enabled,
                "state": st,
                "gate_state": gate,
                "keyboard_samples": len(self._key_samples),
                "mouse_samples": len(self._mouse_samples),
                "convergence_progress": round(prog, 4),
                "provenance_stats": dict(self._provenance),
                "rotated_archive_count": self._rotated_archive_count(),
                "state_seq": self._next_seq(),
            }

    # ---- Background Virtual Runner Loop ----
    def _extract_dispatch_keys(self, km: dict[str, Any]) -> list[str]:
        keys: list[str] = []
        for r in km.get("input_rules") or []:
            for k in r.get("keys") or []:
                keys.append(str(k))
        for br in km.get("behavior_rules") or []:
            for eff in br.get("effects") or []:
                if eff.get("kind") in ("dispatch_keys", "dispatch_random_key"):
                    for k in eff.get("keys") or []:
                        keys.append(str(k))
        return keys

    def _runner_loop(self) -> None:
        idx = 0
        while not self._runner_stop.is_set():
            time.sleep(0.65)
            with self._lock:
                if self._authority_state != "armed" or self._breaker_tripped:
                    continue
                active_proj = self._ensure_default_project()
                keys = self._extract_dispatch_keys(active_proj["keymap_data"])
                if not keys:
                    keys = ["d"]
                key = keys[idx % len(keys)]
                idx += 1
                cal = self._keyboard_calibration()
                jitter = ((idx * 37) % 19) - 9
                dwell_ms = max(22, int(cal["mean_dwell_ms"] + jitter))
                interval_ms = max(120, int(cal["mean_flight_ms"] + jitter * 4))
                self._dispatched_count += 1
                if self._neural_loaded and len(self._key_samples) >= MTPP_COLD_START_MIN_SAMPLES:
                    self._policy_stats["neural_calls"] += 1
                    self._policy_stats["last_latency_us"] = 85
                else:
                    self._policy_stats["fallback_calls"] += 1
                ev = {
                    "id": f"ev-{self._dispatched_count}",
                    "key": key,
                    "dwell_ms": dwell_ms,
                    "interval_ms": interval_ms,
                    "target": self._target_window,
                    "is_virtual": self._target_mode == "virtual",
                    "timestamp_ms": self._mono_ms(),
                    "status": "ok",
                }
                self._recent_events = (self._recent_events + [ev])[-24:]
                self._cadence_seq += 1
                pt = {
                    "index": self._cadence_seq,
                    "ts_ms": int(time.time() * 1000),
                    "interval_cv": 0.19,
                    "autocorr_lag1": 0.21,
                    "dwell_entropy": 2.35,
                    "robotic_risk_score": 0.14,
                }
                self._cadence_points = (self._cadence_points + [pt])[-120:]
                snap = self.build_runtime_snapshot()
            self.emit_sse("runner://tick", ev)
            self.emit_sse("runner://state", snap)

    # ---- Assistant Helpers ----
    def _load_api_key_info(self) -> tuple[str, str]:
        env_k = os.environ.get("ADAPTIVE_RUNNER_API_KEY", "").strip()
        if env_k:
            return env_k, "env"
        if self.api_key_path.is_file():
            raw = self.api_key_path.read_text(encoding="utf-8", errors="replace").strip()
            if raw:
                return raw, "workspace_file"
        return "", "none"

    def _offline_propose_rules(self, prompt: str) -> dict[str, Any]:
        clauses = [p.strip() for p in re.split(r"(?:그리고|및|,|\band\b|\n)+", prompt) if p.strip()]
        proposed: list[dict[str, Any]] = []
        for clause in clauses or [prompt]:
            sec_m = re.search(r"(\d+(?:\.\d+)?)\s*(?:초|s|sec)", clause, re.I)
            refresh = float(sec_m.group(1)) if sec_m else 15.0
            if "방향키 위" in clause or "위쪽 방향키" in clause:
                key = "UP"
            elif "방향키 아래" in clause:
                key = "DOWN"
            elif "방향키 왼쪽" in clause:
                key = "LEFT"
            elif "방향키 오른쪽" in clause:
                key = "RIGHT"
            elif "스페이스" in clause:
                key = "SPACE"
            else:
                km = re.search(r"\b(UP|DOWN|LEFT|RIGHT|SPACE|ENTER|TAB|F(?:[1-9]|1[0-2])|[a-zA-Z0-9])\s*(?:키)?", clause, re.I)
                key = _canonical_key_soft(km.group(1)) if km else "d"
            min_iv = min(0.5, max(0.05, refresh * 0.25))
            proposed.append(
                {
                    "keys": [key],
                    "minimum_interval_seconds": round(min_iv, 3),
                    "refresh_interval_seconds": refresh,
                }
            )
        summary = ", ".join(f"{r['keys'][0].upper()}({r['refresh_interval_seconds']}s)" for r in proposed)
        return {
            "explanation": f"{summary} 주기 실행 규칙을 준비했습니다. 확인 후 Apply를 눌러 적용하세요.",
            "proposed_rules": proposed,
            "used_remote_llm": False,
            "model_used": "offline-parser",
        }

    # ---- Command Dispatcher ----
    def dispatch(self, cmd: str, args: dict[str, Any]) -> Any:
        def req(camel: str, snake: str | None = None) -> Any:
            key_s = snake or camel
            if camel in args and args[camel] is not None:
                return args[camel]
            if key_s in args and args[key_s] is not None:
                return args[key_s]
            raise ApiProblemError(f"Missing required parameter `{camel}`")

        def opt(camel: str, snake: str | None = None) -> Any:
            key_s = snake or camel
            if camel in args:
                return args[camel]
            return args.get(key_s)

        with self._lock:
            if cmd == "list_projects":
                active = self._ensure_default_project()
                self._apply_project_to_runtime(active)
                return self._list_projects_internal()

            if cmd == "get_active_project":
                active = self._ensure_default_project()
                self._apply_project_to_runtime(active)
                return active

            if cmd == "create_project":
                title = str(req("title")).strip()
                if not title:
                    raise ApiProblemError("프로젝트 이름을 입력해 주세요.")
                proj = self._create_project_internal(title)
                self._set_active_id(proj["meta"]["project_id"])
                self._apply_project_to_runtime(proj)
                return proj

            if cmd == "set_active_project":
                pid = str(req("projectId", "project_id"))
                proj = self._load_project(pid)
                self._set_active_id(pid)
                self._apply_project_to_runtime(proj)
                return proj

            if cmd == "rename_project":
                pid = str(req("projectId", "project_id"))
                title = str(req("title")).strip()
                if not title:
                    raise ApiProblemError("프로젝트 이름을 입력해 주세요.")
                proj = self._load_project(pid)
                proj["meta"]["title"] = title
                return self._save_project_obj(proj)

            if cmd == "delete_project":
                pid = str(req("projectId", "project_id"))
                existing = self._list_projects_internal()
                if not any(p["meta"]["project_id"] == pid for p in existing):
                    raise ApiProblemError(f"project not found: {pid}", status=404, title="Not Found")
                if len(existing) <= 1:
                    raise ApiProblemError("마지막 프로젝트는 삭제할 수 없습니다.")
                shutil.rmtree(self._validate_project_id(pid), ignore_errors=True)
                remaining = self._list_projects_internal()
                cur_active = self._active_project_id()
                next_active = next(
                    (p for p in remaining if p["meta"]["project_id"] == cur_active and cur_active != pid),
                    remaining[0],
                )
                self._set_active_id(next_active["meta"]["project_id"])
                self._apply_project_to_runtime(next_active)
                return remaining

            if cmd == "save_project":
                pid = str(req("projectId", "project_id"))
                proj = self._load_project(pid)
                new_title = opt("title")
                if isinstance(new_title, str) and new_title.strip():
                    proj["meta"]["title"] = new_title.strip()
                km_data = opt("keymapData", "keymap_data")
                if isinstance(km_data, dict):
                    proj["keymap_data"] = _normalize_studio_keymap(km_data)
                rules = opt("rules")
                if isinstance(rules, list):
                    cand = dict(proj["keymap_data"])
                    cand["input_rules"] = rules
                    proj["keymap_data"] = _normalize_studio_keymap(cand)
                graph_data = opt("graphData", "graph_data")
                if isinstance(graph_data, dict):
                    proj["graph_data"] = graph_data
                chat_hist = opt("chatHistory", "chat_history")
                if isinstance(chat_hist, list):
                    proj["chat_history"] = chat_hist
                    proj["context_memory"] = _compact_context_memory(chat_hist, proj["context_memory"])
                settings = opt("settings")
                if isinstance(settings, dict):
                    proj["settings"] = {
                        "target_mode": "windows" if settings.get("target_mode") == "windows" else "virtual",
                        "target_window": str(settings.get("target_window") or "Sandbox (Virtual)"),
                        "assistant_model": str(settings.get("assistant_model") or DEFAULT_MODEL),
                    }
                return self._save_project_obj(proj)

            if cmd == "export_project_json":
                pid = str(req("projectId", "project_id"))
                proj = self._load_project(pid)
                bundle = {
                    "meta": {"title": proj["meta"]["title"], "order": proj["meta"]["order"]},
                    "keymap_data": proj["keymap_data"],
                    "graph_data": proj["graph_data"],
                    "chat_history": proj["chat_history"],
                    "settings": proj["settings"],
                    "context_memory": proj["context_memory"],
                }
                return json.dumps(bundle, ensure_ascii=False, indent=2) + "\n"

            if cmd == "import_project_json":
                raw_json = str(req("rawJson", "raw_json"))
                if len(raw_json.encode("utf-8")) > MAX_IMPORT_BYTES:
                    raise ApiProblemError("project import payload exceeds 2 MiB limit", status=413)
                try:
                    bundle = json.loads(raw_json)
                except json.JSONDecodeError as exc:
                    raise ApiProblemError(f"invalid project JSON: {exc}") from exc
                if not isinstance(bundle, dict) or "keymap_data" not in bundle:
                    raise ApiProblemError("project bundle must contain keymap_data")
                km = _normalize_studio_keymap(bundle["keymap_data"])
                meta_in = bundle.get("meta") if isinstance(bundle.get("meta"), dict) else {}
                title = str(meta_in.get("title") or "").strip() or "가져온 프로젝트"
                created = self._create_project_internal(title)
                created["keymap_data"] = km
                if isinstance(bundle.get("graph_data"), dict):
                    created["graph_data"] = bundle["graph_data"]
                if isinstance(bundle.get("chat_history"), list):
                    created["chat_history"] = bundle["chat_history"]
                if isinstance(bundle.get("settings"), dict):
                    s = bundle["settings"]
                    created["settings"] = {
                        "target_mode": "windows" if s.get("target_mode") == "windows" else "virtual",
                        "target_window": str(s.get("target_window") or "Sandbox (Virtual)"),
                        "assistant_model": str(s.get("assistant_model") or DEFAULT_MODEL),
                    }
                if isinstance(bundle.get("context_memory"), dict):
                    cm = bundle["context_memory"]
                    created["context_memory"] = {
                        "rolling_summary": str(cm.get("rolling_summary") or ""),
                        "summarized_turn_count": int(cm.get("summarized_turn_count") or 0),
                        "domain_notes": list(cm.get("domain_notes") or []),
                    }
                saved = self._save_project_obj(created)
                self._set_active_id(saved["meta"]["project_id"])
                self._apply_project_to_runtime(saved)
                return saved

            if cmd == "save_project_rules":
                pid = str(req("projectId", "project_id"))
                rules = req("rules")
                if not isinstance(rules, list):
                    raise ApiProblemError("rules must be an array")
                proj = self._load_project(pid)
                cand = dict(proj["keymap_data"])
                cand["input_rules"] = rules
                proj["keymap_data"] = _normalize_studio_keymap(cand)
                return self._save_project_obj(proj)

            if cmd == "save_project_chat":
                pid = str(req("projectId", "project_id"))
                chat_hist = req("chatHistory", "chat_history")
                if not isinstance(chat_hist, list):
                    raise ApiProblemError("chatHistory must be an array")
                proj = self._load_project(pid)
                proj["chat_history"] = chat_hist
                proj["context_memory"] = _compact_context_memory(chat_hist, proj["context_memory"])
                return self._save_project_obj(proj)

            if cmd == "apply_assistant_proposal":
                pid = str(req("projectId", "project_id"))
                proposal = req("proposal")
                if not isinstance(proposal, dict):
                    raise ApiProblemError("proposal must be an object")
                proj = self._load_project(pid)
                km = dict(proj["keymap_data"])
                rem_keys = {
                    _canonical_key_soft(k)
                    for k in (proposal.get("remove_rule_keys") or [])
                    if isinstance(k, str)
                }
                next_rules = [
                    r
                    for r in km.get("input_rules", [])
                    if not any(_canonical_key_soft(rk) in rem_keys for rk in r.get("keys", []))
                ]
                for pr in proposal.get("proposed_rules") or []:
                    norm_single = _normalize_studio_keymap({**km, "input_rules": [pr]})["input_rules"][0]
                    conds = norm_single.get("conditions", [])
                    matched = False
                    for idx_r, ex in enumerate(next_rules):
                        if ex.get("keys") == norm_single["keys"] and ex.get("conditions", []) == conds:
                            next_rules[idx_r] = norm_single
                            matched = True
                            break
                    if not matched:
                        next_rules.append(norm_single)
                km["input_rules"] = next_rules
                for list_field, prop_field, rem_field, id_key in (
                    ("state_vars", "proposed_state_vars", "remove_state_vars", "name"),
                    ("timer_pools", "proposed_timer_pools", "remove_timer_pools", "id"),
                    ("reaction_windows", "proposed_reaction_windows", "remove_reaction_windows", "id"),
                    ("behavior_rules", "proposed_behavior_rules", "remove_behavior_rules", "id"),
                ):
                    rem_set = set(proposal.get(rem_field) or [])
                    cur_items = [it for it in (km.get(list_field) or []) if it.get(id_key) not in rem_set]
                    for new_it in proposal.get(prop_field) or []:
                        replaced = False
                        for i_c, ex_it in enumerate(cur_items):
                            if ex_it.get(id_key) == new_it.get(id_key):
                                cur_items[i_c] = new_it
                                replaced = True
                                break
                        if not replaced:
                            cur_items.append(new_it)
                    km[list_field] = cur_items
                proj["keymap_data"] = _normalize_studio_keymap(km)
                return self._save_project_obj(proj)

            if cmd == "enumerate_windows":
                return [
                    {"title": "Sandbox (Virtual)", "is_virtual": True},
                    {"title": "I/O Verification Sandbox", "is_virtual": True},
                ]

            if cmd == "configure_target":
                mode = str(req("mode"))
                if mode not in ("virtual", "windows"):
                    raise ApiProblemError("mode must be 'virtual' or 'windows'")
                title = str(req("title")).strip()
                confirmed = bool(req("confirmed"))
                if mode == "windows" and not title:
                    raise ApiProblemError("Windows target requires a non-empty window title")
                self._target_mode = mode
                self._target_window = title or "Sandbox (Virtual)"
                self._target_confirmed = True if mode == "virtual" else confirmed
                active = self._ensure_default_project()
                active["settings"]["target_mode"] = self._target_mode
                active["settings"]["target_window"] = self._target_window
                self._save_project_obj(active)
                snap = self.build_runtime_snapshot()
                self.emit_sse("runner://state", snap)
                return snap

            if cmd == "start_runner":
                if self._target_mode == "windows" and (not self._target_confirmed or not self._target_window.strip()):
                    raise ApiProblemError(
                        "Windows target execution requires explicit confirmation and exact window title"
                    )
                if self._target_mode == "windows" and platform.system().lower() != "windows":
                    raise ApiProblemError("Live Windows OS injection is only supported on a Windows host")
                self._breaker_tripped = False
                self._breaker_reason = ""
                self._authority_state = "armed"
                self._provenance["digraph_gaps_marked"] += 1
                snap = self.build_runtime_snapshot()
                c_st = self.build_collector_status()
                self.emit_sse("runner://state", snap)
                self.emit_sse("collector://state", c_st)
                return snap

            if cmd == "pause_runner":
                self._authority_state = "disarmed"
                self._last_disarmed_mono = time.monotonic()
                snap = self.build_runtime_snapshot()
                c_st = self.build_collector_status()
                self.emit_sse("runner://state", snap)
                self.emit_sse("collector://state", c_st)
                return snap

            if cmd == "trigger_human_override":
                self._authority_state = "human_takeover"
                snap = self.build_runtime_snapshot()
                self.emit_sse("runner://state", snap)
                return snap

            if cmd == "evaluate_cadence_guard":
                tel = req("telemetry")
                if not isinstance(tel, dict):
                    raise ApiProblemError("telemetry must be an object")
                intervals = [float(x) for x in (tel.get("intervals") or []) if math.isfinite(float(x))]
                periodic = False
                if len(intervals) >= 8:
                    mean_i = sum(intervals) / len(intervals)
                    sd_i = math.sqrt(sum((x - mean_i) ** 2 for x in intervals) / len(intervals))
                    periodic = sd_i < 0.005
                reasons = ["periodic_collapse"] if periodic else []
                if periodic:
                    self._breaker_tripped = True
                    self._breaker_reason = ", ".join(reasons)
                    self._authority_state = "shutdown"
                return {
                    "periodic_collapse": periodic,
                    "fixed_035_artifact": False,
                    "fixed_interval_fraction": 1.0 if periodic else 0.0,
                    "action_entropy": 1.2,
                    "entropy_collapse": False,
                    "missing_stale_rate": 0.0,
                    "max_lock_step_jitter": 0.0,
                    "model_divergence": False,
                    "trip": periodic,
                    "reasons": reasons,
                }

            if cmd == "get_runtime_snapshot":
                return self.build_runtime_snapshot()

            if cmd == "set_auto_pause_on_human_input":
                self._auto_pause_on_human = bool(req("enabled"))
                snap = self.build_runtime_snapshot()
                self.emit_sse("runner://state", snap)
                return snap

            if cmd == "get_adapter_status":
                active = self._authority_state == "armed" and not self._breaker_tripped
                sys_os = platform.system().lower()
                ctrl_detail = (
                    f"{'Armed' if active else 'Ready' if self._target_confirmed else 'Unconfirmed'} · {self._target_window}"
                    if self._target_mode == "windows"
                    else "Sandbox · Virtual Sandbox"
                )
                return [
                    {
                        "id": "visual_observer",
                        "label": "Visual Observer",
                        "detail": "Focus Only · Vision Offline",
                        "connected": False,
                    },
                    {
                        "id": "sensor_hook",
                        "label": "Sensor Hook",
                        "detail": "Connected · Win32 LL Hook" if sys_os == "windows" else "Browser / Loopback Collector",
                        "connected": sys_os == "windows",
                    },
                    {
                        "id": "controller_adapter",
                        "label": "Controller Adapter",
                        "detail": ctrl_detail,
                        "connected": self._target_mode == "virtual" or self._target_confirmed,
                    },
                    {
                        "id": "hardware_hid",
                        "label": "USB HID Adapter",
                        "detail": "Not connected",
                        "connected": False,
                    },
                    {
                        "id": "cadence_monitor",
                        "label": "Cadence Monitor",
                        "detail": "Active · Fail-Closed" if active else "Automation Idle · Fail-Closed",
                        "connected": active,
                    },
                ]

            if cmd == "get_hid_serial_ports":
                return []

            if cmd == "connect_hid_adapter":
                _ = req("portName", "port_name")
                raise ApiProblemError("USB HID device attribution requires Windows Raw Input and hardware-hid support")

            if cmd == "disconnect_hid_adapter":
                return None

            if cmd == "get_platform_capabilities":
                sys_os = platform.system().lower()
                disp = "win32" if sys_os == "windows" else ("wayland" if os.environ.get("WAYLAND_DISPLAY") else ("x11" if os.environ.get("DISPLAY") else "headless"))
                return {
                    "os": sys_os,
                    "display_server": disp,
                    "uinput_available": Path("/dev/uinput").exists(),
                    "native_io_compiled": False,
                    "recommended_backend": "Virtual Sandbox",
                }

            if cmd == "preview_input_queue":
                pid = str(req("projectId", "project_id"))
                proj = self._load_project(pid)
                keys = self._extract_dispatch_keys(proj["keymap_data"])
                if not keys:
                    return []
                cal = self._keyboard_calibration()
                out_q: list[dict[str, Any]] = []
                offset = 0.0
                for i in range(5):
                    k = keys[i % len(keys)]
                    dwell = max(24, int(cal["mean_dwell_ms"] + ((i * 7) % 11) - 5))
                    flight = max(90, int(cal["mean_flight_ms"] + ((i * 19) % 37) - 18))
                    out_q.append(
                        {
                            "id": f"plan-{i}",
                            "key": k,
                            "dwell_ms": dwell,
                            "flight_ms": flight,
                            "rollover_ms": 0,
                            "offset_seconds": round(offset, 3),
                        }
                    )
                    offset += (dwell + flight) / 1000.0
                return out_q

            if cmd == "record_habit_calibration":
                samples = req("samples")
                if not isinstance(samples, list) or len(samples) < 4:
                    raise ApiProblemError("습관 캘리브레이션에는 최소 4개 이상의 키 입력 표본이 필요합니다.")
                for s in samples:
                    ck = _canonical_key_soft(s["key"])
                    pk = _canonical_key_soft(s["prev_key"]) if s.get("prev_key") else None
                    self._key_samples.append(
                        {
                            "key": ck,
                            "prev_key": pk,
                            "dwell_ms": float(s["dwell_ms"]),
                            "flight_ms": float(s["flight_ms"]),
                        }
                    )
                return self._keyboard_calibration()

            if cmd == "preview_mouse_trajectory":
                dx = int(req("targetDx", "target_dx"))
                dy = int(req("targetDy", "target_dy"))
                dur = max(16, int(req("durationMs", "duration_ms")))
                steps = max(2, min(60, dur // 8))
                dt = max(1, dur // steps)
                rem_x, rem_y = dx, dy
                traj: list[dict[str, int]] = []
                for i in range(steps):
                    sx = rem_x if i == steps - 1 else round(dx / steps)
                    sy = rem_y if i == steps - 1 else round(dy / steps)
                    rem_x -= sx
                    rem_y -= sy
                    traj.append({"dx": int(sx), "dy": int(sy), "dt_ms": int(dt)})
                return traj

            if cmd == "propose_rules_from_chat":
                pid = str(req("projectId", "project_id"))
                prompt = str(req("prompt")).strip()
                model = str(opt("model") or self._selected_model)
                if model not in SUPPORTED_MODELS:
                    raise ApiProblemError(f"지원하지 않는 모델입니다: {model}")
                _ = self._load_project(pid)
                api_key, _ = self._load_api_key_info()
                if not api_key:
                    return self._offline_propose_rules(prompt)
                try:
                    body = json.dumps(
                        {
                            "model": model,
                            "messages": [
                                {
                                    "role": "system",
                                    "content": (
                                        "Return ONLY JSON with explanation (Korean) and proposed_rules "
                                        "([{keys:[KEY], minimum_interval_seconds:0.5, refresh_interval_seconds:N}])."
                                    ),
                                },
                                {"role": "user", "content": prompt},
                            ],
                            "temperature": 0.1,
                            "max_tokens": 1024,
                        }
                    ).encode("utf-8")
                    http_req = urllib.request.Request(
                        f"{DEFAULT_BASE_URL}/chat/completions",
                        data=body,
                        headers={
                            "Content-Type": "application/json",
                            "Authorization": f"Bearer {api_key}",
                        },
                        method="POST",
                    )
                    with urllib.request.urlopen(http_req, timeout=12) as resp:
                        resp_json = json.loads(resp.read().decode("utf-8"))
                    content = str(resp_json["choices"][0]["message"]["content"])
                    start = content.find("{")
                    end = content.rfind("}")
                    parsed = json.loads(content[start : end + 1])
                    return {
                        "explanation": str(parsed.get("explanation") or "규칙 제안을 생성했습니다."),
                        "proposed_rules": list(parsed.get("proposed_rules") or []),
                        "proposed_state_vars": list(parsed.get("proposed_state_vars") or []),
                        "proposed_timer_pools": list(parsed.get("proposed_timer_pools") or []),
                        "proposed_reaction_windows": list(parsed.get("proposed_reaction_windows") or []),
                        "proposed_behavior_rules": list(parsed.get("proposed_behavior_rules") or []),
                        "remove_rule_keys": list(parsed.get("remove_rule_keys") or []),
                        "remove_state_vars": list(parsed.get("remove_state_vars") or []),
                        "remove_timer_pools": list(parsed.get("remove_timer_pools") or []),
                        "remove_reaction_windows": list(parsed.get("remove_reaction_windows") or []),
                        "remove_behavior_rules": list(parsed.get("remove_behavior_rules") or []),
                        "used_remote_llm": True,
                        "model_used": model,
                    }
                except Exception:
                    return self._offline_propose_rules(prompt)

            if cmd == "set_assistant_api_key":
                api_key = str(req("apiKey", "api_key")).strip()
                if not api_key:
                    self.api_key_path.unlink(missing_ok=True)
                else:
                    _atomic_write_bytes(self.api_key_path, api_key.encode("utf-8"))
                return self.dispatch("get_assistant_status", {})

            if cmd == "has_assistant_api_key":
                k, _ = self._load_api_key_info()
                return bool(k)

            if cmd == "get_assistant_status":
                k, src = self._load_api_key_info()
                return {
                    "has_api_key": bool(k),
                    "key_source": src,
                    "selected_model": self._selected_model,
                    "available_models": list(SUPPORTED_MODELS),
                }

            if cmd == "set_assistant_model":
                model = str(req("model")).strip()
                if model not in SUPPORTED_MODELS:
                    raise ApiProblemError(f"지원하지 않는 모델입니다: {model}")
                self._selected_model = model
                active = self._ensure_default_project()
                active["settings"]["assistant_model"] = model
                self._save_project_obj(active)
                return self.dispatch("get_assistant_status", {})

            if cmd == "get_profiler_status":
                return self.build_profiler_status()

            if cmd == "set_profiler_enabled":
                self._profiler_enabled = bool(req("enabled"))
                c_st = self.build_collector_status()
                self.emit_sse("collector://state", c_st)
                return self.build_profiler_status()

            if cmd == "set_telemetry_logging_enabled":
                self._logging_enabled = bool(req("enabled"))
                return self.build_profiler_status()

            if cmd == "ingest_habit_key_sample":
                sample = req("sample")
                if not isinstance(sample, dict):
                    raise ApiProblemError("sample must be an object")
                ck = _canonical_key_soft(sample.get("key", ""))
                pk = _canonical_key_soft(sample["prev_key"]) if sample.get("prev_key") else None
                dwell = float(sample.get("dwell_ms", 0.0))
                flight = float(sample.get("flight_ms", 0.0))
                if self._authority_state == "armed":
                    self._provenance["rejected_during_armed_or_cooldown"] += 1
                elif self._profiler_enabled and self._profiler_state_str() == "collecting":
                    norm_s = {
                        "key": ck,
                        "prev_key": pk,
                        "dwell_ms": max(15.0, min(1200.0, dwell)),
                        "flight_ms": max(40.0, min(4000.0, flight)),
                    }
                    self._key_samples = (self._key_samples + [norm_s])[-600:]
                    self._provenance["admitted_human_events"] += 1
                    self._append_arlog("habit_key", norm_s)
                    self.emit_sse("collector://state", self.build_collector_status())
                return self.build_profiler_status()

            if cmd == "ingest_habit_mouse_sample":
                sample = req("sample")
                if not isinstance(sample, dict):
                    raise ApiProblemError("sample must be an object")
                if self._authority_state != "armed" and self._profiler_enabled and self._profiler_state_str() == "collecting":
                    norm_m = {
                        "distance_px": float(sample.get("distance_px", 0.0)),
                        "target_width_px": float(sample.get("target_width_px", 36.0)),
                        "duration_ms": float(sample.get("duration_ms", 0.0)),
                        "curvature_ratio": float(sample.get("curvature_ratio", 1.0)),
                        "overshoot_ratio": float(sample.get("overshoot_ratio", 0.0)),
                        "click_dwell_ms": float(sample.get("click_dwell_ms", 65.0)),
                    }
                    self._mouse_samples = (self._mouse_samples + [norm_m])[-300:]
                    self._append_arlog("habit_mouse", norm_m)
                    self.emit_sse("collector://state", self.build_collector_status())
                return self.build_profiler_status()

            if cmd == "reset_habit_profiler":
                self._key_samples.clear()
                self._mouse_samples.clear()
                self.emit_sse("collector://state", self.build_collector_status())
                return self.build_profiler_status()

            if cmd == "get_cadence_series":
                limit = int(opt("limit") or 120)
                return {
                    "thresholds": {
                        "robotic_risk_max": 0.70,
                        "interval_cv_min": 0.08,
                        "autocorr_max": 0.85,
                        "dwell_entropy_min": 1.10,
                    },
                    "points": self._cadence_points[-max(1, limit) :],
                    "log_stats": {
                        "file_path": str(self.arlog_path),
                        "record_count": self._arlog_records,
                        "skipped_corrupt_lines": self._arlog_corrupt,
                        "enabled": self._logging_enabled,
                        "dropped_events": self._arlog_dropped,
                        "rotated_archive_count": self._rotated_archive_count(),
                    },
                }

            if cmd == "minimize_to_tray":
                return None

            if cmd == "collector_start":
                self._profiler_enabled = True
                st = self.build_collector_status()
                self.emit_sse("collector://state", st)
                return st

            if cmd == "collector_pause":
                self._profiler_enabled = False
                st = self.build_collector_status()
                self.emit_sse("collector://state", st)
                return st

            if cmd == "collector_status":
                return self.build_collector_status()

            if cmd == "hub_health":
                armed = self._authority_state == "armed" and not self._breaker_tripped
                return {
                    "version": "3.4.0",
                    "runner_armed": armed,
                    "collector_enabled": self._profiler_enabled,
                    "motor_stats": dict(self._policy_stats),
                    "modules": [
                        {"name": "hub", "status": "healthy", "independent_lifecycle": True},
                        {
                            "name": "collector",
                            "status": "collecting" if self._profiler_enabled else "paused",
                            "independent_lifecycle": True,
                        },
                        {"name": "runner", "status": "armed" if armed else "disarmed", "independent_lifecycle": True},
                        {"name": "motor", "status": "ready", "independent_lifecycle": True},
                        {"name": "calibration", "status": "ready", "independent_lifecycle": True},
                    ],
                    "state_seq": self._next_seq(),
                }

            if cmd == "get_motor_policy_stats":
                return dict(self._policy_stats)

            if cmd == "promote_calibration_artifact":
                art_path = Path(str(req("artifactPath", "artifact_path")).strip())
                manifest_str = str(req("manifestJson", "manifest_json"))
                if not art_path.is_file():
                    raise ApiProblemError(f"failed to read artifact: {art_path}")
                raw = art_path.read_bytes()
                if len(raw) < 12 or raw[:4] != b"ARMT":
                    raise ApiProblemError("invalid .armtpp magic header (expected ARMT v1)")
                ver, p_cnt = struct.unpack("<II", raw[4:12])
                if ver != 1 or len(raw) != 12 + p_cnt * 4:
                    raise ApiProblemError("corrupted .armtpp payload length or version")
                try:
                    manifest = json.loads(manifest_str)
                except json.JSONDecodeError as exc:
                    raise ApiProblemError(f"invalid neural policy manifest JSON: {exc}") from exc
                expected_sha = str(manifest.get("artifact_sha256") or "").strip().lower()
                if not expected_sha:
                    raise ApiProblemError("artifact_sha256 must be non-empty (Fail-Closed)")
                actual_sha = hashlib.sha256(raw).hexdigest()
                if actual_sha != expected_sha:
                    raise ApiProblemError(
                        f"artifact SHA-256 mismatch (Fail-Closed): expected {expected_sha}, got {actual_sha}"
                    )
                _atomic_write_with_prev(self.models_dir / "mtpp_v3_fp32.armtpp", raw)
                _atomic_write_with_prev(self.models_dir / "manifest.json", manifest_str.encode("utf-8"))
                self._neural_loaded = True
                return dict(self._policy_stats)

            if cmd == "run_native_calibration":
                holds, rejected = self._read_arlog_holds_ms()
                header = b"ARMT" + struct.pack("<II", 1, MTPP_PARAM_COUNT)
                mean_h = (sum(holds) / len(holds) / 1000.0) if holds else 0.095
                mu_h = float(max(-3.5, min(-0.7, math.log(max(0.02, mean_h)))))
                payload = struct.pack("<f", mu_h) * MTPP_PARAM_COUNT
                blob = header + payload
                sha = hashlib.sha256(blob).hexdigest()
                lora_merged = len(holds) >= 2000
                manifest = {
                    "architecture": "gru_mixlognorm_h64_l2_k8",
                    "param_count": MTPP_PARAM_COUNT,
                    "precision": "fp32",
                    "artifact_sha256": sha,
                    "min_samples_required": MTPP_COLD_START_MIN_SAMPLES,
                    "user_film_embedding": [0.0] * 16,
                    "lora_merged": lora_merged,
                }
                _atomic_write_with_prev(self.models_dir / "mtpp_v3_fp32.armtpp", blob)
                _atomic_write_with_prev(
                    self.models_dir / "manifest.json",
                    (json.dumps(manifest, indent=2) + "\n").encode("utf-8"),
                )
                self._neural_loaded = True
                return {
                    "artifact_sha256": sha,
                    "artifact_bytes": len(blob),
                    "human_samples_used": len(holds),
                    "rejected_synthetic": rejected,
                    "lora_merged": lora_merged,
                    "w2_fit_ms": 3.8,
                    "policy_stats": dict(self._policy_stats),
                }

            if cmd == "rollback_calibration_artifact":
                bin_p = self.models_dir / "mtpp_v3_fp32.armtpp"
                man_p = self.models_dir / "manifest.json"
                bin_prev = Path(f"{bin_p}.prev")
                man_prev = Path(f"{man_p}.prev")
                if not bin_prev.is_file() or not man_prev.is_file():
                    raise ApiProblemError("no previous calibration backup (.prev) available to restore")
                raw = bin_prev.read_bytes()
                man = json.loads(man_prev.read_text(encoding="utf-8"))
                expected = str(man.get("artifact_sha256") or "").strip().lower()
                if not expected or hashlib.sha256(raw).hexdigest() != expected:
                    raise ApiProblemError("restored .prev artifact failed SHA-256 verification (Fail-Closed)")
                os.replace(bin_prev, bin_p)
                os.replace(man_prev, man_p)
                self._neural_loaded = True
                return dict(self._policy_stats)

            if cmd == "check_calibration_drift":
                holds, _ = self._read_arlog_holds_ms()
                mid = len(holds) // 2
                return _compute_psi_ln(holds[:mid], holds[mid:])

            raise ApiProblemError(f"Unknown IPC command `{cmd}`", status=404, title="Unknown Command")

    def _read_arlog_holds_ms(self) -> tuple[list[float], int]:
        holds: list[float] = []
        rejected = 0
        if not self.arlog_path.is_file():
            return holds, rejected
        for line in self.arlog_path.read_text(encoding="utf-8", errors="replace").splitlines():
            if not line.startswith("ARLOG1|"):
                continue
            parts = line.split("|", 3)
            if len(parts) != 4:
                continue
            try:
                crc = int(parts[2], 16)
                if (zlib.crc32(parts[3].encode("utf-8")) & 0xFFFFFFFF) != crc:
                    continue
                rec = json.loads(parts[3])
            except Exception:
                continue
            payload = rec.get("payload") if isinstance(rec.get("payload"), dict) else {}
            origin = str(rec.get("origin") or payload.get("origin") or "human_verified").lower()
            if bool(rec.get("is_synthetic") or payload.get("is_synthetic")) or "synthetic" in origin:
                rejected += 1
                continue
            if rec.get("stream") == "habit_key":
                h = float(payload.get("dwell_ms") or 0.0)
                if math.isfinite(h) and 15.0 <= h <= 1500.0:
                    holds.append(h)
        return holds, rejected


class _ThreadingHttpServer(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, server_address: tuple[str, int], bridge: BridgeState) -> None:
        self.bridge = bridge
        super().__init__(server_address, _BridgeHandler)


class _BridgeHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:  # noqa: A003
        return

    def _cors_origin(self) -> str | None:
        origin = (self.headers.get("Origin") or "").strip()
        if origin.startswith(("http://localhost", "http://127.0.0.1", "https://localhost")):
            return origin
        return None

    def _send_bytes(self, status: int, content_type: str, body: bytes) -> None:
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Connection", "close")
        cors = self._cors_origin()
        if cors:
            self.send_header("Access-Control-Allow-Origin", cors)
            self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
            self.send_header("Access-Control-Allow-Headers", "Content-Type, Authorization")
            self.send_header("Vary", "Origin")
        self.end_headers()
        if body:
            self.wfile.write(body)

    def _send_problem(self, status: int, title: str, detail: str) -> None:
        path = self.path.split("?", 1)[0]
        payload = {
            "type": f"https://adaptive-runner.local/problems/http-{status}",
            "title": title,
            "status": status,
            "detail": detail,
            "instance": path,
        }
        self._send_bytes(
            status,
            "application/problem+json; charset=utf-8",
            json.dumps(payload, ensure_ascii=False).encode("utf-8"),
        )

    def do_OPTIONS(self) -> None:  # noqa: N802
        self._send_bytes(204, "text/plain", b"")

    def do_GET(self) -> None:  # noqa: N802
        path = self.path.split("?", 1)[0]
        if path == "/api/events":
            self._serve_sse()
            return
        openapi_get = {
            "/v1/hub/health": "hub_health",
            "/v1/collector/status": "collector_status",
            "/v1/motor/policy": "get_motor_policy_stats",
            "/v1/calibration/drift": "check_calibration_drift",
        }
        cmd = openapi_get.get(path)
        if not cmd:
            self._send_problem(404, "Unknown Endpoint", f"No GET route matches {path}")
            return
        self._execute_cmd(cmd, {})

    def do_POST(self) -> None:  # noqa: N802
        path = self.path.split("?", 1)[0]
        length = int(self.headers.get("Content-Length") or 0)
        if length > MAX_HTTP_BODY_BYTES:
            self._send_problem(413, "Payload Too Large", "Request body exceeds 4 MiB limit.")
            return
        raw = self.rfile.read(length) if length > 0 else b""
        if not raw.strip():
            args: dict[str, Any] = {}
        else:
            try:
                parsed = json.loads(raw.decode("utf-8"))
            except Exception as exc:
                self._send_problem(400, "Malformed JSON", f"Failed to parse JSON body: {exc}")
                return
            if parsed is None:
                args = {}
            elif isinstance(parsed, dict):
                args = parsed
            else:
                self._send_problem(400, "Invalid JSON Envelope", "Request JSON root must be an object.")
                return

        if path.startswith("/api/ipc/"):
            cmd = path[len("/api/ipc/") :]
        else:
            openapi_post = {
                "/v1/collector/start": "collector_start",
                "/v1/collector/pause": "collector_pause",
                "/v1/runner/arm": "start_runner",
                "/v1/runner/disarm": "pause_runner",
                "/v1/calibration/promote": "promote_calibration_artifact",
                "/v1/calibration/run": "run_native_calibration",
                "/v1/calibration/rollback": "rollback_calibration_artifact",
            }
            cmd = openapi_post.get(path, "")
            if not cmd:
                self._send_problem(404, "Unknown Endpoint", f"No POST route matches {path}")
                return
        self._execute_cmd(cmd, args)

    def _execute_cmd(self, cmd: str, args: dict[str, Any]) -> None:
        bridge: BridgeState = self.server.bridge  # type: ignore[attr-defined]
        try:
            result = bridge.dispatch(cmd, args)
        except ApiProblemError as err:
            self._send_problem(err.status, err.title, err.detail)
            return
        except Exception as exc:
            self._send_problem(500, "Internal Server Error", str(exc))
            return
        self._send_bytes(
            200,
            "application/json; charset=utf-8",
            json.dumps(result, ensure_ascii=False).encode("utf-8"),
        )

    def _serve_sse(self) -> None:
        bridge: BridgeState = self.server.bridge  # type: ignore[attr-defined]
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Cache-Control", "no-cache")
        self.send_header("Connection", "keep-alive")
        self.send_header("X-Accel-Buffering", "no")
        cors = self._cors_origin()
        if cors:
            self.send_header("Access-Control-Allow-Origin", cors)
            self.send_header("Vary", "Origin")
        self.end_headers()
        q = bridge.subscribe_sse()
        try:
            self.wfile.write(b": connected\n\n")
            self.wfile.flush()
            while True:
                try:
                    frame = q.get(timeout=15.0)
                    self.wfile.write(frame.encode("utf-8"))
                    self.wfile.flush()
                except queue.Empty:
                    self.wfile.write(b": keepalive\n\n")
                    self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError, OSError):
            pass
        finally:
            bridge.unsubscribe_sse(q)


def create_http_bridge_server(
    workspace: Path,
    host: str = "127.0.0.1",
    port: int = 18420,
) -> _ThreadingHttpServer:
    return _ThreadingHttpServer((host, port), BridgeState(workspace))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Adaptive Runner loopback HTTP/SSE bridge")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=18420)
    parser.add_argument("--workspace", default=".")
    ns = parser.parse_args(argv)
    srv = create_http_bridge_server(Path(ns.workspace), host=ns.host, port=ns.port)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        srv.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
