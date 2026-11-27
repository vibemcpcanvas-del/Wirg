"""Structured Korean controls and a Blueprint canvas for consumer input rules."""

import threading


class BlueprintCanvas:
    NODE_WIDTH = 110
    NODE_HEIGHT = 50
    GRID_SIZE = 24
    HEADER_COLORS = {
        "trigger": "#2a9d8f",
        "condition": "#d97706",
        "timer": "#6366f1",
        "action": "#2563eb",
        "target": "#e11d48",
    }

    def __init__(self, canvas, graph, *, on_change=lambda: None, on_error=lambda _exc: None,
                 on_select=lambda _node_id: None):
        self.canvas = canvas
        self.graph = graph
        self.on_change = on_change
        self.on_error = on_error
        self.on_select = on_select
        self.selected_node = None
        self.selected_edge = None
        self.preview_nodes = set()
        self._pending_source = None
        self.hover_port = None
        self._preview_point = None
        self._drag_node = None
        self._drag_offset = (0.0, 0.0)
        for sequence, callback in (
            ("<Button-1>", self._press),
            ("<B1-Motion>", self._motion),
            ("<ButtonRelease-1>", self._release),
        ):
            if hasattr(canvas, "bind"):
                canvas.bind(sequence, callback)

    def render(self):
        self.canvas.delete("all")
        max_x, max_y = self._content_size()
        self._draw_grid(max_x, max_y)
        for edge in self.graph.edges.values():
            points = self._edge_points(edge)
            selected = edge.edge_id == self.selected_edge
            self.canvas.create_line(
                *points, smooth=True, splinesteps=12,
                fill="#e11d48" if selected else "#4f7cac",
                width=3 if selected else 2,
                tags=("wire", edge.edge_id),
            )
        if self._pending_source is not None and self._preview_point is not None:
            source = self.graph.nodes[self._pending_source[0]]
            x1, y1 = self._port_position(source, "out")
            self.canvas.create_line(
                x1, y1, self._preview_point[0], self._preview_point[1],
                dash=(5, 3), fill="#f4a261", width=2, tags=("preview",),
            )
        for node in self.graph.nodes.values():
            x, y = node.position
            fill = "#dceeff" if node.node_id == self.selected_node else "#f4f7fb"
            is_preview = node.node_id in self.preview_nodes
            node_tags = ("node", node.node_id, "preview") if is_preview else ("node", node.node_id)
            self.canvas.create_rectangle(
                x, y, x + self.NODE_WIDTH, y + self.NODE_HEIGHT,
                fill=fill, outline="#7c3aed" if is_preview else "#4f7cac",
                width=2, dash=(5, 3) if is_preview else (), tags=node_tags,
            )
            self.canvas.create_rectangle(
                x, y, x + self.NODE_WIDTH, y + 6,
                fill=self.HEADER_COLORS[node.kind], outline="", tags=("node", node.node_id),
            )
            self.canvas.create_text(
                x + self.NODE_WIDTH / 2, y + self.NODE_HEIGHT / 2,
                text=self._label(node), anchor="center", justify="center",
                fill="#1b263b", tags=("node", node.node_id),
            )
            for port in self.graph.node_ports(node.node_id):
                px, py = self._port_position(node, port)
                self.canvas.create_oval(
                    px - 5, py - 5, px + 5, py + 5,
                    fill="#f4a261" if (node.node_id, port) == self.hover_port else ("#2a9d8f" if port == "out" else "#e76f51"),
                    outline="", tags=("port", node.node_id, port),
                )
        self._configure_scrollregion(max_x, max_y)

    def port_at(self, x, y):
        for node in self.graph.nodes.values():
            for port in self.graph.node_ports(node.node_id):
                px, py = self._port_position(node, port)
                if (x - px) ** 2 + (y - py) ** 2 <= 100:
                    return node.node_id, port
        return None

    def node_at(self, x, y):
        for node in self.graph.nodes.values():
            nx, ny = node.position
            if nx <= x <= nx + self.NODE_WIDTH and ny <= y <= ny + self.NODE_HEIGHT:
                return node.node_id
        return None

    def edge_at(self, x, y):
        for edge in self.graph.edges.values():
            points = self._edge_points(edge)
            for left, right in zip(zip(points[0::2], points[1::2]), zip(points[2::2], points[3::2])):
                if self._distance_to_segment(x, y, left[0], left[1], right[0], right[1]) <= 8:
                    return edge.edge_id
        return None

    def move_node(self, node_id, x, y):
        self.graph.move_node(node_id, x, y)
        self.render()
        self.on_change()

    def connect_ports(self, source, target):
        try:
            edge_id = self.graph.connect(source[0], target[0], source_port=source[1], target_port=target[1])
        except ValueError as exc:
            self.on_error(exc)
            return None
        self.selected_edge = edge_id
        self.selected_node = None
        self.on_select(None)
        self.render()
        self.on_change()
        return edge_id

    def disconnect_selected(self):
        if self.selected_edge is None:
            return False
        self.graph.disconnect(self.selected_edge)
        self.selected_edge = None
        self.selected_node = None
        self.on_select(None)
        self.render()
        self.on_change()
        return True

    def edit_node(self, node_id, **data):
        node = self.graph.nodes[node_id]
        node.data.update(data)
        self.selected_node = node_id
        self.render()
        self.on_change()

    def select_node(self, node_id):
        if node_id not in self.graph.nodes:
            raise KeyError(node_id)
        self.selected_node = node_id
        self.selected_edge = None
        self.on_select(node_id)
        self.render()

    def _press(self, event):
        port = self.port_at(event.x, event.y)
        if port is not None:
            if port[1] == "out":
                self._pending_source = port
            elif self._pending_source is not None:
                self.connect_ports(self._pending_source, port)
                self._pending_source = None
                self._preview_point = None
            return
        edge_id = self.edge_at(event.x, event.y)
        if edge_id is not None:
            self.selected_edge = edge_id
            self.selected_node = None
            self.on_select(None)
            self.render()
            return
        node_id = self.node_at(event.x, event.y)
        if node_id is not None:
            node = self.graph.nodes[node_id]
            self._drag_node = node_id
            self._drag_offset = (event.x - node.position[0], event.y - node.position[1])
            self.select_node(node_id)

    def _motion(self, event):
        if self._drag_node is not None:
            offset_x, offset_y = self._drag_offset
            self.graph.move_node(self._drag_node, event.x - offset_x, event.y - offset_y)
            self.render()
        elif self._pending_source is not None:
            self.hover_port = self.port_at(event.x, event.y)
            self._preview_point = (event.x, event.y)
            self.render()

    def _release(self, event):
        if self._drag_node is not None:
            self.on_change()
        self._drag_node = None
        if self._pending_source is not None:
            target = self.port_at(event.x, event.y)
            if target is not None and target[1] == "in":
                self.connect_ports(self._pending_source, target)
            self._pending_source = None
            self.hover_port = None
            self._preview_point = None
            self.render()

    @staticmethod
    def _label(node):
        if node.kind == "condition":
            state = node.data.get("state_index", 0)
            operator = node.data.get("operator", "eq")
            value = node.data.get("value", 0)
            operator_label = {"eq": "=", "ne": "≠", "lt": "<", "lte": "≤", "gt": ">", "gte": "≥"}.get(operator, operator)
            return f"조건\ns{state} {operator_label} {value}"
        if node.kind == "timer":
            minimum = node.data.get("minimum_interval_seconds", 0)
            refresh = node.data.get("refresh_interval_seconds")
            return f"간격\n{minimum}s / {refresh if refresh is not None else '-'}s"
        if node.kind == "target":
            return f"대상\n{node.data.get('key', '')}"
        return {"trigger": "시작\n규칙", "action": "동작\n입력"}[node.kind]

    def _port_position(self, node, port):
        x, y = node.position
        return (x + self.NODE_WIDTH, y + self.NODE_HEIGHT / 2) if port == "out" else (x, y + self.NODE_HEIGHT / 2)

    def _edge_points(self, edge):
        source = self.graph.nodes[edge.source]
        target = self.graph.nodes[edge.target]
        x1, y1 = self._port_position(source, "out")
        x2, y2 = self._port_position(target, "in")
        mid_x = (x1 + x2) / 2
        return (x1, y1, mid_x, y1, mid_x, y2, x2, y2)

    def _content_size(self):
        if not self.graph.nodes:
            return 720, 280
        max_x = max(node.position[0] for node in self.graph.nodes.values()) + self.NODE_WIDTH + 24
        max_y = max(node.position[1] for node in self.graph.nodes.values()) + self.NODE_HEIGHT + 24
        return max(720, max_x), max(280, max_y)

    def _draw_grid(self, max_x, max_y):
        for x in range(0, int(max_x) + self.GRID_SIZE, self.GRID_SIZE):
            self.canvas.create_line(x, 0, x, max_y, fill="#eef2f8", width=1, tags=("grid",))
        for y in range(0, int(max_y) + self.GRID_SIZE, self.GRID_SIZE):
            self.canvas.create_line(0, y, max_x, y, fill="#eef2f8", width=1, tags=("grid",))

    def _configure_scrollregion(self, max_x, max_y):
        configure = getattr(self.canvas, "configure", None)
        if callable(configure):
            configure(scrollregion=(0, 0, max_x, max_y))

    @staticmethod
    def _distance_to_segment(px, py, x1, y1, x2, y2):
        dx, dy = x2 - x1, y2 - y1
        if dx == dy == 0:
            return ((px - x1) ** 2 + (py - y1) ** 2) ** 0.5
        ratio = max(0.0, min(1.0, ((px - x1) * dx + (py - y1) * dy) / (dx * dx + dy * dy)))
        near_x, near_y = x1 + ratio * dx, y1 + ratio * dy
        return ((px - near_x) ** 2 + (py - near_y) ** 2) ** 0.5


