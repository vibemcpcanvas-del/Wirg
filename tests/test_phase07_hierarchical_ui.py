from __future__ import annotations

import json
import sys
from types import ModuleType, SimpleNamespace

import pytest

from adaptive_runner._sandbox_controller import SandboxStudioController
from adaptive_runner.config import InputRule


def lifecycle(*, preset="normal"):
    events = [{"event": "T0_FILE_OPEN", "FILE_OBJECT": "fo-1"}]
    if preset == "D-01":
        events.append({"event": "T1_DELETE_MARKED", "FILE_OBJECT": "fo-1"})
    events.append({"event": "T2_IMAGE_SECTION", "FILE_OBJECT": "fo-1", "CONTROL_AREA": "ca-1"})
    if preset in ("D-02", "D-03"):
        events.append({"event": "T3_NAMESPACE_UNLINKED", "FILE_OBJECT": "fo-1",
                       "status": "STATUS_OBJECT_NAME_NOT_FOUND" if preset == "D-03" else "ok"})
    events.append({"event": "T4_ANOMALOUS_PROCESS", "CONTROL_AREA": "ca-1",
                   "ParentPID": 41, "FileOpenNameAvailable": preset != "D-02"})
    if preset == "D-04":
        events[1].pop("CONTROL_AREA")
    return events


def test_rule_edits_are_transactional_and_conflicts_preserve_both_keymaps():
    studio = SandboxStudioController()
    saved = studio.session.saved_keymap
    candidate = {"keys": ["d"], "conditions": [
        {"state_index": 0, "operator": "gte", "value": 0.5}]}
    rule = studio.validate_input_rule(candidate)
    assert isinstance(rule, InputRule) and studio.keymap.input_rules == ()
    rule = studio.add_input_rule(candidate)
    assert isinstance(rule, InputRule) and studio.keymap.input_rules == (rule,)
    active = studio.keymap
    rejected = studio.add_input_rule({"keys": ["e"], "conditions": [
        {"state_index": 0, "operator": "gte", "value": 0.5}]})
    assert rejected is None and "conflict" in studio.summary["validation_message"].lower()
    assert studio.keymap is active and studio.session.saved_keymap is saved
    assert studio.input_rule_rows[0]["keys"] == ("d",)
    assert studio.add_input_rule({"keys": ["unconfigured"]}) is None
    assert studio.keymap is active and studio.session.saved_keymap is saved
    studio.remove_input_rule(0)
    assert studio.keymap.input_rules == () and studio.session.saved_keymap is saved


@pytest.mark.parametrize(("preset", "decision"), [
    ("normal", "clean"), ("D-01", "anomalous"),
    ("D-02", "anomalous"), ("D-03", "clean"), ("D-04", "fail_closed"),
])
def test_controller_runs_synthetic_lifecycle_audits(preset, decision):
    report = SandboxStudioController().run_sample_lifecycle_audit(preset)
    assert report["decision"] == decision
    assert set(report["invariants"]) == {"D-01", "D-02", "D-03", "D-04"}


def test_controller_loads_jsonl_lifecycle_trace(tmp_path):
    path = tmp_path / "trace.jsonl"
    path.write_text("\n".join(map(json.dumps, lifecycle())) + "\n", encoding="utf-8")
    report = SandboxStudioController().load_lifecycle_trace(path)
    assert report["decision"] == "clean"


