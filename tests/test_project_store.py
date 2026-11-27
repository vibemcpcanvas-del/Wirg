from __future__ import annotations

import json
import sys
from pathlib import Path
from types import ModuleType

import pytest

from adaptive_runner.project_store import ProjectStore


def test_default_project_round_trips_keymap_graph_chat_and_active_state(tmp_path):
    store = ProjectStore(tmp_path)

    project = store.ensure_default()
    project.keymap_data["action_keys"]["BATTERY"] = "F2"
    project.graph_data = {"nodes": [], "edges": [], "available_keys": ["F2"]}
    project.chat_history = [
        {"role": "user", "content": "배터리 규칙을 추가해 줘", "preview": False},
        {"role": "assistant", "content": "미리 보기를 만들었습니다.", "preview": True},
    ]
    store.save_project(project)

    restored = ProjectStore(tmp_path).load_project(project.meta.project_id)

    assert restored.meta == project.meta
    assert restored.keymap_data == project.keymap_data
    assert restored.graph_data == project.graph_data
    assert restored.chat_history == project.chat_history
    assert store.active_project_id() == project.meta.project_id
    assert (store.root / project.meta.project_id / "chat-history.jsonl").read_text(encoding="utf-8").count("\n") == 2


def test_project_order_and_active_selection_survive_reorder(tmp_path):
    store = ProjectStore(tmp_path)
    first = store.create_project("첫 번째")
    second = store.create_project("두 번째")
    third = store.create_project("세 번째")

    store.reorder([third.meta.project_id, first.meta.project_id, second.meta.project_id])
    store.set_active(third.meta.project_id)

    reloaded = ProjectStore(tmp_path)
    assert [project.meta.title for project in reloaded.list_projects()] == ["세 번째", "첫 번째", "두 번째"]
    assert reloaded.active_project_id() == third.meta.project_id


def test_corrupt_project_is_skipped_and_project_ids_are_validated(tmp_path):
    store = ProjectStore(tmp_path)
    valid = store.create_project("정상")
    corrupt = store.root / "corrupt"
    corrupt.mkdir(parents=True)
    (corrupt / "meta.json").write_text("{broken", encoding="utf-8")

    assert [project.meta.project_id for project in store.list_projects()] == [valid.meta.project_id]
    with pytest.raises(ValueError, match="invalid project id"):
        store.load_project("../outside")
    with pytest.raises(ValueError, match="invalid project id"):
        store.set_active("bad/project")


def test_delete_project_removes_saved_files(tmp_path):
    store = ProjectStore(tmp_path)
    project = store.create_project("삭제 대상")
    directory = store.root / project.meta.project_id
    assert directory.is_dir()

    store.delete_project(project.meta.project_id)

    assert not directory.exists()
    assert store.list_projects() == []


def test_sandbox_window_derives_project_store_from_workspace(monkeypatch, tmp_path):
    import adaptive_runner.sandbox_app as sandbox_app

    class Variable:
        def __init__(self, value=""):
            self.value = value

        def get(self):
            return self.value

        def set(self, value):
            self.value = value

    class Widget:
        def __init__(self, *_args, **_options):
            pass

        def pack(self, **_options):
            pass

        def configure(self, **_options):
            pass

    class Root:
        def title(self, _title):
            pass

        def protocol(self, *_args):
            pass

        def after(self, *_args):
            pass

        def destroy(self):
            pass

    fake_tk = ModuleType("tkinter")
    fake_tk.Tk = Root
    fake_tk.StringVar = fake_tk.BooleanVar = Variable
    fake_tk.ttk = ModuleType("tkinter.ttk")
    for name in ("Frame", "Label", "Button"):
        setattr(fake_tk.ttk, name, Widget)
    fake_tk.messagebox = ModuleType("tkinter.messagebox")
    fake_tk.messagebox.showerror = lambda *_args, **_kwargs: None
    monkeypatch.setitem(sys.modules, "tkinter", fake_tk)

    captured = {}

    def build_panel(_parent, _studio, **kwargs):
        captured.update(kwargs)
        return lambda: None

    monkeypatch.setattr(sandbox_app, "build_customizer_panel", build_panel)

    class Runtime:
        def configure_keymap(self, keymap):
            self.keymap = keymap

        def stop(self):
            pass

    window = sandbox_app.AdaptiveSandboxWindow(
        workspace=tmp_path,
        backend=object(),
        runtime=Runtime(),
    )

    assert isinstance(window.project_store, ProjectStore)
    assert window.project_store.root == Path(tmp_path) / ".adaptive-runner" / "projects"
    assert captured["project_store"] is window.project_store
    assert captured["workspace"] == Path(tmp_path).resolve()