def build_customizer_panel(parent, studio, *, on_change=lambda: None, on_target=lambda *_: None,
                           on_validation=lambda *_: None, window_title_provider=lambda: (),
                           project_store=None, workspace=None):
    import tkinter as tk
    from tkinter import ttk
    from .config import KeymapConfig, STATE_DIM, supported_key_names
    from .consumer_graph import BLUEPRINT_LANE_GAP, BLUEPRINT_START_Y, BlueprintGraph, GraphValidationError
    from .keymap_customizer import KeymapCustomizerSession
    from .llm_chat import (
        DEFAULT_MODEL, BlueprintChatEngine, ChatMessage, _execute_commands, load_api_key,
    )

    panel = ttk.LabelFrame(parent, text="유저 커스텀 설정", padding=10)
    panel.pack(fill="both", expand=True, pady=(4, 0))
    for column in range(6):
        panel.columnconfigure(column, weight=1 if column in (1, 3, 5) else 0)

    current_project = None
    current_chat_history = []
    chat_engines = {}
    if project_store is not None:
        projects = project_store.list_projects()
        if projects:
            active_project_id = project_store.active_project_id() if hasattr(project_store, "active_project_id") else None
            current_project = next(
                (item for item in projects if item.meta.project_id == active_project_id),
                projects[0],
            )
        else:
            current_project = project_store.create_project("기본 프로젝트")
            current_project.keymap_data = studio.keymap.to_mapping()
            current_project.graph_data = studio.graph.to_dict()
            save_project = getattr(project_store, "save_project", None)
            if callable(save_project):
                save_project(current_project)
        set_active = getattr(project_store, "set_active", None)
        if callable(set_active):
            set_active(current_project.meta.project_id)
        if current_project.keymap_data:
            selected_keymap = KeymapConfig.from_mapping(current_project.keymap_data)
            studio.session = KeymapCustomizerSession(selected_keymap)
            studio.bridge.keymap = selected_keymap
        if current_project.graph_data:
            studio.graph = BlueprintGraph.from_dict(current_project.graph_data)
        else:
            studio.graph = BlueprintGraph.from_keymap(studio.keymap)
        studio.graph.available_keys = tuple(dict.fromkeys((
            *studio.keymap.action_keys.values(), *studio.keymap.noise_keys,
        )))
        current_chat_history = list(current_project.chat_history)

    def label(owner, text, row, column, *, sticky="e"):
        item = ttk.Label(owner, text=text)
        item.grid(row=row, column=column, sticky=sticky, padx=(4, 2), pady=3)
        return item

    def combo(owner, variable, choices, row, column, width=14, state="readonly"):
        item = ttk.Combobox(owner, textvariable=variable, values=choices, state=state, width=width)
        item.grid(row=row, column=column, sticky="ew", padx=(2, 6), pady=3)
        return item

    def show_validation():
        on_validation(*studio._validation)

    fields = tuple(row["field"] for row in studio.rows)
    selected_field = tk.StringVar(value=fields[0])
    binding_key = tk.StringVar(value=studio.rows[0]["key"])
    label(panel, "동작", 0, 0)
    combo(panel, selected_field, fields, 0, 1)
    label(panel, "단축키", 0, 2)
    combo(panel, binding_key, supported_key_names(), 0, 3, 12)
    ttk.Button(panel, text="적용", command=lambda: apply_binding()).grid(row=0, column=4, sticky="w", padx=4)

    target_mode = tk.StringVar(value="가상 샌드박스")
    target_title = tk.StringVar(value="")
    confirmed = tk.BooleanVar(value=False)
    label(panel, "실행 대상", 1, 0)
    mode = combo(panel, target_mode, ("가상 샌드박스", "Windows 창"), 1, 1, 16)
    label(panel, "대상 창", 1, 2)
    title_box = combo(panel, target_title, (), 1, 3, 22)
    ttk.Checkbutton(panel, text="Windows 실행 확인", variable=confirmed, command=lambda: update_target()).grid(
        row=1, column=4, columnspan=2, sticky="w", padx=4,
    )

    keys = tuple(dict.fromkeys((*studio.keymap.action_keys.values(), *studio.keymap.noise_keys)))
    intervals = ("0", "0.1", "0.25", "0.5", "1", "2", "5", "10", "30", "60")
    refreshes = ("사용 안 함", "0.5", "1", "2", "5", "10", "30", "60")
    states = tuple(str(index) for index in range(STATE_DIM))
    operators = {"같음": "eq", "다름": "ne", "미만": "lt", "이하": "lte", "초과": "gt", "이상": "gte"}
    operator_labels = {value: label for label, value in operators.items()}
    values = ("-1", "-0.5", "0", "0.1", "0.25", "0.5", "1", "2", "5", "10")
    selected_label = tk.StringVar(value="선택 노드: 없음")
    key = tk.StringVar(value=keys[0] if keys else "")
    minimum = tk.StringVar(value="0")
    refresh = tk.StringVar(value="사용 안 함")
    state = tk.StringVar(value="0")
    operator = tk.StringVar(value="같음")
    value = tk.StringVar(value="0")
    inspector = ttk.LabelFrame(panel, text="고급 옵션", padding=4)
    inspector.grid(row=3, column=0, columnspan=6, sticky="ew", padx=4, pady=(4, 2))
    hide_inspector = getattr(inspector, "grid_remove", None)
    if callable(hide_inspector):
        hide_inspector()
    for column in range(7):
        inspector.columnconfigure(column, weight=1 if column else 0)
    ttk.Label(inspector, textvariable=selected_label).grid(row=0, column=0, rowspan=2, sticky="w", padx=4, pady=3)
    label(inspector, "규칙 키", 0, 1)
    key_box = combo(inspector, key, keys, 0, 2, 10, "disabled")
    label(inspector, "최소 간격(초)", 0, 3)
    minimum_box = combo(inspector, minimum, intervals, 0, 4, 8, "disabled")
    label(inspector, "갱신 간격(초)", 0, 5)
    refresh_box = combo(inspector, refresh, refreshes, 0, 6, 9, "disabled")
    label(inspector, "상태 인덱스", 1, 1)
    state_box = combo(inspector, state, states, 1, 2, 6, "disabled")
    label(inspector, "비교", 1, 3)
    operator_box = combo(inspector, operator, tuple(operators), 1, 4, 7, "disabled")
    label(inspector, "기준값", 1, 5)
    value_box = combo(inspector, value, values, 1, 6, 8, "disabled")
    inspector_boxes = (key_box, minimum_box, refresh_box, state_box, operator_box, value_box)
    blueprint = None
    active_rule = min((int(node.data["rule_index"]) for node in studio.graph.nodes.values()), default=None)
    syncing = [False]

    def sync_node(node_id):
        nonlocal active_rule
        syncing[0] = True
        try:
            for box in inspector_boxes:
                box.configure(state="disabled")
            if node_id is None or node_id not in studio.graph.nodes:
                selected_label.set("선택 노드: 없음")
                return
            node = studio.graph.nodes[node_id]
            active_rule = int(node.data["rule_index"])
            names = {"trigger": "시작", "condition": "조건", "timer": "간격", "action": "동작", "target": "대상"}
            selected_label.set(f"선택 노드: {names[node.kind]}")
            if node.kind == "target":
                choices = tuple(dict.fromkeys((*studio.keymap.action_keys.values(), *studio.keymap.noise_keys)))
                key_box.configure(values=choices, state="readonly")
                key.set(str(node.data.get("key", "")))
            elif node.kind == "timer":
                min_value = str(node.data.get("minimum_interval_seconds", 0.0))
                refresh_value = node.data.get("refresh_interval_seconds")
                refresh_text = "사용 안 함" if refresh_value is None else str(refresh_value)
                minimum_box.configure(values=tuple(dict.fromkeys((*intervals, min_value))), state="readonly")
                refresh_box.configure(values=tuple(dict.fromkeys((*refreshes, refresh_text))), state="readonly")
                minimum.set(min_value)
                refresh.set(refresh_text)
            elif node.kind == "condition":
                condition_number = str(node.data.get("value", 0))
                state_box.configure(state="readonly")
                operator_box.configure(state="readonly")
                value_box.configure(values=tuple(dict.fromkeys((*values, condition_number))), state="readonly")
                state.set(str(node.data.get("state_index", 0)))
                operator.set(operator_labels.get(node.data.get("operator", "eq"), "같음"))
                value.set(condition_number)
        finally:
            syncing[0] = False

    def selected_node(node_id):
        sync_node(node_id)

    split = ttk.Frame(panel)
    split.grid(row=4, column=0, columnspan=6, sticky="nsew", padx=4, pady=(2, 4))
    if hasattr(split, "columnconfigure"):
        split.columnconfigure(0, weight=3)
        split.columnconfigure(1, weight=2)
    if hasattr(split, "rowconfigure"):
        split.rowconfigure(0, weight=1)
    paned_type = getattr(ttk, "PanedWindow", getattr(ttk, "Panedwindow", None))
    paned = paned_type(split, orient="horizontal") if paned_type is not None else None
    if paned is not None:
        paned.grid(row=0, column=0, sticky="nsew")
        left_pane = ttk.Frame(paned)
        right_pane = ttk.Frame(paned)
        paned.add(left_pane, weight=3)
        paned.add(right_pane, weight=2)
    else:
        left_pane = ttk.Frame(split)
        right_pane = ttk.Frame(split)
        left_pane.grid(row=0, column=0, sticky="nsew")
        right_pane.grid(row=0, column=1, sticky="nsew")
    canvas = None
    canvas_type = getattr(tk, "Canvas", None)
    if canvas_type is not None:
        section = ttk.LabelFrame(left_pane, text="Blueprint 캔버스", padding=4)
        section.pack(fill="both", expand=True)
        frame = ttk.Frame(section)
        frame.pack(fill="both", expand=True)
        if hasattr(frame, "columnconfigure"):
            frame.columnconfigure(0, weight=1)
        if hasattr(frame, "rowconfigure"):
            frame.rowconfigure(0, weight=1)
        scrollbar_type = getattr(ttk, "Scrollbar", None)
        horizontal = vertical = None
        if scrollbar_type is not None:
            horizontal = scrollbar_type(frame, orient="horizontal")
            vertical = scrollbar_type(frame, orient="vertical")
        options = {"width": 720, "height": 265, "background": "#f8fafd", "highlightthickness": 1}
        if horizontal is not None:
            options["xscrollcommand"] = horizontal.set
        if vertical is not None:
            options["yscrollcommand"] = vertical.set
        canvas = canvas_type(frame, **options)
        canvas.grid(row=0, column=0, sticky="nsew")
        if horizontal is not None:
            horizontal.configure(command=getattr(canvas, "xview", lambda *_args: None))
            horizontal.grid(row=1, column=0, sticky="ew")
        if vertical is not None:
            vertical.configure(command=getattr(canvas, "yview", lambda *_args: None))
            vertical.grid(row=0, column=1, sticky="ns")
    else:
        ttk.Label(left_pane, text="Blueprint 캔버스를 사용할 수 없습니다.").pack(anchor="w", padx=4, pady=6)
    chat_panel = ttk.LabelFrame(right_pane, text="Blueprint Chat", padding=6)
    chat_panel.pack(fill="both", expand=True)
    if hasattr(chat_panel, "columnconfigure"):
        chat_panel.columnconfigure(0, weight=1)
    if hasattr(chat_panel, "rowconfigure"):
        chat_panel.rowconfigure(0, weight=1)
    text_type = getattr(tk, "Text", None)
    chat_log = text_type(chat_panel, state="disabled", wrap="word", height=14) if text_type else ttk.Label(chat_panel, text="", anchor="nw")
    chat_log.grid(row=0, column=0, columnspan=3, sticky="nsew", pady=(0, 5))
    attachment_var = tk.StringVar(value="")
    ttk.Label(chat_panel, textvariable=attachment_var, anchor="w").grid(row=1, column=0, columnspan=3, sticky="ew")
    pending_attachments = []
    input_var = tk.StringVar(value="")
    entry_type = getattr(ttk, "Entry", None)
    input_entry = entry_type(chat_panel, textvariable=input_var) if entry_type else ttk.Label(chat_panel, textvariable=input_var, anchor="w")
    input_entry.grid(row=2, column=0, columnspan=3, sticky="ew", pady=3)
    attach_btn = ttk.Button(chat_panel, text="파일 추가")
    send_btn = ttk.Button(chat_panel, text="전송")
    approve_btn = ttk.Button(chat_panel, text="승인", state="disabled")
    cancel_btn = ttk.Button(chat_panel, text="취소", state="disabled")
    attach_btn.grid(row=3, column=0, sticky="ew", padx=(0, 2))
    send_btn.grid(row=3, column=1, sticky="ew", padx=2)
    approve_btn.grid(row=3, column=2, sticky="ew", padx=2)
    cancel_btn.grid(row=3, column=3, sticky="ew", padx=(2, 0))
    api_key_var = tk.StringVar(value=load_api_key(workspace))
    model_var = tk.StringVar(value=DEFAULT_MODEL)
    key_entry = entry_type(chat_panel, textvariable=api_key_var, show="*") if entry_type else ttk.Label(chat_panel, textvariable=api_key_var, anchor="w")
    key_entry.grid(row=4, column=0, columnspan=2, sticky="ew", pady=(5, 0))
    ttk.Label(chat_panel, text="모델").grid(row=4, column=2, sticky="e", padx=2, pady=(5, 0))
    model_box = ttk.Combobox(
        chat_panel, textvariable=model_var,
        values=("gpt-6-luna", "gemini-3-8-flash", "deepseek-v4-1-flash-1017"),
        state="readonly", width=20,
    )
    model_box.grid(row=4, column=3, sticky="ew", pady=(5, 0))
    preview_graph = None
    graph_before = None
    chat_busy = [False]
    ui_callbacks = []
    callback_lock = threading.Lock()
    root = getattr(panel, "winfo_toplevel", lambda: None)()
    if root is None:
        root = getattr(parent, "winfo_toplevel", lambda: None)()

    def drain_ui_callbacks():
        with callback_lock:
            callbacks = tuple(ui_callbacks)
            ui_callbacks.clear()
        for callback in callbacks:
            callback()
        if root is not None and hasattr(root, "after"):
            root.after(50, drain_ui_callbacks)

    if root is not None and hasattr(root, "after"):
        root.after(50, drain_ui_callbacks)
    if hasattr(panel, "rowconfigure"):
        panel.rowconfigure(4, weight=1)

    def graph_error(exc):
        studio._set_validation(str(exc), "error")
        show_validation()

    if canvas is not None:
        blueprint = BlueprintCanvas(
            canvas, studio.graph, on_change=lambda: save_current_project(),
            on_error=graph_error, on_select=selected_node,
        )
        blueprint.render()

    def select_rule(rule_index):
        nonlocal active_rule
        active_rule = rule_index
        if blueprint is None:
            return
        nodes = [node for node in studio.graph.nodes.values() if int(node.data["rule_index"]) == rule_index]
        choice = next((node for node in nodes if node.kind == "target"), None) or next(iter(nodes), None)
        if choice:
            blueprint.select_node(choice.node_id)
        else:
            blueprint.selected_node = None
            sync_node(None)
            blueprint.render()

    def render_blueprint():
        if blueprint is None:
            return
        selected = blueprint.selected_node
        blueprint.graph = studio.graph
        if selected in studio.graph.nodes:
            blueprint.render()
            sync_node(selected)
            return
        indexes = [int(node.data["rule_index"]) for node in studio.graph.nodes.values()]
        if indexes:
            select_rule(active_rule if active_rule in indexes else min(indexes))
        else:
            blueprint.selected_node = None
            sync_node(None)
            blueprint.render()

    def save_current_project():
        if project_store is None or current_project is None:
            return
        current_project.keymap_data = studio.keymap.to_mapping()
        current_project.graph_data = studio.graph.to_dict()
        current_project.chat_history = list(current_chat_history)
        save_project = getattr(project_store, "save_project", None)
        if callable(save_project):
            save_project(current_project)

    def append_chat_widget(role, content):
        line = f"{'You' if role == 'user' else 'Blueprint'}: {content}\n\n"
        if hasattr(chat_log, "insert"):
            chat_log.configure(state="normal")
            chat_log.insert("end", line)
            if hasattr(chat_log, "see"):
                chat_log.see("end")
            chat_log.configure(state="disabled")
        else:
            old_text = str(chat_log.cget("text")) if hasattr(chat_log, "cget") else ""
            chat_log.configure(text=old_text + line)

    def render_chat_history():
        if hasattr(chat_log, "delete") and hasattr(chat_log, "insert"):
            chat_log.configure(state="normal")
            chat_log.delete("1.0", "end")
            for entry in current_chat_history:
                role = entry.get("role", "assistant")
                content = entry.get("content", "")
                chat_log.insert("end", f"{'You' if role == 'user' else 'Blueprint'}: {content}\n\n")
            chat_log.configure(state="disabled")

    def append_chat(role, content, *, preview=False):
        current_chat_history.append({"role": role, "content": str(content), "preview": bool(preview)})
        append_chat_widget(role, str(content))
        try:
            save_current_project()
        except (OSError, TypeError, ValueError, RuntimeError) as exc:
            on_validation(str(exc), "error")

    def persist_change():
        try:
            on_change()
            save_current_project()
            current = tuple(dict.fromkeys((*studio.keymap.action_keys.values(), *studio.keymap.noise_keys)))
            studio.graph.available_keys = current
            key_box.configure(values=current)
            if key.get() not in current:
                syncing[0] = True
                key.set(current[0] if current else "")
                syncing[0] = False
            render_blueprint()
        except (OSError, TypeError, ValueError, RuntimeError) as exc:
            syncing[0] = False
            studio._set_validation(str(exc), "error")

    def apply_binding(*_args):
        if studio.apply_binding(selected_field.get(), binding_key.get()) is not None:
            persist_change()
        show_validation()

    def apply_component_change(*_args):
        if syncing[0] or blueprint is None or blueprint.selected_node not in studio.graph.nodes:
            return
        node = studio.graph.nodes[blueprint.selected_node]
        try:
            if node.kind == "target":
                current = tuple(dict.fromkeys((*studio.keymap.action_keys.values(), *studio.keymap.noise_keys)))
                if key.get() not in current:
                    raise GraphValidationError("target key is not configured in the current keymap")
                blueprint.edit_node(node.node_id, key=key.get())
            elif node.kind == "timer":
                refresh_value = None if refresh.get() == "사용 안 함" else float(refresh.get())
                blueprint.edit_node(node.node_id, minimum_interval_seconds=float(minimum.get()), refresh_interval_seconds=refresh_value)
            elif node.kind == "condition":
                blueprint.edit_node(node.node_id, state_index=int(state.get()), operator=operators[operator.get()], value=float(value.get()))
            else:
                return
            studio._set_validation("선택 노드 속성이 갱신되었습니다.", "success")
        except (KeyError, TypeError, ValueError, GraphValidationError) as exc:
            studio._set_validation(str(exc), "error")
        show_validation()

    for variable in (key, minimum, refresh, state, operator, value):
        variable.trace_add("write", apply_component_change)

    def add_rule_node():
        nonlocal active_rule
        available = tuple(dict.fromkeys((*studio.keymap.action_keys.values(), *studio.keymap.noise_keys)))
        if not available:
            studio._set_validation("사용 가능한 동작 키가 없습니다.", "error")
            show_validation()
            return
        indexes = [int(node.data["rule_index"]) for node in studio.graph.nodes.values()]
        y = max((node.position[1] for node in studio.graph.nodes.values()), default=BLUEPRINT_START_Y - BLUEPRINT_LANE_GAP) + BLUEPRINT_LANE_GAP
        active_rule = max(indexes, default=-1) + 1
        target_id = studio.graph.add_rule_lane(active_rule, available[0], y)
        save_current_project()
        render_blueprint()
        if blueprint is not None:
            blueprint.select_node(target_id)
        studio._set_validation("새 규칙 노드를 추가했습니다.", "success")
        show_validation()

    def add_condition_node():
        if active_rule is None:
            studio._set_validation("조건을 추가할 규칙 노드를 먼저 만드세요.", "error")
            show_validation()
            return
        count = sum(node.kind == "condition" and int(node.data["rule_index"]) == active_rule for node in studio.graph.nodes.values())
        if count >= STATE_DIM:
            studio._set_validation(f"조건은 최대 {STATE_DIM}개까지 추가할 수 있습니다.", "error")
            show_validation()
            return
        try:
            node_id = studio.graph.insert_condition(active_rule)
            save_current_project()
            render_blueprint()
            if blueprint is not None:
                blueprint.select_node(node_id)
            studio._set_validation("조건 노드를 추가했습니다.", "success")
        except GraphValidationError as exc:
            studio._set_validation(str(exc), "error")
        show_validation()

    def disconnect_wire():
        if blueprint is None or not blueprint.disconnect_selected():
            studio._set_validation("연결을 먼저 선택해 주세요.", "error")
            show_validation()

    def delete_node():
        nonlocal active_rule
        if blueprint is None or blueprint.selected_node not in studio.graph.nodes:
            studio._set_validation("삭제할 노드를 선택해 주세요.", "error")
            show_validation()
            return
        node = studio.graph.nodes[blueprint.selected_node]
        rule_index = int(node.data["rule_index"])
        try:
            if node.kind == "trigger":
                studio.graph.remove_rule(rule_index)
                active_rule = min((int(item.data["rule_index"]) for item in studio.graph.nodes.values()), default=None)
            elif node.kind == "condition":
                studio.graph.remove_node(node.node_id)
            elif node.kind == "target":
                targets = [item for item in studio.graph.nodes.values() if item.kind == "target" and int(item.data["rule_index"]) == rule_index]
                if len(targets) < 2:
                    raise GraphValidationError("규칙에는 키 대상 노드가 하나 이상 있어야 합니다.")
                studio.graph.remove_node(node.node_id)
            else:
                raise GraphValidationError("시작, 간격 또는 동작 노드는 개별 삭제할 수 없습니다.")
            save_current_project()
            blueprint.selected_node = None
            render_blueprint()
            indexes = [int(item.data["rule_index"]) for item in studio.graph.nodes.values()]
            if indexes:
                select_rule(active_rule if active_rule in indexes else min(indexes))
            studio._set_validation("선택 노드를 삭제했습니다.", "success")
        except GraphValidationError as exc:
            studio._set_validation(str(exc), "error")
        show_validation()

    def apply_blueprint():
        if studio.apply_blueprint() is not None:
            if blueprint is not None:
                blueprint.preview_nodes.clear()
            persist_change()
            on_validation("💾 저장됨", "info")
        show_validation()

    def set_chat_busy(busy):
        chat_busy[0] = busy
        state = "disabled" if busy else "normal"
        for widget in (attach_btn, send_btn, input_entry):
            widget.configure(state=state)

    def enqueue_ui(callback):
        if root is None:
            callback()
            return
        with callback_lock:
            ui_callbacks.append(callback)

    def apply_preview(response):
        nonlocal graph_before, preview_graph
        graph_before = studio.graph.to_dict()
        preview_graph = BlueprintGraph.from_dict(graph_before)
        preview_graph.available_keys = tuple(dict.fromkeys((
            *studio.keymap.action_keys.values(), *studio.keymap.noise_keys,
        )))
        errors = _execute_commands(preview_graph, response.commands)
        if blueprint is not None:
            blueprint.graph = preview_graph
            blueprint.preview_nodes = set(preview_graph.nodes) - set(studio.graph.nodes)
            blueprint.selected_node = None
            blueprint.render()
            sync_node(None)
        explanation = response.explanation or "Preview the proposed Blueprint changes."
        if errors:
            explanation += "\n\nSome commands could not be applied:\n" + "\n".join(errors)
        append_chat("assistant", explanation, preview=True)
        approve_btn.configure(state="normal")
        cancel_btn.configure(state="normal")

    def approve_preview():
        nonlocal graph_before, preview_graph
        if preview_graph is None:
            return
        studio.graph = preview_graph
        if studio.apply_blueprint() is None:
            if blueprint is not None:
                blueprint.graph = preview_graph
                blueprint.preview_nodes = set(preview_graph.nodes) - set(BlueprintGraph.from_dict(graph_before).nodes)
                blueprint.render()
            show_validation()
            return
        preview_graph = None
        graph_before = None
        if blueprint is not None:
            blueprint.preview_nodes.clear()
        approve_btn.configure(state="disabled")
        cancel_btn.configure(state="disabled")
        persist_change()
        append_chat("assistant", "미리 보기를 승인했습니다.")
        show_validation()

    def cancel_preview(*, record=True):
        nonlocal graph_before, preview_graph
        if graph_before is not None:
            studio.graph = BlueprintGraph.from_dict(graph_before)
        preview_graph = None
        graph_before = None
        if blueprint is not None:
            blueprint.preview_nodes.clear()
        approve_btn.configure(state="disabled")
        cancel_btn.configure(state="disabled")
        render_blueprint()
        if record:
            append_chat("assistant", "미리 보기를 취소했습니다.")

    def attach_files():
        from tkinter import filedialog

        paths = filedialog.askopenfilenames(
            parent=root,
            title="첨부 파일 선택",
            filetypes=(("이미지 및 텍스트 파일", "*.png *.jpg *.jpeg *.gif *.webp *.json *.txt"), ("모든 파일", "*.*")),
        )
        pending_attachments.extend(Path(path) for path in paths)
        attachment_var.set("  ".join(f"[{path.name}]" for path in pending_attachments))

    def send_chat(*_args):
        message = input_var.get().strip()
        attachments = tuple(pending_attachments)
        if (not message and not attachments) or chat_busy[0]:
            return
        project_id = current_project.meta.project_id if current_project is not None else "__workspace__"
        engine = chat_engines.get(project_id)
        if engine is None:
            engine = BlueprintChatEngine(
                api_key=api_key_var.get(),
                model=model_var.get(),
                workspace=workspace,
            )
            engine.restore_history(current_chat_history)
            chat_engines[project_id] = engine
        else:
            engine.api_key = api_key_var.get().strip() or load_api_key(workspace)
            engine.model = model_var.get()
        append_chat("user", message)
        input_var.set("")
        pending_attachments.clear()
        attachment_var.set("")
        set_chat_busy(True)
        graph_snapshot = studio.graph.to_dict()
        available = list(dict.fromkeys((
            *studio.keymap.action_keys.values(), *studio.keymap.noise_keys,
        )))

        def worker():
            try:
                response = engine.send(
                    message,
                    attachments=list(attachments),
                    graph_snapshot=graph_snapshot,
                    available_keys=available,
                )
            except Exception as exc:
                enqueue_ui(lambda error=exc: finish_chat_error(error, attachments))
            else:
                enqueue_ui(lambda result=response: finish_chat_success(result))

        threading.Thread(target=worker, daemon=True).start()

    def finish_chat_error(error, attachments):
        set_chat_busy(False)
        pending_attachments[:0] = attachments
        attachment_var.set("  ".join(f"[{path.name}]" for path in pending_attachments))
        append_chat("assistant", f"오류: {error}")

    def finish_chat_success(response):
        set_chat_busy(False)
        apply_preview(response)

    attach_btn.configure(command=attach_files)
    send_btn.configure(command=send_chat)
    approve_btn.configure(command=approve_preview)
    cancel_btn.configure(command=cancel_preview)
    if hasattr(input_entry, "bind"):
        input_entry.bind("<Return>", send_chat)

    project_tab_widgets = []
    drag_state = {"project_id": None}

    def project_ids():
        return [project.meta.project_id for project in project_store.list_projects()]

    def switch_project(project_id):
        nonlocal current_project, current_chat_history, active_rule
        if project_store is None or chat_busy[0]:
            return
        if current_project is not None and current_project.meta.project_id == project_id:
            return
        if preview_graph is not None:
            cancel_preview(record=False)
        save_current_project()
        loader = getattr(project_store, "load_project", None)
        if callable(loader):
            selected = loader(project_id)
        else:
            selected = next(item for item in project_store.list_projects() if item.meta.project_id == project_id)
        current_project = selected
        selected_keymap = KeymapConfig.from_mapping(selected.keymap_data)
        studio.session = KeymapCustomizerSession(selected_keymap)
        studio.bridge.keymap = selected_keymap
        studio.graph = (
            BlueprintGraph.from_dict(selected.graph_data)
            if selected.graph_data else BlueprintGraph.from_keymap(selected_keymap)
        )
        current_chat_history = list(selected.chat_history)
        set_active = getattr(project_store, "set_active", None)
        if callable(set_active):
            set_active(project_id)
        keys = tuple(dict.fromkeys((*studio.keymap.action_keys.values(), *studio.keymap.noise_keys)))
        studio.graph.available_keys = keys
        key_box.configure(values=keys)
        key.set(studio.rows[0]["key"] if studio.rows else (keys[0] if keys else ""))
        selected_field.set(studio.rows[0]["field"] if studio.rows else "")
        active_rule = min((int(node.data["rule_index"]) for node in studio.graph.nodes.values()), default=None)
        engine = chat_engines.get(project_id)
        if engine is not None:
            engine.restore_history(current_chat_history)
        render_chat_history()
        render_blueprint()
        on_change()
        render_project_tabs()

    def create_project():
        if project_store is None or chat_busy[0]:
            return
        project = project_store.create_project("새 프로젝트")
        switch_project(project.meta.project_id)

    def rename_project(project_id):
        if project_store is None:
            return
        from tkinter import simpledialog

        project = next(item for item in project_store.list_projects() if item.meta.project_id == project_id)
        title = simpledialog.askstring("프로젝트 이름 변경", "프로젝트 이름", initialvalue=project.meta.title, parent=root)
        if title and title.strip():
            project.meta.title = title.strip()
            project_store.save_project(project)
            render_project_tabs()

    def delete_project(project_id):
        if project_store is None:
            return
        projects = project_store.list_projects()
        if len(projects) <= 1:
            from tkinter import messagebox as _mb
            _mb.showinfo("알림", "마지막 프로젝트는 삭제할 수 없습니다.")
            return
        target = next((p for p in projects if p.meta.project_id == project_id), None)
        if target is None:
            return
        from tkinter import messagebox as _mb
        if not _mb.askyesno("삭제 확인", f"'{target.meta.title}' 프로젝트를 삭제하시겠습니까?"):
            return
        project_store.delete_project(project_id)
        remaining = project_store.list_projects()
        nonlocal current_project
        if current_project is not None and current_project.meta.project_id == project_id:
            if remaining:
                switch_project(remaining[0].meta.project_id)
                return  # switch_project calls render_project_tabs
        render_project_tabs()

    def export_project():
        if current_project is None:
            return
        from tkinter import filedialog
        import json as _json
        path = filedialog.asksaveasfilename(
            defaultextension=".json",
            filetypes=[("JSON 파일", "*.json")],
            title="프로젝트 내보내기",
            initialfile=f"{current_project.meta.title}.json",
        )
        if not path:
            return
        data = {
            "meta": {"title": current_project.meta.title, "order": current_project.meta.order},
            "keymap_data": current_project.keymap_data,
            "graph_data": current_project.graph_data,
            "chat_history": current_project.chat_history,
        }
        try:
            Path(path).write_text(_json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
            on_validation(f"내보내기 완료: {Path(path).name}", "info")
        except OSError as exc:
            on_validation(f"내보내기 실패: {exc}", "error")

    def import_project():
        if project_store is None:
            return
        from tkinter import filedialog
        import json as _json
        path = filedialog.askopenfilename(
            filetypes=[("JSON 파일", "*.json")],
            title="프로젝트 불러오기",
        )
        if not path:
            return
        try:
            data = _json.loads(Path(path).read_text(encoding="utf-8"))
            title = str(data.get("meta", {}).get("title", Path(path).stem)) or "불러온 프로젝트"
            project = project_store.create_project(title)
            project.keymap_data = data.get("keymap_data") or project.keymap_data
            project.graph_data = data.get("graph_data") or {}
            project.chat_history = data.get("chat_history") or []
            project_store.save_project(project)
            switch_project(project.meta.project_id)
            on_validation(f"불러오기 완료: {title}", "info")
        except (OSError, ValueError, KeyError, TypeError) as exc:
            on_validation(f"불러오기 실패: {exc}", "error")

    def drop_project_tab(project_id):
        origin = drag_state["project_id"]
        drag_state["project_id"] = None
        if project_store is None or origin is None or origin == project_id:
            return
        ordered_ids = project_ids()
        if origin not in ordered_ids or project_id not in ordered_ids:
            return
        ordered_ids.remove(origin)
        ordered_ids.insert(ordered_ids.index(project_id), origin)
        project_store.reorder(ordered_ids)
        render_project_tabs()

    def render_project_tabs():
        if project_store is None:
            return
        for widget in project_tab_widgets:
            destroy = getattr(widget, "destroy", None)
            if callable(destroy):
                destroy()
        project_tab_widgets.clear()
        style_type = getattr(ttk, "Style", None)
        if style_type is not None:
            try:
                style = style_type(panel)
                style.configure("ActiveProject.TButton", font=("TkDefaultFont", 9, "bold"))
                style.configure("Project.TButton", font=("TkDefaultFont", 9))
                style.configure("DelProject.TButton", font=("TkDefaultFont", 8), padding=0)
            except (AttributeError, TypeError):
                pass
        col = 0
        for project in project_store.list_projects():
            active = current_project is not None and project.meta.project_id == current_project.meta.project_id
            # Each tab = [title button] [× button] in a mini-frame
            pair = ttk.Frame(project_tabs)
            pair.grid(row=0, column=col, sticky="ew", padx=(0, 4))
            tab_btn = ttk.Button(
                pair,
                text=project.meta.title,
                command=lambda selected_id=project.meta.project_id: switch_project(selected_id),
                style="ActiveProject.TButton" if active else "Project.TButton",
            )
            tab_btn.pack(side="left")
            del_btn = ttk.Button(
                pair,
                text="×",
                width=2,
                command=lambda selected_id=project.meta.project_id: delete_project(selected_id),
                style="DelProject.TButton",
            )
            del_btn.pack(side="left", padx=(1, 0))
            if hasattr(tab_btn, "bind"):
                tab_btn.bind("<ButtonPress-1>", lambda _e, sid=project.meta.project_id: drag_state.update(project_id=sid))
                tab_btn.bind("<ButtonRelease-1>", lambda _e, sid=project.meta.project_id: drop_project_tab(sid))
                tab_btn.bind("<Double-Button-1>", lambda _e, sid=project.meta.project_id: rename_project(sid))
            project_tab_widgets.append(pair)
            col += 1
        add_button = ttk.Button(project_tabs, text="+", command=create_project)
        add_button.grid(row=0, column=col, sticky="ew", padx=(2, 0))
        project_tab_widgets.append(add_button)

    inspector_visible = [False]

    def toggle_inspector():
        if inspector_visible[0]:
            hide = getattr(inspector, "grid_remove", None)
            if callable(hide):
                hide()
            inspector_visible[0] = False
            inspector_toggle.configure(text="고급 옵션 열기")
        else:
            inspector.grid(row=3, column=0, columnspan=6, sticky="ew", padx=4, pady=(4, 2))
            inspector_visible[0] = True
            inspector_toggle.configure(text="고급 옵션 닫기")

    ttk.Button(panel, text="새 규칙 노드", command=add_rule_node).grid(row=2, column=0, sticky="w", padx=4, pady=3)
    ttk.Button(panel, text="조건 노드 추가", command=add_condition_node).grid(row=2, column=1, sticky="w", padx=4, pady=3)
    ttk.Button(panel, text="연결 끊기", command=disconnect_wire).grid(row=2, column=2, sticky="w", padx=4, pady=3)
    ttk.Button(panel, text="선택 노드 삭제", command=delete_node).grid(row=2, column=3, sticky="w", padx=4, pady=3)
    ttk.Button(panel, text="그래프 적용", command=apply_blueprint).grid(row=2, column=4, sticky="w", padx=4, pady=3)
    inspector_toggle = ttk.Button(panel, text="고급 옵션 열기", command=toggle_inspector)
    inspector_toggle.grid(row=2, column=5, sticky="e", padx=4, pady=3)
    # Export / Import row
    io_frame = ttk.Frame(panel)
    io_frame.grid(row=6, column=0, columnspan=6, sticky="w", padx=4, pady=(0, 2))
    ttk.Button(io_frame, text="💾 내보내기", command=export_project).pack(side="left", padx=(0, 4))
    ttk.Button(io_frame, text="📂 불러오기", command=import_project).pack(side="left")
    project_tabs = ttk.Frame(panel)
    project_tabs.grid(row=5, column=0, columnspan=6, sticky="ew", padx=4, pady=(0, 3))

    def update_target(*_args):
        selected_mode = "windows" if target_mode.get() == "Windows 창" else "virtual"
        if selected_mode == "windows":
            try:
                titles = tuple(dict.fromkeys(title.strip() for title in window_title_provider() if isinstance(title, str) and title.strip()))
                title_box.configure(values=titles)
                if target_title.get() and target_title.get() not in titles:
                    target_title.set("")
            except Exception as exc:
                title_box.configure(values=())
                if target_title.get():
                    target_title.set("")
                studio._set_validation(f"창 목록을 가져오지 못했습니다: {exc}", "error")
                show_validation()
        else:
            title_box.configure(values=())
            if target_title.get():
                target_title.set("")
            confirmed.set(False)
        on_target(selected_mode, target_title.get(), confirmed.get())
        if selected_mode == "windows" and not target_title.get():
            studio._set_validation("Windows 대상 창을 선택해 주세요.", "error")
        elif selected_mode == "windows" and not confirmed.get():
            studio._set_validation("Windows 대상 실행 확인을 선택해 주세요.", "error")
        else:
            studio._set_validation("Target selection is valid.", "success")
        show_validation()

    def sync_binding(*_args):
        selected = next(row for row in studio.rows if row["field"] == selected_field.get())
        binding_key.set(selected["key"])

    selected_field.trace_add("write", sync_binding)
    mode.bind("<<ComboboxSelected>>", update_target)
    target_title.trace_add("write", update_target)
    if blueprint is not None and active_rule is not None:
        select_rule(active_rule)
    render_chat_history()
    render_project_tabs()
    return lambda: (apply_binding(), render_blueprint())