def test_headless_view_exposes_consumer_controls_without_developer_chrome(monkeypatch):
    class Variable:
        def __init__(self, value=""): self.value = value
        def get(self): return self.value
        def set(self, value): self.value = value
        def trace_add(self, *_args): pass

    class Widget:
        instances = []
        def __init__(self, *_args, **options):
            self.options, self.bindings = options, {}
            self.instances.append(self)
        def pack(self, **_options): pass
        def grid(self, **_options): pass
        def columnconfigure(self, *_args, **_options): pass
        def configure(self, **options): self.options.update(options)
        def bind(self, key, callback): self.bindings[key] = callback
        def invoke(self): self.options["command"]()
        def destroy(self): pass

    tk = ModuleType("tkinter")
    tk.StringVar = tk.BooleanVar = Variable
    tk.Listbox = None
    tk.Label = tk.Frame = tk.LabelFrame = Widget
    tk.ttk = ModuleType("tkinter.ttk")
    for name in ("Frame", "Label", "LabelFrame", "Button", "Combobox", "Checkbutton"):
        setattr(tk.ttk, name, Widget)
    monkeypatch.setitem(sys.modules, "tkinter", tk)
    from adaptive_runner._sandbox_view import build_customizer_panel

    studio = SandboxStudioController()
    persisted = []
    build_customizer_panel(object(), studio, on_change=lambda: persisted.append(studio.keymap))
    widgets = Widget.instances
    texts = {widget.options.get("text", "") for widget in widgets}
    assert "유저 커스텀 설정" in texts
    assert {"적용", "새 규칙 노드", "조건 노드 추가", "선택 노드 삭제", "그래프 적용"} <= texts
    assert not {"규칙 추가", "선택 규칙 삭제", "조건 추가", "조건 삭제", "선택 노드 반영"} & texts
    assert not any(any(term in text for term in ("D-01", "D-02", "D-03", "D-04", "Load Trace", "Reward", "Canonical key", "IPC disabled")) for text in texts)
    binding_key = next(widget for widget in widgets if widget.options.get("width") == 12 and widget.options.get("values"))
    binding_key.options["textvariable"].set("F2")
    next(widget for widget in widgets if widget.options.get("text") == "적용").invoke()
    assert studio.keymap.action_keys["TELEPORT"] == "F2"
    assert persisted == [studio.keymap]


