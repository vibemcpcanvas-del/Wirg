from __future__ import annotations

import json
from types import SimpleNamespace

import pytest

from adaptive_runner._sandbox_controller import SandboxStudioController
from adaptive_runner.config import InputCondition, InputRule, default_keymap
from adaptive_runner.consumer_graph import (
    BLUEPRINT_COLUMN_X,
    BLUEPRINT_LANE_GAP,
    BLUEPRINT_ROW_STEP,
    BlueprintGraph,
    GraphValidationError,
)


def test_keymap_round_trips_through_ordered_blueprint_graph():
    keymap = default_keymap()
    rule = InputRule(
        keys=("d",),
        conditions=(
            InputCondition(2, "gte", 0.5),
            InputCondition(7, "lt", 4.0),
        ),
        minimum_interval_seconds=0.5,
        refresh_interval_seconds=2.0,
    )
    keymap = type(keymap).from_mapping({**keymap.to_mapping(), "input_rules": [rule.to_mapping()]})

    graph = BlueprintGraph.from_keymap(keymap)

    assert graph.compile() == (rule,)
    assert [node.kind for node in graph.nodes.values()].count("condition") == 2
    assert {node.kind for node in graph.nodes.values()} == {"trigger", "condition", "timer", "action", "target"}
    assert all(edge.curved for edge in graph.edges.values())


def test_graph_to_dict_from_dict_round_trips_json_and_preserves_id_counters():
    keymap = type(default_keymap()).from_mapping({
        **default_keymap().to_mapping(),
        "input_rules": [{"keys": ["d", "x"]}],
    })
    graph = BlueprintGraph.from_keymap(keymap)
    first_node = next(iter(graph.nodes.values()))
    graph.move_node(first_node.node_id, 41.5, 73.25)

    restored = BlueprintGraph.from_dict(json.loads(json.dumps(graph.to_dict())))

    assert restored.snapshot() == graph.snapshot()
    assert restored.available_keys == graph.available_keys
    new_node = restored.add_node("condition", rule_index=0)
    new_edge = restored.connect(
        next(node.node_id for node in restored.nodes.values() if node.kind == "trigger"),
        new_node,
    )
    assert new_node not in graph.nodes
    assert new_edge not in graph.edges


def test_graph_from_dict_rejects_unknown_edge_references():
    with pytest.raises(GraphValidationError, match="unknown target"):
        BlueprintGraph.from_dict({
            "nodes": [{"node_id": "trigger-0", "kind": "trigger", "position": [0, 0], "data": {"rule_index": 0}}],
            "edges": [{"edge_id": "edge-0", "source": "trigger-0", "target": "missing"}],
        })


def test_graph_rejects_incomplete_or_illegal_connections_without_mutating_source():
    graph = BlueprintGraph.empty()
    trigger = graph.add_node("trigger", rule_index=0)
    target = graph.add_node("target", rule_index=0, key="d")
    original = graph.snapshot()

    with pytest.raises(GraphValidationError, match="legal"):
        graph.connect(target, trigger)
    assert graph.snapshot() == original

    with pytest.raises(GraphValidationError, match="timer"):
        graph.compile()
    assert graph.snapshot() == original


def test_graph_disconnect_and_compile_are_deterministic():
    graph = BlueprintGraph.empty()
    trigger = graph.add_node("trigger", rule_index=0)
    timer = graph.add_node("timer", rule_index=0, minimum_interval_seconds=0.0)
    action = graph.add_node("action", rule_index=0)
    target = graph.add_node("target", rule_index=0, key="d")
    graph.connect(trigger, timer)
    graph.connect(timer, action)
    edge_id = graph.connect(action, target)

    assert graph.compile() == (InputRule(keys=("d",)),)
    graph.disconnect(edge_id)
    with pytest.raises(GraphValidationError, match="target"):
        graph.compile()


