"""Per-workspace project (save-slot) persistence for the Blueprint editor."""

from __future__ import annotations

import json
import os
import re
import shutil
import tempfile
import uuid
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any


@dataclass
class ProjectMeta:
    project_id: str
    title: str
    order: int


@dataclass
class Project:
    meta: ProjectMeta
    keymap_data: dict
    graph_data: dict
    chat_history: list[dict]
    settings: dict[str, Any] = field(
        default_factory=lambda: {
            "target_mode": "virtual",
            "target_window": "Sandbox (Virtual)",
            "assistant_model": "gpt-6-luna",
        }
    )
    context_memory: dict[str, Any] = field(
        default_factory=lambda: {
            "rolling_summary": "",
            "summarized_turn_count": 0,
            "domain_notes": [],
        }
    )


class ProjectStore:
    """CRUD for projects stored under ``<workspace>/.adaptive-runner/projects``."""

    def __init__(self, workspace: Path):
        self.root = Path(workspace) / ".adaptive-runner" / "projects"
        self._active_path = Path(workspace) / ".adaptive-runner" / "active-project.json"

    def _project_dir(self, project_id: str) -> Path:
        if not isinstance(project_id, str) or re.fullmatch(r"[A-Za-z0-9_-]{1,64}", project_id) is None:
            raise ValueError("invalid project id")
        return self.root / project_id

    def _write_atomic(self, path: Path, data: Any) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        temporary_path = None
        try:
            with tempfile.NamedTemporaryFile(
                mode="w",
                encoding="utf-8",
                newline="\n",
                dir=path.parent,
                prefix=f".{path.name}.",
                suffix=".tmp",
                delete=False,
            ) as stream:
                temporary_path = Path(stream.name)
                json.dump(data, stream, ensure_ascii=False, indent=2, sort_keys=True)
                stream.write("\n")
                stream.flush()
                os.fsync(stream.fileno())
            os.replace(temporary_path, path)
        except BaseException:
            if temporary_path is not None:
                temporary_path.unlink(missing_ok=True)
            raise

    def _write_text_atomic(self, path: Path, content: str) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        temporary_path = None
        try:
            with tempfile.NamedTemporaryFile(
                mode="w",
                encoding="utf-8",
                newline="\n",
                dir=path.parent,
                prefix=f".{path.name}.",
                suffix=".tmp",
                delete=False,
            ) as stream:
                temporary_path = Path(stream.name)
                stream.write(content)
                stream.flush()
                os.fsync(stream.fileno())
            os.replace(temporary_path, path)
        except BaseException:
            if temporary_path is not None:
                temporary_path.unlink(missing_ok=True)
            raise

    def list_projects(self) -> list[Project]:
        if not self.root.exists():
            return []
        projects = []
        for project_dir in sorted(self.root.iterdir()):
            if not project_dir.is_dir():
                continue
            try:
                projects.append(self.load_project(project_dir.name))
            except (OSError, KeyError, TypeError, ValueError, json.JSONDecodeError):
                continue
        return sorted(projects, key=lambda project: project.meta.order)

    def load_project(self, project_id: str) -> Project:
        directory = self._project_dir(project_id)
        meta_raw = json.loads((directory / "meta.json").read_text(encoding="utf-8"))
        keymap_data = json.loads((directory / "keymap.json").read_text(encoding="utf-8"))
        graph_path = directory / "graph.json"
        graph_data = json.loads(graph_path.read_text(encoding="utf-8")) if graph_path.exists() else {}
        chat_path = directory / "chat-history.jsonl"
        chat_history = []
        if chat_path.exists():
            chat_history = [
                json.loads(line)
                for line in chat_path.read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
        if not isinstance(meta_raw, dict) or not isinstance(keymap_data, dict) or not isinstance(graph_data, dict):
            raise ValueError("project files must contain JSON objects")
        if not isinstance(chat_history, list) or any(not isinstance(entry, dict) for entry in chat_history):
            raise ValueError("chat history entries must be JSON objects")
        settings_path = directory / "settings.json"
        settings = (
            json.loads(settings_path.read_text(encoding="utf-8"))
            if settings_path.exists()
            else {
                "target_mode": "virtual",
                "target_window": "Sandbox (Virtual)",
                "assistant_model": "gpt-6-luna",
            }
        )
        memory_path = directory / "context-memory.json"
        context_memory = (
            json.loads(memory_path.read_text(encoding="utf-8"))
            if memory_path.exists()
            else {
                "rolling_summary": "",
                "summarized_turn_count": 0,
                "domain_notes": [],
            }
        )
        return Project(
            meta=ProjectMeta(
                project_id=project_id,
                title=str(meta_raw["title"]),
                order=int(meta_raw.get("order", 0)),
            ),
            keymap_data=keymap_data,
            graph_data=graph_data,
            chat_history=chat_history,
            settings=settings if isinstance(settings, dict) else {},
            context_memory=context_memory if isinstance(context_memory, dict) else {},
        )

    def save_project(self, project: Project) -> None:
        directory = self._project_dir(project.meta.project_id)
        self._write_atomic(directory / "meta.json", {"title": project.meta.title, "order": project.meta.order})
        self._write_atomic(directory / "keymap.json", project.keymap_data)
        self._write_atomic(directory / "graph.json", project.graph_data)
        self._write_atomic(directory / "settings.json", project.settings)
        self._write_atomic(directory / "context-memory.json", project.context_memory)
        chat_content = "".join(
            json.dumps(entry, ensure_ascii=False, separators=(",", ":")) + "\n"
            for entry in project.chat_history
        )
        self._write_text_atomic(directory / "chat-history.jsonl", chat_content)

    def create_project(self, title: str) -> Project:
        from .config import default_keymap

        existing = self.list_projects()
        project_id = str(uuid.uuid4())[:8]
        while self._project_dir(project_id).exists():
            project_id = str(uuid.uuid4())[:8]
        project = Project(
            meta=ProjectMeta(
                project_id=project_id,
                title=str(title),
                order=max((item.meta.order for item in existing), default=-1) + 1,
            ),
            keymap_data=default_keymap().to_mapping(),
            graph_data={},
            chat_history=[],
        )
        self.save_project(project)
        return project

    def delete_project(self, project_id: str) -> None:
        directory = self._project_dir(project_id)
        if directory.exists():
            shutil.rmtree(directory)

    def reorder(self, project_ids: list[str]) -> None:
        for order, project_id in enumerate(project_ids):
            meta_path = self._project_dir(project_id) / "meta.json"
            if not meta_path.exists():
                continue
            data = json.loads(meta_path.read_text(encoding="utf-8"))
            data["order"] = order
            self._write_atomic(meta_path, data)

    def active_project_id(self) -> str | None:
        try:
            active = json.loads(self._active_path.read_text(encoding="utf-8")).get("active")
        except (OSError, AttributeError, TypeError, ValueError):
            return None
        return active if isinstance(active, str) else None

    def set_active(self, project_id: str) -> None:
        self._project_dir(project_id)
        self._write_atomic(self._active_path, {"active": project_id})

    def ensure_default(self) -> Project:
        projects = self.list_projects()
        if projects:
            active_id = self.active_project_id()
            selected = next((project for project in projects if project.meta.project_id == active_id), projects[0])
            self.set_active(selected.meta.project_id)
            return selected
        project = self.create_project("기본 프로젝트")
        self.set_active(project.meta.project_id)
        return project