def test_adaptive_window_has_unified_blueprint_inspector_and_closes_runtime(monkeypatch):
    class Variable:
        def __init__(self, value=""): self.value, self.callbacks = value, []
        def get(self): return self.value
        def set(self, value):
            self.value = value
            for callback in self.callbacks:
                callback("name", "index", "write")
        def trace_add(self, _mode, callback): self.callbacks.append(callback)

    class Widget:
        instances = []
        def __init__(self, *_args, **options):
            self.options, self.bindings, self.items = options, {}, []
            self.instances.append(self)
        def pack(self, **_options): pass
        def grid(self, **_options): pass
        def columnconfigure(self, *_args, **_options): pass
        def rowconfigure(self, *_args, **_options): pass
        def configure(self, **options): self.options.update(options)
        def bind(self, key, callback): self.bindings[key] = callback
        def delete(self, *_args): self.items.clear()
        def destroy(self): pass
        def invoke(self): self.options["command"]()
        def create_line(self, *args, **kwargs): return self._create("line", args, kwargs)
        def create_rectangle(self, *args, **kwargs): return self._create("rectangle", args, kwargs)
        def create_oval(self, *args, **kwargs): return self._create("oval", args, kwargs)
        def create_text(self, *args, **kwargs): return self._create("text", args, kwargs)
        def itemconfigure(self, *_args, **_kwargs): pass
        def coords(self, *_args): return ()
        def xview(self, *_args): pass
        def yview(self, *_args): pass
        def _create(self, kind, args, kwargs):
            self.items.append((kind, args, kwargs))
            return len(self.items)

    class Root:
        def title(self, _title): pass
        def protocol(self, *_args): pass
        def after(self, *_args): pass
        def destroy(self): self.destroyed = True

    tk = ModuleType("tkinter")
    tk.Tk = Root
    tk.StringVar = tk.BooleanVar = Variable
    tk.Listbox = None
    tk.Canvas = Widget
    tk.Label = tk.Frame = tk.LabelFrame = Widget
    tk.ttk = ModuleType("tkinter.ttk")
    for name in ("Frame", "Label", "LabelFrame", "Button", "Combobox", "Checkbutton"):
        setattr(tk.ttk, name, Widget)
    tk.messagebox = ModuleType("tkinter.messagebox")
    tk.messagebox.showerror = lambda *_args, **_kwargs: None
    monkeypatch.setitem(sys.modules, "tkinter", tk)
    from adaptive_runner.sandbox_app import AdaptiveSandboxWindow

    class Runtime:
        status = "대기"
        def __init__(self): self.stopped, self.target, self.keymap = False, None, None
        def configure_target(self, *args, **kwargs): self.target = (args, kwargs)
        def configure_keymap(self, keymap): self.keymap = keymap
        def stop(self): self.stopped = True

    class Profile:
        def __init__(self): self.saved = []
        def save_profile(self, keymap): self.saved.append(keymap)

    runtime, profile = Runtime(), Profile()
    title_calls = []
    window = AdaptiveSandboxWindow(
        runtime=runtime, profile=profile, backend=object(),
        window_title_provider=lambda: title_calls.append(True) or ("Target A", "Target B"),
    )
    widgets = Widget.instances
    texts = {widget.options.get("text", "") for widget in widgets}
    assert {"실행", "일시정지", "중단", "유저 커스텀 설정"} <= texts
    assert {"새 규칙 노드", "조건 노드 추가", "연결 끊기", "선택 노드 삭제", "그래프 적용"} <= texts
    assert not {"규칙 추가", "선택 규칙 삭제", "조건 추가", "조건 삭제", "선택 노드 반영"} & texts
    assert not any(any(term in text for term in ("D-01", "Load Trace", "Reward", "Canonical key", "IPC disabled")) for text in texts)

    action_box = next(widget for widget in widgets if widget.options.get("values") and "TELEPORT" in widget.options["values"])
    action_box.options["textvariable"].set("BATTERY")
    binding_box = next(widget for widget in widgets if widget.options.get("values") and len(widget.options["values"]) > 30)
    binding_box.options["textvariable"].set("F2")
    next(widget for widget in widgets if widget.options.get("text") == "적용").invoke()
    assert profile.saved[-1].action_keys["BATTERY"] == "F2"

    next(widget for widget in widgets if widget.options.get("text") == "새 규칙 노드").invoke()
    target_node = next(node for node in window.studio.graph.nodes.values() if node.kind == "target")
    key_box = next(widget for widget in widgets if widget.options.get("textvariable") and widget.options["textvariable"].get() == target_node.data["key"] and widget.options.get("values") and len(widget.options["values"]) < 30)
    assert key_box.options["state"] == "readonly"
    timer_boxes = [widget for widget in widgets if widget.options.get("values") in (("0", "0.1", "0.25", "0.5", "1", "2", "5", "10", "30", "60"), ("사용 안 함", "0.5", "1", "2", "5", "10", "30", "60"))]
    assert timer_boxes and all(widget.options["state"] == "disabled" for widget in timer_boxes)
    canvas = next(widget for widget in widgets if widget.options.get("height") == 265)
    timer_node = next(node for node in window.studio.graph.nodes.values() if node.kind == "timer")
    canvas.bindings["<Button-1>"](SimpleNamespace(x=timer_node.position[0] + 12, y=timer_node.position[1] + 15))
    minimum_box = next(widget for widget in timer_boxes if widget.options["values"][:10] == ("0", "0.1", "0.25", "0.5", "1", "2", "5", "10", "30", "60"))
    refresh_box = next(widget for widget in timer_boxes if widget.options["values"] == ("사용 안 함", "0.5", "1", "2", "5", "10", "30", "60"))
    assert minimum_box.options["state"] == refresh_box.options["state"] == "readonly"
    assert key_box.options["state"] == "disabled"
    minimum_box.options["textvariable"].set("0.5")
    refresh_box.options["textvariable"].set("2")
    assert timer_node.data["minimum_interval_seconds"] == 0.5
    assert timer_node.data["refresh_interval_seconds"] == 2.0

    next(widget for widget in widgets if widget.options.get("text") == "조건 노드 추가").invoke()
    condition = next(node for node in window.studio.graph.nodes.values() if node.kind == "condition")
    state_box = next(widget for widget in widgets if widget.options.get("values") == tuple(str(index) for index in range(14)))
    operator_box = next(widget for widget in widgets if widget.options.get("values") == ("같음", "다름", "미만", "이하", "초과", "이상"))
    value_box = next(widget for widget in widgets if all(choice in widget.options.get("values", ()) for choice in ("-1", "-0.5", "0", "0.1", "0.25", "0.5", "1", "2", "5", "10")))
    assert state_box.options["state"] == operator_box.options["state"] == value_box.options["state"] == "readonly"
    assert key_box.options["state"] == "disabled"
    state_box.options["textvariable"].set("2")
    operator_box.options["textvariable"].set("이상")
    value_box.options["textvariable"].set("0.5")
    assert condition.data["state_index"] == 2 and condition.data["operator"] == "gte" and condition.data["value"] == 0.5
    next(widget for widget in widgets if widget.options.get("text") == "그래프 적용").invoke()
    assert profile.saved[-1].input_rules[0].keys == (target_node.data["key"],)
    assert profile.saved[-1].input_rules[0].conditions[0].to_mapping() == {"state_index": 2, "operator": "gte", "value": 0.5}
    assert profile.saved[-1].input_rules[0].minimum_interval_seconds == 0.5
    assert profile.saved[-1].input_rules[0].refresh_interval_seconds == 2.0
    assert runtime.keymap == profile.saved[-1]
    assert any(item[0] == "text" and "s2 ≥ 0.5" in item[2].get("text", "") for item in canvas.items)

    next(widget for widget in widgets if widget.options.get("text") == "새 규칙 노드").invoke()
    next(widget for widget in widgets if widget.options.get("text") == "그래프 적용").invoke()
    assert len(profile.saved[-1].input_rules) == 2
    binding_box.options["textvariable"].set("not-a-key")
    next(widget for widget in widgets if widget.options.get("text") == "적용").invoke()
    assert "unsupported key" in window.status.get()

    mode = next(widget for widget in widgets if widget.options.get("values") == ("가상 샌드박스", "Windows 창"))
    assert title_calls == []
    mode.options["textvariable"].set("Windows 창")
    mode.bindings["<<ComboboxSelected>>"]()
    assert title_calls
    assert "대상 창을 선택" in window.status.get()
    title = next(widget for widget in widgets if widget.options.get("values") == ("Target A", "Target B"))
    title.options["textvariable"].set("Target B")
    check = next(widget for widget in widgets if widget.options.get("text") == "Windows 실행 확인")
    check.options["variable"].set(True)
    check.invoke()
    assert runtime.target == (("windows",), {"title": "Target B", "confirmed": True})
    window.close()
    assert runtime.stopped and window.root.destroyed


