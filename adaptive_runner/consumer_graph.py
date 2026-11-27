"""Deterministic node-and-wire representation for consumer input rules."""

from __future__ import annotations

from dataclasses import dataclass, field
from collections.abc import Mapping, Sequence

from .config import InputCondition, InputRule, KeymapConfig, default_keymap


BLUEPRINT_COLUMN_X = {
    "trigger": 16.0,
    "condition": 152.0,
    "timer": 288.0,
    "action": 424.0,
    "target": 560.0,
}
BLUEPRINT_ROW_STEP = 68.0
BLUEPRINT_LANE_GAP = 76.0
BLUEPRINT_START_Y = 18.0


class GraphValidationError(ValueError):
    """Raised when a consumer blueprint cannot be compiled safely."""


@dataclass
class GraphNode:
    node_id: str
    kind: str
    position: tuple[float, float]
    data: dict[str, object] = field(default_factory=dict)


@dataclass(frozen=True)
class GraphEdge:
    edge_id: str
    source: str
    target: str
    source_port: str = "out"
    target_port: str = "in"
    curved: bool = True


class BlueprintGraph:
    _LEGAL_CONNECTIONS = {
        "trigger": frozenset({"condition", "timer", "action"}),
        "condition": frozenset({"condition", "timer", "action"}),
        "timer": frozenset({"action"}),
        "action": frozenset({"target"}),
    }

    def __init__(self, *, available_keys=()):
        self.nodes: dict[str, GraphNode] = {}
        self.edges: dict[str, GraphEdge] = {}
        self.available_keys = tuple(available_keys)
        self._next_node = 0
        self._next_edge = 0

    @classmethod
    def empty(cls, *, available_keys=None):
        selected = default_keymap() if available_keys is None else available_keys
        if isinstance(selected, KeymapConfig):
            selected = (*selected.action_keys.values(), *selected.noise_keys)
        return cls(available_keys=selected)

    @classmethod
    def from_keymap(cls, keymap: KeymapConfig):
        graph = cls.empty(available_keys=keymap)
        lane_y = BLUEPRINT_START_Y
        for rule_index, rule in enumerate(keymap.input_rules):
            lane_y = graph._add_rule(rule_index, rule, lane_y)
        return graph

    def add_node(self, kind: str, *, rule_index: int, position=(40.0, 40.0), **data) -> str:
        if kind not in {"trigger", "condition", "timer", "action", "target"}:
            raise GraphValidationError(f"unsupported node kind: {kind}")
        node_id = f"{kind}-{self._next_node}"
        self._next_node += 1
        payload = {"rule_index": rule_index, **data}
        self.nodes[node_id] = GraphNode(node_id, kind, tuple(position), payload)
        return node_id

    def move_node(self, node_id: str, x: float, y: float) -> None:
        node = self._node(node_id)
        node.position = (float(x), float(y))

    def connect(self, source: str, target: str, *, source_port="out", target_port="in") -> str:
        left = self._node(source)
        right = self._node(target)
        if right.kind not in self._LEGAL_CONNECTIONS.get(left.kind, ()):
            raise GraphValidationError(f"connection from {left.kind} to {right.kind} is not legal")
        if left.data["rule_index"] != right.data["rule_index"]:
            raise GraphValidationError("connections must stay inside one rule")
        if self._reachable(target, source):
            raise GraphValidationError("connections cannot create a cycle")
        if any(edge.source == source and edge.target == target for edge in self.edges.values()):
            raise GraphValidationError("connection already exists")
        edge_id = f"edge-{self._next_edge}"
        self._next_edge += 1
        self.edges[edge_id] = GraphEdge(edge_id, source, target, source_port, target_port)
        return edge_id

    def disconnect(self, edge_id: str) -> None:
        if edge_id not in self.edges:
            raise GraphValidationError(f"unknown connection: {edge_id}")
        del self.edges[edge_id]

    def add_rule_lane(self, rule_index: int, key: str, lane_y: float) -> str:
        trigger = self.add_node(
            "trigger", rule_index=rule_index,
            position=(BLUEPRINT_COLUMN_X["trigger"], lane_y),
        )
        timer = self.add_node(
            "timer", rule_index=rule_index,
            position=(BLUEPRINT_COLUMN_X["timer"], lane_y),
            minimum_interval_seconds=0.0, refresh_interval_seconds=None,
        )
        action = self.add_node(
            "action", rule_index=rule_index,
            position=(BLUEPRINT_COLUMN_X["action"], lane_y),
        )
        target = self.add_node(
            "target", rule_index=rule_index,
            position=(BLUEPRINT_COLUMN_X["target"], lane_y),
            order=0, key=key,
        )
        self.connect(trigger, timer)
        self.connect(timer, action)
        self.connect(action, target)
        return target

    def insert_condition(self, rule_index: int, *, state_index=0, operator="eq", value=0.0) -> str:
        lane_nodes = [node for node in self.nodes.values() if node.data["rule_index"] == rule_index]
        triggers = [node for node in lane_nodes if node.kind == "trigger"]
        timers = [node for node in lane_nodes if node.kind == "timer"]
        conditions = sorted(
            (node for node in lane_nodes if node.kind == "condition"),
            key=lambda node: int(node.data.get("order", 0)),
        )
        if len(triggers) != 1 or len(timers) != 1:
            raise GraphValidationError("select a rule lane with one trigger and one timer")

        trigger = triggers[0]
        timer = timers[0]
        previous = conditions[-1] if conditions else trigger
        old_row_count = self._lane_row_count(lane_nodes)
        for edge in tuple(self.edges.values()):
            if edge.source == previous.node_id and edge.target == timer.node_id:
                self.disconnect(edge.edge_id)

        order = max((int(node.data.get("order", -1)) for node in conditions), default=-1) + 1
        condition = self.add_node(
            "condition", rule_index=rule_index,
            position=(BLUEPRINT_COLUMN_X["condition"], trigger.position[1] + order * BLUEPRINT_ROW_STEP),
            order=order, state_index=state_index, operator=operator, value=value,
        )
        self.connect(previous.node_id, condition)
        self.connect(condition, timer.node_id)
        new_row_count = self._lane_row_count((*lane_nodes, self.nodes[condition]))
        self._shift_later_lanes(rule_index, (new_row_count - old_row_count) * BLUEPRINT_ROW_STEP)
        return condition

    def remove_node(self, node_id: str) -> None:
        node = self._node(node_id)
        if node.kind not in {"condition", "target"}:
            raise GraphValidationError("only condition and target nodes can be removed individually")
        rule_index = int(node.data["rule_index"])
        lane_nodes = [item for item in self.nodes.values() if item.data["rule_index"] == rule_index]
        old_row_count = self._lane_row_count(lane_nodes)
        incoming = [edge for edge in self.edges.values() if edge.target == node_id]
        outgoing = [edge for edge in self.edges.values() if edge.source == node_id]
        for edge in (*incoming, *outgoing):
            self.disconnect(edge.edge_id)
        del self.nodes[node_id]

        if node.kind == "condition":
            for source in incoming:
                for target in outgoing:
                    if not any(edge.source == source.source and edge.target == target.target for edge in self.edges.values()):
                        self.connect(source.source, target.target)

        remaining = [item for item in lane_nodes if item.node_id != node_id]
        trigger = next((item for item in remaining if item.kind == "trigger"), None)
        if trigger is not None:
            for kind in ("condition", "target"):
                ordered = sorted(
                    (item for item in remaining if item.kind == kind),
                    key=lambda item: int(item.data.get("order", 0)),
                )
                for order, item in enumerate(ordered):
                    item.data["order"] = order
                    item.position = (BLUEPRINT_COLUMN_X[kind], trigger.position[1] + order * BLUEPRINT_ROW_STEP)
        new_row_count = self._lane_row_count(remaining)
        self._shift_later_lanes(rule_index, (new_row_count - old_row_count) * BLUEPRINT_ROW_STEP)

    def remove_rule(self, rule_index: int) -> None:
        lane_nodes = [node for node in self.nodes.values() if node.data["rule_index"] == rule_index]
        if not lane_nodes:
            raise GraphValidationError(f"unknown rule lane: {rule_index}")
        row_count = self._lane_row_count(lane_nodes)
        lane_ids = {node.node_id for node in lane_nodes}
        for edge_id, edge in tuple(self.edges.items()):
            if edge.source in lane_ids or edge.target in lane_ids:
                self.disconnect(edge_id)
        for node_id in lane_ids:
            del self.nodes[node_id]
        lane_height = row_count * BLUEPRINT_ROW_STEP + BLUEPRINT_LANE_GAP
        for node in self.nodes.values():
            if int(node.data["rule_index"]) > rule_index:
                node.data["rule_index"] = int(node.data["rule_index"]) - 1
                node.position = (node.position[0], node.position[1] - lane_height)

    def compile(self) -> tuple[InputRule, ...]:
        rules = []
        rule_indexes = sorted({int(node.data["rule_index"]) for node in self.nodes.values()})
        for rule_index in rule_indexes:
            rules.append(self._compile_rule(rule_index))
        return tuple(rules)

    def to_dict(self) -> dict[str, object]:
        """Serialize graph state to a JSON-safe mapping."""
        return {
            "nodes": [
                {
                    "node_id": node.node_id,
                    "kind": node.kind,
                    "position": list(node.position),
                    "data": dict(node.data),
                }
                for node in self.nodes.values()
            ],
            "edges": [
                {
                    "edge_id": edge.edge_id,
                    "source": edge.source,
                    "target": edge.target,
                    "source_port": edge.source_port,
                    "target_port": edge.target_port,
                    "curved": edge.curved,
                }
                for edge in self.edges.values()
            ],
            "available_keys": list(self.available_keys),
            "_next_node": self._next_node,
            "_next_edge": self._next_edge,
        }

    @classmethod
    def from_dict(cls, data: Mapping[str, object]) -> "BlueprintGraph":
        """Restore a graph mapping previously produced by :meth:`to_dict`."""
        if not isinstance(data, Mapping):
            raise GraphValidationError("blueprint graph data must be an object")

        available_keys = data.get("available_keys", ())
        if isinstance(available_keys, (str, bytes)) or not isinstance(available_keys, Sequence):
            raise GraphValidationError("blueprint available_keys must be an array")
        if any(not isinstance(key, str) for key in available_keys):
            raise GraphValidationError("blueprint available keys must be strings")

        raw_nodes = data.get("nodes", ())
        raw_edges = data.get("edges", ())
        if isinstance(raw_nodes, (str, bytes)) or not isinstance(raw_nodes, Sequence):
            raise GraphValidationError("blueprint nodes must be an array")
        if isinstance(raw_edges, (str, bytes)) or not isinstance(raw_edges, Sequence):
            raise GraphValidationError("blueprint edges must be an array")

        graph = cls(available_keys=tuple(available_keys))
        for value in raw_nodes:
            if not isinstance(value, Mapping):
                raise GraphValidationError("each blueprint node must be an object")
            node_id = value.get("node_id")
            kind = value.get("kind")
            if not isinstance(node_id, str) or not node_id:
                raise GraphValidationError("each blueprint node needs a string node_id")
            if node_id in graph.nodes:
                raise GraphValidationError(f"duplicate blueprint node: {node_id}")
            if kind not in {"trigger", "condition", "timer", "action", "target"}:
                raise GraphValidationError(f"unsupported node kind: {kind}")
            position = value.get("position", [0.0, 0.0])
            if isinstance(position, (str, bytes)) or not isinstance(position, Sequence) or len(position) != 2:
                raise GraphValidationError(f"node {node_id} position must contain x and y")
            node_data = value.get("data", {})
            if not isinstance(node_data, Mapping):
                raise GraphValidationError(f"node {node_id} data must be an object")
            node = GraphNode(
                node_id=node_id,
                kind=kind,
                position=(float(position[0]), float(position[1])),
                data=dict(node_data),
            )
            graph.nodes[node.node_id] = node

        for value in raw_edges:
            if not isinstance(value, Mapping):
                raise GraphValidationError("each blueprint edge must be an object")
            edge_id = value.get("edge_id")
            source = value.get("source")
            target = value.get("target")
            if not isinstance(edge_id, str) or not edge_id:
                raise GraphValidationError("each blueprint edge needs a string edge_id")
            if edge_id in graph.edges:
                raise GraphValidationError(f"duplicate blueprint edge: {edge_id}")
            if not isinstance(source, str) or source not in graph.nodes:
                raise GraphValidationError(f"edge {edge_id} references an unknown source node")
            if not isinstance(target, str) or target not in graph.nodes:
                raise GraphValidationError(f"edge {edge_id} references an unknown target node")
            edge = GraphEdge(
                edge_id=edge_id,
                source=source,
                target=target,
                source_port=value.get("source_port", "out"),
                target_port=value.get("target_port", "in"),
                curved=value.get("curved", True),
            )
            graph.edges[edge.edge_id] = edge

        graph._next_node = cls._restored_counter(data.get("_next_node"), graph.nodes, "node")
        graph._next_edge = cls._restored_counter(data.get("_next_edge"), graph.edges, "edge")
        return graph

    @staticmethod
    def _restored_counter(raw_value, records, prefix: str) -> int:
        try:
            requested = 0 if raw_value is None else int(raw_value)
        except (TypeError, ValueError) as exc:
            raise GraphValidationError(f"blueprint {prefix} counter must be an integer") from exc
        if requested < 0:
            raise GraphValidationError(f"blueprint {prefix} counter must not be negative")
        generated_prefix = f"{prefix}-"
        highest = -1
        for record_id in records:
            if not record_id.startswith(generated_prefix):
                continue
            suffix = record_id[len(generated_prefix):]
            if suffix.isdigit():
                highest = max(highest, int(suffix))
        return max(requested, highest + 1)

    def snapshot(self):
        return (
            tuple((node.node_id, node.kind, node.position, tuple(sorted(node.data.items()))) for node in self.nodes.values()),
            tuple(self.edges.values()),
        )

    def node_ports(self, node_id: str):
        node = self._node(node_id)
        ports = {"in": node.kind != "trigger", "out": node.kind != "target"}
        return tuple(name for name, enabled in ports.items() if enabled)

    def _add_rule(self, rule_index: int, rule: InputRule, lane_y: float) -> float:
        trigger = self.add_node(
            "trigger", rule_index=rule_index,
            position=(BLUEPRINT_COLUMN_X["trigger"], lane_y),
        )
        previous = trigger
        for condition_index, condition in enumerate(rule.conditions):
            node = self.add_node(
                "condition", rule_index=rule_index,
                position=(BLUEPRINT_COLUMN_X["condition"], lane_y + condition_index * BLUEPRINT_ROW_STEP),
                order=condition_index, state_index=condition.state_index,
                operator=condition.operator, value=condition.value,
            )
            self.connect(previous, node)
            previous = node
        timer = self.add_node(
            "timer", rule_index=rule_index, position=(BLUEPRINT_COLUMN_X["timer"], lane_y),
            minimum_interval_seconds=rule.minimum_interval_seconds,
            refresh_interval_seconds=rule.refresh_interval_seconds,
        )
        action = self.add_node("action", rule_index=rule_index, position=(BLUEPRINT_COLUMN_X["action"], lane_y))
        self.connect(previous, timer)
        self.connect(timer, action)
        for target_index, key in enumerate(rule.keys):
            target = self.add_node(
                "target", rule_index=rule_index,
                position=(BLUEPRINT_COLUMN_X["target"], lane_y + target_index * BLUEPRINT_ROW_STEP),
                order=target_index, key=key,
            )
            self.connect(action, target)
        row_count = max(1, len(rule.conditions), len(rule.keys))
        return lane_y + row_count * BLUEPRINT_ROW_STEP + BLUEPRINT_LANE_GAP

    def _compile_rule(self, rule_index: int) -> InputRule:
        nodes = [node for node in self.nodes.values() if node.data["rule_index"] == rule_index]
        by_kind = {kind: [node for node in nodes if node.kind == kind] for kind in ("trigger", "condition", "timer", "action", "target")}
        if len(by_kind["trigger"]) != 1 or len(by_kind["timer"]) != 1 or len(by_kind["action"]) != 1:
            raise GraphValidationError("each rule needs one trigger, timer, and action node")
        if not by_kind["target"]:
            raise GraphValidationError("each rule needs at least one key target")
        action_id = by_kind["action"][0].node_id
        connected_targets = {edge.target for edge in self.edges.values() if edge.source == action_id}
        if not {node.node_id for node in by_kind["target"]}.issubset(connected_targets):
            raise GraphValidationError("every key target must connect from the action node")
        self._validate_connected(nodes, by_kind["trigger"][0].node_id)
        timer = by_kind["timer"][0]
        timer_data = timer.data
        conditions = tuple(
            InputCondition(node.data["state_index"], node.data["operator"], node.data["value"])
            for node in sorted(by_kind["condition"], key=lambda item: int(item.data.get("order", 0)))
        )
        keys = tuple(node.data.get("key", "") for node in sorted(by_kind["target"], key=lambda item: int(item.data.get("order", 0))))
        if any(key not in self.available_keys for key in keys):
            raise GraphValidationError("target key is not configured in the current keymap")
        refresh = timer_data.get("refresh_interval_seconds")
        return InputRule(
            keys=keys,
            conditions=conditions,
            minimum_interval_seconds=timer_data.get("minimum_interval_seconds", 0.0),
            refresh_interval_seconds=refresh,
        )

    def _validate_connected(self, nodes, root: str) -> None:
        reachable = {root}
        changed = True
        while changed:
            changed = False
            for edge in self.edges.values():
                if edge.source in reachable and edge.target not in reachable:
                    reachable.add(edge.target)
                    changed = True
        expected = {node.node_id for node in nodes}
        if reachable != expected:
            raise GraphValidationError("every node must be connected from the rule trigger")

    def _reachable(self, start: str, target: str) -> bool:
        pending = [start]
        visited = set()
        while pending:
            current = pending.pop()
            if current == target:
                return True
            if current in visited:
                continue
            visited.add(current)
            pending.extend(edge.target for edge in self.edges.values() if edge.source == current)
        return False

    def _node(self, node_id: str) -> GraphNode:
        try:
            return self.nodes[node_id]
        except KeyError as exc:
            raise GraphValidationError(f"unknown node: {node_id}") from exc

    def _shift_later_lanes(self, rule_index: int, offset: float) -> None:
        if not offset:
            return
        for node in self.nodes.values():
            if int(node.data["rule_index"]) > rule_index:
                node.position = (node.position[0], node.position[1] + offset)

    @staticmethod
    def _lane_row_count(nodes) -> int:
        conditions = sum(node.kind == "condition" for node in nodes)
        targets = sum(node.kind == "target" for node in nodes)
        return max(1, conditions, targets)
