"""CoArena-backed LLM engine for natural-language Blueprint graph construction."""

from __future__ import annotations

import base64
import json
import os
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from .consumer_graph import BlueprintGraph, GraphValidationError

DEFAULT_BASE_URL = "https://coarena.ai/api/v1"
DEFAULT_MODEL = "gpt-6-luna"

SYSTEM_PROMPT = """You are the Adaptive Runner Blueprint assistant. Your job is to understand the \
user's INTENT in natural language and convert it into Blueprint graph commands.

Current graph snapshot (JSON): {graph_snapshot}
Available keys: {available_keys}

## Understanding Intent
- The user describes a GAME STRATEGY or AUTOMATION GOAL. Listen to what they want to ACHIEVE,
  not just literal key names. For example:
  - "위쪽 방향키" or "방향키 위" = key "UP"
  - "D를 누르면" = key "d"
  - Numbers like "3개", "3번" etc. refer to COUNT or REPETITION, NOT key names.
  - If a described key is not in Available keys, say so clearly but try your best.
  - Interval/timing words: "20초 후" → minimum_interval_seconds=20, "19초마다" → refresh_interval_seconds=19
- When the user describes a GOAL (e.g. "목표를 계속 유지"), set up RECURRING rules with appropriate timers.
- If the user's request is partially doable, do the doable parts and explain what was skipped.

## Response Format
Return ONLY a valid JSON object. No prose before or after. No markdown fences.
{{
  "explanation": "한국어로 무엇을 했는지 1~3문장으로 설명.",
  "commands": [
    {{"action": "add_rule_lane", "key": "UP", "y": 94}},
    {{"action": "insert_condition", "rule_index": 0, "state_index": 0, "operator": "gte", "value": 0.5}},
    {{"action": "edit_node", "node_id": "node_id_here", "minimum_interval_seconds": 1.0}},
    {{"action": "remove_node", "node_id": "node_id_here"}},
    {{"action": "remove_rule", "rule_index": 0}},
    {{"action": "set_timer", "rule_index": 0, "minimum_interval_seconds": 1.0, "refresh_interval_seconds": 19.0}}
  ]
}}

Supported actions: add_rule_lane, insert_condition, edit_node, remove_node, remove_rule, set_timer.
State indexes 0–13. The JSON must be complete and valid."""


@dataclass
class ChatMessage:
    role: str
    content: str
    attachments: list[dict] = field(default_factory=list)
    preview: bool = False

    def to_api_message(self) -> dict:
        if not self.attachments:
            return {"role": self.role, "content": self.content}
        parts = [{"type": "text", "text": self.content}]
        for attachment in self.attachments:
            if attachment.get("type") == "image_base64":
                parts.append({
                    "type": "image_url",
                    "image_url": {
                        "url": f"data:{attachment['mime']};base64,{attachment['data']}",
                    },
                })
            elif attachment.get("type") == "text":
                parts.append({
                    "type": "text",
                    "text": f"[Attached file: {attachment['name']}]\n{attachment['data']}",
                })
        return {"role": self.role, "content": parts}


@dataclass
class ChatResponse:
    explanation: str
    commands: list[dict]
    raw: str


def load_api_key(workspace: Path | None = None) -> str:
    environment_key = os.environ.get("ADAPTIVE_RUNNER_API_KEY", "").strip()
    if environment_key:
        return environment_key
    if workspace is not None:
        key_path = Path(workspace) / ".adaptive-runner" / "api-key.txt"
        try:
            return key_path.read_text(encoding="utf-8").strip()
        except OSError:
            pass
    return ""


def encode_attachment(path: Path) -> dict:
    selected_path = Path(path)
    suffix = selected_path.suffix.lower()
    image_types = {
        ".png": "image/png",
        ".jpg": "image/jpeg",
        ".jpeg": "image/jpeg",
        ".gif": "image/gif",
        ".webp": "image/webp",
    }
    if suffix in image_types:
        max_bytes = 5 * 1024 * 1024
        if selected_path.stat().st_size > max_bytes:
            raise ValueError(f"Image attachment exceeds 5 MiB limit: {selected_path.name}")
        return {
            "type": "image_base64",
            "name": selected_path.name,
            "mime": image_types[suffix],
            "data": base64.b64encode(selected_path.read_bytes()).decode("ascii"),
        }
    try:
        content = selected_path.read_text(encoding="utf-8", errors="replace")[:8000]
    except OSError as exc:
        content = f"(Could not read attachment: {exc})"
    return {"type": "text", "name": selected_path.name, "data": content}