def test_customizer_dropdowns_use_supported_domains_and_disabled_inactive_components(monkeypatch):
    from adaptive_runner.config import supported_key_names

    class Variable:
        def __init__(self, value=""): self.value = value
        def get(self): return self.value
        def set(self, value): self.value = value
        def trace_add(self, *_args): pass

    class Widget:
        instances = []
        def __init__(self, *_args, **options): self.options = options; self.instances.append(self)
        def pack(self, **_kwargs): pass
        def grid(self, **_kwargs): pass
        def columnconfigure(self, *_args, **_kwargs): pass
        def rowconfigure(self, *_args, **_kwargs): pass
        def configure(self, **kwargs): self.options.update(kwargs)
        def bind(self, *_args): pass

    tk = ModuleType("tkinter")
    tk.StringVar = tk.BooleanVar = Variable
    tk.Listbox = None
    tk.Label = tk.Frame = tk.LabelFrame = Widget
    tk.ttk = ModuleType("tkinter.ttk")
    for name in ("Frame", "Label", "LabelFrame", "Button", "Combobox", "Checkbutton"):
        setattr(tk.ttk, name, Widget)
    monkeypatch.setitem(sys.modules, "tkinter", tk)
    from adaptive_runner._sandbox_view import build_customizer_panel

    studio = SandboxStudioController()
    build_customizer_panel(object(), studio)
    boxes = [widget for widget in Widget.instances if "values" in widget.options]
    key_box = next(widget for widget in boxes if len(widget.options["values"]) == len(supported_key_names()))
    assert tuple(key_box.options["values"]) == supported_key_names()
    assert key_box.options["state"] == "readonly"
    inspector_boxes = [widget for widget in boxes if widget.options.get("state") == "disabled"]
    assert len(inspector_boxes) == 6
    assert any(widget.options["values"] == tuple(str(index) for index in range(14)) for widget in inspector_boxes)
    assert any(widget.options["values"] == ("같음", "다름", "미만", "이하", "초과", "이상") for widget in inspector_boxes)
    assert {"사용 안 함", "0.5", "1", "2", "5", "10", "30", "60"} == set(next(widget for widget in inspector_boxes if "사용 안 함" in widget.options["values"]).options["values"])
