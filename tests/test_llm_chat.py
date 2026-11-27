from __future__ import annotations

import base64
import json

import pytest

from adaptive_runner.consumer_graph import BlueprintGraph
from adaptive_runner.llm_chat import (
    BlueprintChatEngine,
    ChatMessage,
    _execute_commands,
    encode_attachment,
    load_api_key,
)


def test_api_key_prefers_environment_over_workspace_file(monkeypatch, tmp_path):
    key_path = tmp_path / ".adaptive-runner" / "api-key.txt"
    key_path.parent.mkdir()
    key_path.write_text("workspace-key\n", encoding="utf-8")

    assert load_api_key(tmp_path) == "workspace-key"
    monkeypatch.setenv("ADAPTIVE_RUNNER_API_KEY", "environment-key")
    assert load_api_key(tmp_path) == "environment-key"


def test_attachments_encode_to_text_and_image_api_parts(tmp_path):
    text_path = tmp_path / "notes.txt"
    text_path.write_text("hello", encoding="utf-8")
    image_path = tmp_path / "pixel.png"
    image_path.write_bytes(b"\x89PNG\r\n")

    text_attachment = encode_attachment(text_path)
    image_attachment = encode_attachment(image_path)

    assert text_attachment == {"type": "text", "name": "notes.txt", "data": "hello"}
    assert image_attachment["type"] == "image_base64"
    assert base64.b64decode(image_attachment["data"]) == b"\x89PNG\r\n"
    message = ChatMessage("user", "look", [text_attachment, image_attachment]).to_api_message()
    assert message["role"] == "user"
    assert message["content"][1]["type"] == "text"
    assert message["content"][2]["image_url"]["url"].startswith("data:image/png;base64,")


def test_send_builds_payload_parses_fenced_json_and_records_history(tmp_path):
    attachment = tmp_path / "request.txt"
    attachment.write_text("state details", encoding="utf-8")
    calls = []

    def http_client(path, payload):
        calls.append((path, json.loads(payload)))
        return json.dumps({
            "choices": [{
                "message": {
                    "content": '```json\n{"explanation":"규칙을 준비했습니다.","commands":[] after?}\n```',
                },
            }],
        })

    engine = BlueprintChatEngine(api_key="test-key", model="test-model")
    with pytest.raises(ValueError, match="not valid JSON"):
        engine.send(
            "규칙을 추가해 줘",
            attachments=[attachment],
            graph_snapshot={"nodes": []},
            available_keys=["d"],
            http_client=http_client,
        )

    def valid_http_client(path, payload):
        calls.append((path, json.loads(payload)))
        return json.dumps({
            "choices": [{
                "message": {
                    "content": '```json\n{"explanation":"규칙을 준비했습니다.","commands":[]}\n```',
                },
            }],
        })

    response = engine.send(
        "규칙을 추가해 줘",
        attachments=[attachment],
        graph_snapshot={"nodes": []},
        available_keys=["d"],
        http_client=valid_http_client,
    )

    assert response.explanation == "규칙을 준비했습니다."
    assert response.commands == []
    assert calls[-1][0] == "/chat/completions"
    payload = calls[-1][1]
    assert payload["model"] == "test-model"
    assert '"d"' in payload["messages"][0]["content"]
    assert payload["messages"][-1]["content"][0]["text"] == "규칙을 추가해 줘"
    assert len(engine._history) == 2
    assert engine._history[0].role == "user"
    assert engine._history[1].role == "assistant"


def test_parse_response_and_restore_history_reject_bad_shapes():
    with pytest.raises(ValueError, match="must be an object"):
        BlueprintChatEngine._parse_response("[]")
    # Non-list commands are silently ignored (robustness): ensure no crash and empty list returned
    result = BlueprintChatEngine._parse_response('{"commands": {}, "explanation": "ok"}')
    assert result.commands == []
    with pytest.raises(ValueError, match="not valid JSON"):
        BlueprintChatEngine._parse_response("not json")

    # Mixed prose + JSON: should extract JSON portion and succeed
    mixed = 'UP 이동 규칙을 추가합니다.\n{"explanation": "규칙 추가", "commands": []}'
    result = BlueprintChatEngine._parse_response(mixed)
    assert result.explanation == "규칙 추가"
    assert result.commands == []

    # Truncated JSON: a structurally complete-enough truncation recovers gracefully
    # (closed string values, missing closing bracket/brace only)
    truncated_ok = '{"explanation": "규칙 추가", "commands": [{"action": "add_rule_lane", "key": "UP"}'
    result = BlueprintChatEngine._parse_response(truncated_ok)
    assert result.explanation == "규칙 추가"

    engine = BlueprintChatEngine(api_key="test-key")
    engine.restore_history([
        {"role": "user", "content": "ok"},
        {"role": "system", "content": "ignored"},
        {"content": "also ignored"},
        "malformed",
    ])
    assert [(item.role, item.content) for item in engine._history] == [("user", "ok")]


def test_execute_commands_updates_graph_and_reports_invalid_commands():
    graph = BlueprintGraph.empty(available_keys=("d", "x"))
    graph.add_rule_lane(0, "d", 18.0)
    target = next(node for node in graph.nodes.values() if node.kind == "target")

    errors = _execute_commands(graph, [
        {"action": "edit_node", "node_id": target.node_id, "field": "key", "value": "x"},
        {"action": "insert_condition", "rule_index": 0, "state_index": 2, "operator": "gte", "value": 0.5},
        {"action": "set_timer", "rule_index": 0, "minimum_interval_seconds": 0.5, "refresh_interval_seconds": 2},
    ])

    assert errors == []
    assert graph.compile()[0].keys == ("x",)
    assert graph.compile()[0].conditions[0].state_index == 2
    assert graph.compile()[0].minimum_interval_seconds == 0.5

    errors = _execute_commands(graph, [
        {"action": "edit_node", "node_id": "missing", "field": "key", "value": "x"},
        {"action": "edit_node", "node_id": target.node_id, "field": "operator", "value": "eq"},
        {"action": "unknown"},
    ])
    assert len(errors) == 3
    assert "unknown node" in errors[0]
    assert "cannot be edited" in errors[1]
    assert "unknown command action" in errors[2]


def test_send_requires_a_key_when_no_custom_http_client_is_supplied():
    engine = BlueprintChatEngine(api_key="")
    with pytest.raises(ValueError, match="ADAPTIVE_RUNNER_API_KEY"):
        engine.send("hello")
