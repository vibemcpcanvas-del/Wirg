from __future__ import annotations

from pathlib import Path
import os
import subprocess

import pytest

from adaptive_runner.consumer import (
    ConsumerStartupError,
    load_consumer_profile,
    profile_path,
)
from adaptive_runner.native_backend import NativeBackendError, build_native_backend
from adaptive_runner.windows_launcher import (
    format_startup_error,
    resolve_python,
    resolve_repository_root,
)


ROOT = Path(__file__).resolve().parents[1]


def test_repository_root_resolution_is_independent_of_caller_directory(tmp_path):
    nested = ROOT / "adaptive_runner"
    assert resolve_repository_root(nested) == ROOT
    assert resolve_repository_root(tmp_path) == ROOT


def test_python_lookup_prefers_repository_venv_then_standard_launchers(tmp_path):
    venv_python = tmp_path / ".venv" / "Scripts" / "python.exe"
    venv_python.parent.mkdir(parents=True)
    venv_python.touch()
    assert resolve_python(tmp_path, which=lambda _name: "located") == (str(venv_python),)

    venv_python.unlink()
    assert resolve_python(tmp_path, which=lambda name: f"{name}-path") == ("py-path", "-3")
    assert resolve_python(tmp_path, which=lambda name: "python-path" if name == "python" else None) == ("python-path",)
    assert resolve_python(tmp_path, which=lambda name: "python3-path" if name == "python3" else None) == ("python3-path",)
    assert resolve_python(tmp_path, which=lambda _name: None) is None


def test_startup_error_feedback_contains_korean_remediation(tmp_path):
    message = format_startup_error("설정 오류", "Keymap is invalid", tmp_path)
    assert "적응형 러너" in message
    assert "오류" in message
    assert "Keymap is invalid" in message
    assert str(tmp_path) in message


def test_consumer_profile_defaults_persists_and_reloads(tmp_path):
    path = profile_path(tmp_path)
    initial = load_consumer_profile(tmp_path)
    assert initial.keymap.to_mapping()["action_keys"]["BATTERY"] == "d"
    assert not path.exists()

    initial.save_profile()
    assert path.is_file()
    restored = load_consumer_profile(tmp_path)
    assert restored.keymap == initial.keymap


def test_corrupted_present_consumer_profile_fails_closed_with_korean_error(tmp_path):
    path = profile_path(tmp_path)
    path.parent.mkdir(parents=True)
    path.write_text("{broken", encoding="utf-8")

    with pytest.raises(ConsumerStartupError, match="프로필"):
        load_consumer_profile(tmp_path)


def test_native_backend_synthesizes_calibrates_and_adapts_without_files(tmp_path):
    backend = build_native_backend(workspace=tmp_path)

    assert backend.behavior_model.samples
    assert backend.agent.update_steps == 1
    assert backend.agent.checkpoint_path is None
    assert backend.preflight["behavior_model"] == "pass"
    assert backend.preflight["integrity"] == "pass"
    assert backend.preflight["lifecycle"] == "pass"
    with pytest.raises(RuntimeError, match="persistence is disabled"):
        backend.agent.save_model()
    assert list(tmp_path.iterdir()) == []


def test_native_backend_fails_closed_when_lifecycle_preflight_fails(monkeypatch, tmp_path):
    import adaptive_runner.native_backend as backend_module

    monkeypatch.setattr(
        backend_module,
        "evaluate_delete_pending_lifecycle",
        lambda _events: {"checks": {"D-04": {"status": "fail_closed"}}},
    )
    with pytest.raises(NativeBackendError, match="pre-flight"):
        build_native_backend(workspace=tmp_path)


def test_root_double_click_launcher_anchors_root_and_starts_consumer_directly():
    launcher = ROOT / "Adaptive Runner.cmd"
    content = launcher.read_bytes()
    assert not content.startswith(b"\xef\xbb\xbf")
    assert b"\n" not in content.replace(b"\r\n", b"")
    assert content.count(b"\r\n") > 10
    source = content.decode("utf-8")
    normalized = source.casefold()
    assert "%~dp0" in normalized
    assert "cd /d" in normalized
    assert "adaptive_runner.consumer" in normalized
    assert "--mode sim" not in normalized
    assert "pause" in normalized
    assert "python3" not in normalized


def test_batch_file_parses_in_real_cmd_and_takes_fail_closed_branch(tmp_path):
    command_processor = Path(os.environ.get("COMSPEC", r"C:\Windows\System32\cmd.exe"))
    if not command_processor.is_file():
        pytest.skip("cmd.exe is unavailable")

    workspace = tmp_path / "isolated checkout"
    workspace.mkdir()
    batch_copy = workspace / "Adaptive Runner.cmd"
    batch_copy.write_bytes((ROOT / "Adaptive Runner.cmd").read_bytes())
    mock_bin = tmp_path / "mock path"
    mock_bin.mkdir()
    marker = tmp_path / "python arguments.txt"
    shim = "@echo off\r\necho %* > \"" + str(marker) + "\"\r\nexit /b 7\r\n"
    (mock_bin / "py.cmd").write_text(shim, encoding="utf-8", newline="")
    environment = os.environ.copy()
    environment["PATH"] = str(mock_bin) + os.pathsep + environment.get("PATH", "")
    result = subprocess.run(
        f'"{command_processor}" /d /c ""{batch_copy}""',
        cwd=tmp_path,
        env=environment,
        input=b"\r\n",
        capture_output=True,
        timeout=15,
        check=False,
    )
    output = result.stdout.decode("utf-8", errors="replace") + result.stderr.decode("utf-8", errors="replace")

    assert result.returncode == 2
    assert marker.read_text(encoding="utf-8").strip() == "-3 -m adaptive_runner.consumer"
    assert "Startup failed" in output
    assert "is not recognized" not in output


def test_launcher_check_uses_mocked_subprocess_without_starting_process(monkeypatch, tmp_path):
    import subprocess
    import adaptive_runner.windows_launcher as launcher

    calls = []
    monkeypatch.setattr(launcher, "resolve_repository_root", lambda: tmp_path)
    monkeypatch.setattr(launcher, "resolve_python", lambda _root: ("python-test",))
    monkeypatch.setattr(launcher.subprocess, "run", lambda command, **kwargs: calls.append((command, kwargs)) or subprocess.CompletedProcess(command, 0))

    assert launcher.main() == 0
    assert calls == [(["python-test", "-m", "adaptive_runner.consumer"], {"cwd": tmp_path, "check": False})]


def test_consumer_launch_passes_persistent_profile_and_native_backend(monkeypatch, tmp_path):
    import adaptive_runner.consumer as consumer_module

    calls = []
    backend = build_native_backend(workspace=tmp_path)
    monkeypatch.setattr(consumer_module, "build_native_backend", lambda **_kwargs: backend)
    monkeypatch.setattr(consumer_module, "launch_sandbox", lambda **kwargs: calls.append(kwargs))
    consumer_module.launch_consumer(tmp_path)
    assert len(calls) == 1
    assert calls[0]["title"] == "Adaptive Runner"
    assert calls[0]["keymap"] == load_consumer_profile(tmp_path).keymap
    assert calls[0]["ipc_port"] is None
    assert calls[0]["profile"].path == profile_path(tmp_path)
    assert calls[0]["backend"] is backend
    assert calls[0]["workspace"] == tmp_path.resolve()