def test_controller_graph_apply_is_transactional_and_updates_active_keymap():
    studio = SandboxStudioController()
    keymap = type(studio.keymap).from_mapping({**studio.keymap.to_mapping(), "input_rules": [{"keys": ["d"]}]})
    graph = BlueprintGraph.from_keymap(keymap)
    target = next(node for node in graph.nodes.values() if node.kind == "target")
    target.data["key"] = "x"

    assert studio.apply_blueprint(graph) is not None
    assert studio.keymap.input_rules[0].keys == ("x",)

    invalid = BlueprintGraph.from_keymap(studio.keymap)
    invalid.disconnect(next(iter(invalid.edges)))
    before = studio.keymap
    assert studio.apply_blueprint(invalid) is None
    assert studio.keymap == before
    assert studio.summary["validation_level"] == "error"


def test_rule_lane_palette_operations_insert_remove_and_reflow_nodes():
    graph = BlueprintGraph.empty()
    first_target = graph.add_rule_lane(0, "d", 18.0)
    second_target = graph.add_rule_lane(1, "x", 162.0)
    trigger = next(node for node in graph.nodes.values() if node.kind == "trigger" and node.data["rule_index"] == 0)
    timer = next(node for node in graph.nodes.values() if node.kind == "timer" and node.data["rule_index"] == 0)

    condition_id = graph.insert_condition(0, state_index=2, operator="gte", value=0.5)
    condition = graph.nodes[condition_id]
    assert any(edge.source == trigger.node_id and edge.target == condition_id for edge in graph.edges.values())
    assert any(edge.source == condition_id and edge.target == timer.node_id for edge in graph.edges.values())
    assert not any(edge.source == trigger.node_id and edge.target == timer.node_id for edge in graph.edges.values())
    second_condition_id = graph.insert_condition(0, state_index=3, operator="lt", value=2.0)
    assert any(edge.source == condition_id and edge.target == second_condition_id for edge in graph.edges.values())
    assert any(edge.source == second_condition_id and edge.target == timer.node_id for edge in graph.edges.values())
    assert graph.nodes[second_target].position[1] == 230.0
    assert graph.compile()[0].conditions == (
        InputCondition(2, "gte", 0.5), InputCondition(3, "lt", 2.0),
    )

    graph.remove_node(second_condition_id)
    assert any(edge.source == condition_id and edge.target == timer.node_id for edge in graph.edges.values())
    assert graph.nodes[second_target].position[1] == 162.0
    graph.remove_node(condition_id)
    assert any(edge.source == trigger.node_id and edge.target == timer.node_id for edge in graph.edges.values())

    graph.remove_rule(0)
    assert first_target not in graph.nodes
    assert second_target in graph.nodes
    assert graph.nodes[second_target].data["rule_index"] == 0
    assert graph.nodes[second_target].position[1] == 18.0


def test_fake_canvas_supports_move_connect_disconnect_and_curved_rendering():
    from adaptive_runner._sandbox_view import BlueprintCanvas

    class Canvas:
        def __init__(self):
            self.items = []
            self.bindings = {}
            self.next_id = 1
        def bind(self, sequence, callback): self.bindings[sequence] = callback
        def delete(self, *_args): self.items.clear()
        def create_rectangle(self, *args, **kwargs): return self._create("rectangle", args, kwargs)
        def create_oval(self, *args, **kwargs): return self._create("oval", args, kwargs)
        def create_text(self, *args, **kwargs): return self._create("text", args, kwargs)
        def create_line(self, *args, **kwargs): return self._create("line", args, kwargs)
        def itemconfigure(self, *_args, **_kwargs): pass
        def coords(self, *_args): return ()
        def _create(self, kind, args, kwargs):
            item = (self.next_id, kind, args, kwargs)
            self.next_id += 1
            self.items.append(item)
            return item[0]

    keymap = type(default_keymap()).from_mapping({**default_keymap().to_mapping(), "input_rules": [{"keys": ["d"]}]})
    graph = BlueprintGraph.from_keymap(keymap)
    canvas = Canvas()
    view = BlueprintCanvas(canvas, graph, on_change=lambda: None)
    view.render()

    assert any(item[1] == "line" and item[3].get("smooth") for item in canvas.items)
    assert view.port_at(0, 0) is None
    node_id = next(iter(graph.nodes))
    view.move_node(node_id, 20, 30)
    assert graph.nodes[node_id].position == (20, 30)

    extra = graph.add_node("condition", rule_index=0, position=(250, 180), order=9, state_index=1, operator="gte", value=0.0)
    trigger = next(node.node_id for node in graph.nodes.values() if node.kind == "trigger")
    source_x, source_y = view._port_position(graph.nodes[trigger], "out")
    target_x, target_y = view._port_position(graph.nodes[extra], "in")
    view._press(SimpleNamespace(x=source_x, y=source_y))
    view._motion(SimpleNamespace(x=target_x, y=target_y))
    assert view.hover_port == (extra, "in")
    view._release(SimpleNamespace(x=target_x, y=target_y))
    assert view.selected_edge in graph.edges
    view.disconnect_selected()
    assert view.selected_edge is None
    view.edit_node(extra, state_index=3, operator="lt", value=2.0)
    assert graph.nodes[extra].data["state_index"] == 3