class BlueprintChatEngine:
    def __init__(self, api_key: str = "", base_url: str = DEFAULT_BASE_URL,
                 model: str = DEFAULT_MODEL, workspace: Path | None = None):
        self.api_key = api_key or load_api_key(workspace)
        self.base_url = base_url.rstrip("/")
        self.model = model
        self._history: list[ChatMessage] = []

    def reset_history(self) -> None:
        self._history.clear()

    def restore_history(self, messages: list[dict]) -> None:
        self._history = [
            ChatMessage(
                role=message["role"],
                content=str(
                    message.get("text")
                    if message.get("text") is not None
                    else message.get("content", "")
                ),
            )
            for message in messages
            if isinstance(message, dict) and message.get("role") in ("user", "assistant")
        ]

    def send(
        self,
        user_message: str,
        attachments: list[Path] = (),
        graph_snapshot: dict | None = None,
        available_keys: list[str] | None = None,
        *,
        http_client: Any = None,
    ) -> ChatResponse:
        system_content = SYSTEM_PROMPT.format(
            graph_snapshot=json.dumps(graph_snapshot or {}, ensure_ascii=False),
            available_keys=json.dumps(available_keys or [], ensure_ascii=False),
        )
        user_message_value = ChatMessage(
            role="user",
            content=user_message,
            attachments=[encode_attachment(Path(path)) for path in attachments],
        )
        messages = [{"role": "system", "content": system_content}]
        messages.extend(message.to_api_message() for message in self._history)
        messages.append(user_message_value.to_api_message())
        payload = json.dumps({
            "model": self.model,
            "messages": messages,
            "max_tokens": 2048,
            "temperature": 0.1,
        }).encode("utf-8")
        raw = self._http_post("/chat/completions", payload, http_client)
        try:
            data = json.loads(raw)
            content = data["choices"][0]["message"]["content"]
            if isinstance(content, list):
                content = "".join(
                    str(part.get("text", ""))
                    for part in content
                    if isinstance(part, dict)
                )
            response_text = str(content).strip()
        except (KeyError, IndexError, TypeError, json.JSONDecodeError) as exc:
            raise ValueError(f"Could not parse LLM response: {exc}") from exc
        response = self._parse_response(response_text)
        self._history.extend((user_message_value, ChatMessage(role="assistant", content=response.explanation)))
        return response

    def _http_post(self, path: str, payload: bytes, http_client: Any) -> str:
        if http_client is not None:
            response = http_client(path, payload)
            return response.decode("utf-8") if isinstance(response, bytes) else str(response)
        if not self.api_key:
            raise ValueError("Set ADAPTIVE_RUNNER_API_KEY or add .adaptive-runner/api-key.txt before sending a request.")
        if not (self.base_url.startswith("https://") or self.base_url.startswith("http://127.0.0.1") or self.base_url.startswith("http://localhost")):
            raise ValueError(f"Refusing non-HTTPS remote endpoint: {self.base_url}")
        request = urllib.request.Request(
            self.base_url + path,
            data=payload,
            method="POST",
            headers={
                "Content-Type": "application/json",
                "Authorization": f"Bearer {self.api_key}",
            },
        )
        try:
            with urllib.request.urlopen(request, timeout=30) as response:
                return response.read().decode("utf-8")
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            raise ValueError(f"API error {exc.code}: {detail}") from exc
        except urllib.error.URLError as exc:
            raise ValueError(f"API connection failed: {exc.reason}") from exc

    @staticmethod
    def _extract_json(text: str) -> str:
        """Extract the first complete JSON object from text that may contain prose."""
        stripped = text.strip()
        # Unwrap markdown code fences
        if stripped.startswith("```"):
            lines = stripped.splitlines()
            inner = lines[1:-1] if len(lines) > 1 and lines[-1].strip().startswith("```") else lines[1:]
            stripped = "\n".join(inner).strip()

        # Phase 25 (RT-29): String/escape-aware balanced JSON object extraction (parity with Rust llm.rs).
        brace_pos = stripped.find("{")
        if brace_pos != -1:
            candidate = stripped[brace_pos:]
            depth = 0
            in_string = False
            escaped = False
            for i, ch in enumerate(candidate):
                if in_string:
                    if escaped:
                        escaped = False
                    elif ch == "\\":
                        escaped = True
                    elif ch == '"':
                        in_string = False
                    continue
                if ch == '"':
                    in_string = True
                elif ch == "{":
                    depth += 1
                elif ch == "}":
                    depth -= 1
                    if depth == 0:
                        return candidate[: i + 1]
            return candidate

        return stripped

    @staticmethod
    def _parse_response(text: str) -> ChatResponse:
        candidate = BlueprintChatEngine._extract_json(text)
        try:
            data = json.loads(candidate)
        except json.JSONDecodeError:
            # Last-resort: try to recover truncated JSON by closing open brackets
            try:
                fixed = candidate
                open_brackets = fixed.count("{") - fixed.count("}")
                open_arrays = fixed.count("[") - fixed.count("]")
                # Close any unclosed string (heuristic: odd quotes in last segment)
                if fixed.rstrip().endswith(","):
                    fixed = fixed.rstrip()[:-1]
                fixed += "]" * max(0, open_arrays) + "}" * max(0, open_brackets)
                data = json.loads(fixed)
            except json.JSONDecodeError as exc:
                raise ValueError(
                    f"LLM response is not valid JSON: {exc}\nResponse: {text[:300]}"
                ) from exc
        if not isinstance(data, dict):
            raise ValueError("LLM response JSON must be an object.")
        commands = data.get("commands", [])
        if not isinstance(commands, list):
            commands = []
        # Drop any non-dict items silently
        commands = [c for c in commands if isinstance(c, dict)]
        return ChatResponse(
            explanation=str(data.get("explanation", "")),
            commands=commands,
            raw=text,
        )