def test_multi_rule_layout_has_compact_columns_and_non_overlapping_lanes():
    rules = [
        {"keys": ["d", "x"], "conditions": [
            {"state_index": 0, "operator": "gte", "value": 0},
            {"state_index": 1, "operator": "lt", "value": 2},
        ]},
        {"keys": ["w"], "conditions": [{"state_index": 2, "operator": "eq", "value": 1}]},
    ]
    keymap = type(default_keymap()).from_mapping({**default_keymap().to_mapping(), "input_rules": rules})
    graph = BlueprintGraph.from_keymap(keymap)
    boxes = []
    for node in graph.nodes.values():
        x, y = node.position
        boxes.append((node.node_id, x, y, x + 110, y + 50))
        assert x in BLUEPRINT_COLUMN_X.values()
        assert x + 110 <= 700
    for left_index, left in enumerate(boxes):
        for right in boxes[left_index + 1:]:
            overlap_x = left[1] < right[3] and right[1] < left[3]
            overlap_y = left[2] < right[4] and right[2] < left[4]
            assert not (overlap_x and overlap_y), (left, right)
    rule_lanes = {}
    for node in graph.nodes.values():
        rule_lanes.setdefault(node.data["rule_index"], []).append(node.position[1])
    assert min(rule_lanes[1]) >= max(rule_lanes[0]) + BLUEPRINT_LANE_GAP - BLUEPRINT_ROW_STEP


def test_wire_hit_selection_and_illegal_connection_error_callback():
    from adaptive_runner._sandbox_view import BlueprintCanvas

    class Canvas:
        def __init__(self): self.items = []; self.bindings = {}
        def bind(self, sequence, callback): self.bindings[sequence] = callback
        def delete(self, *_args): self.items.clear()
        def configure(self, **_kwargs): pass
        def create_line(self, *args, **kwargs): self.items.append(("line", args, kwargs)); return len(self.items)
        def create_rectangle(self, *args, **kwargs): self.items.append(("rectangle", args, kwargs)); return len(self.items)
        def create_oval(self, *args, **kwargs): self.items.append(("oval", args, kwargs)); return len(self.items)
        def create_text(self, *args, **kwargs): self.items.append(("text", args, kwargs)); return len(self.items)

    graph = BlueprintGraph.from_keymap(type(default_keymap()).from_mapping({**default_keymap().to_mapping(), "input_rules": [{"keys": ["d"]}]}))
    errors = []
    view = BlueprintCanvas(Canvas(), graph, on_error=errors.append)
    edge = next(iter(graph.edges.values()))
    points = view._edge_points(edge)
    view._press(SimpleNamespace(x=(points[0] + points[2]) / 2, y=(points[1] + points[3]) / 2))
    assert view.selected_edge == edge.edge_id

    target = next(node.node_id for node in graph.nodes.values() if node.kind == "target")
    trigger = next(node.node_id for node in graph.nodes.values() if node.kind == "trigger")
    before = graph.snapshot()
    assert view.connect_ports((target, "out"), (trigger, "in")) is None
    assert errors and "legal" in str(errors[-1])
    assert graph.snapshot() == before