def _execute_commands(graph: BlueprintGraph, commands: list[dict]) -> list[str]:
    errors = []
    for command in commands:
        action = command.get("action")
        try:
            if action == "add_rule_lane":
                available = list(graph.available_keys)
                key = command.get("key", available[0] if available else "")
                if not isinstance(key, str) or (available and key not in available):
                    raise GraphValidationError("target key is not configured in the current keymap")
                max_y = max((node.position[1] for node in graph.nodes.values()), default=-76.0)
                lane_y = command.get("y")
                if lane_y is None:
                    lane_y = max_y + 76.0
                rule_index = max(
                    (int(node.data["rule_index"]) for node in graph.nodes.values()),
                    default=-1,
                ) + 1
                graph.add_rule_lane(rule_index, key, float(lane_y))
            elif action == "insert_condition":
                graph.insert_condition(
                    int(command["rule_index"]),
                    state_index=int(command.get("state_index", 0)),
                    operator=command.get("operator", "eq"),
                    value=float(command.get("value", 0)),
                )
            elif action == "edit_node":
                node_id = command["node_id"]
                if node_id not in graph.nodes:
                    raise GraphValidationError(f"unknown node: {node_id}")
                node = graph.nodes[node_id]
                allowed_fields = {
                    "target": {"key"},
                    "timer": {"minimum_interval_seconds", "refresh_interval_seconds"},
                    "condition": {"state_index", "operator", "value"},
                    "trigger": set(),
                    "action": set(),
                }[node.kind]
                if "field" in command:
                    field = command["field"]
                    if field not in allowed_fields:
                        raise GraphValidationError(f"field {field!r} cannot be edited on a {node.kind} node")
                    updates = {field: command.get("value")}
                else:
                    updates = {
                        key: value
                        for key, value in command.items()
                        if key not in ("action", "node_id")
                    }
                    if any(key not in allowed_fields for key in updates):
                        raise GraphValidationError(f"unsupported edit for {node.kind} node")
                if "state_index" in updates:
                    updates["state_index"] = int(updates["state_index"])
                if "value" in updates:
                    updates["value"] = float(updates["value"])
                if "minimum_interval_seconds" in updates:
                    updates["minimum_interval_seconds"] = float(updates["minimum_interval_seconds"])
                if "refresh_interval_seconds" in updates and updates["refresh_interval_seconds"] is not None:
                    updates["refresh_interval_seconds"] = float(updates["refresh_interval_seconds"])
                node.data.update(updates)
            elif action == "remove_node":
                graph.remove_node(command["node_id"])
            elif action == "remove_rule":
                graph.remove_rule(int(command["rule_index"]))
            elif action == "set_timer":
                rule_index = int(command["rule_index"])
                timers = [
                    node for node in graph.nodes.values()
                    if node.kind == "timer" and int(node.data["rule_index"]) == rule_index
                ]
                if not timers:
                    raise GraphValidationError(f"unknown rule lane: {rule_index}")
                refresh = command.get("refresh_interval_seconds")
                for timer in timers:
                    timer.data["minimum_interval_seconds"] = float(
                        command.get("minimum_interval_seconds", 0.0)
                    )
                    timer.data["refresh_interval_seconds"] = None if refresh is None else float(refresh)
            else:
                raise ValueError(f"unknown command action: {action}")
        except (GraphValidationError, KeyError, TypeError, ValueError, IndexError) as exc:
            errors.append(f"{action}: {exc}")
    return errors
