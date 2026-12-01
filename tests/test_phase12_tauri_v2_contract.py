"""Cross-layer contract & schema parity tests for the Tauri v2 Modern Black desktop track."""

from __future__ import annotations

import json
import re
import tomllib
import unittest
from pathlib import Path

from adaptive_runner.config import default_keymap

ROOT = Path(__file__).resolve().parent.parent
DESKTOP = ROOT / "desktop"
SRC_TAURI = DESKTOP / "src-tauri"


class TestTauriV2ContractParity(unittest.TestCase):
    def test_phase_07_to_12_contracts_exist(self) -> None:
        expected_contracts = [
            "harness/build/phase-07-modern-black-ux-design.md",
            "harness/build/phase-08-tauri-v2-core-scaffold.md",
            "harness/build/phase-09-rust-safety-core-io.md",
            "harness/build/phase-10-human-motor-engine.md",
            "harness/build/phase-11-assistant-keyring.md",
            "harness/build/phase-12-windows-packaging-and-tests.md",
        ]
        for rel in expected_contracts:
            self.assertTrue((ROOT / rel).is_file(), f"Missing contract: {rel}")

    def test_desktop_manifests_are_valid_and_aligned(self) -> None:
        pkg = json.loads((DESKTOP / "package.json").read_text(encoding="utf-8"))
        tauri_conf = json.loads((SRC_TAURI / "tauri.conf.json").read_text(encoding="utf-8"))
        cargo = tomllib.loads((SRC_TAURI / "Cargo.toml").read_text(encoding="utf-8"))

        self.assertEqual(pkg["version"], tauri_conf["version"])
        self.assertEqual(pkg["version"], cargo["package"]["version"])
        self.assertEqual(tauri_conf["build"]["devUrl"], "http://localhost:1420")
        self.assertIn("nsis", tauri_conf["bundle"]["targets"])
        self.assertIn("msi", tauri_conf["bundle"]["targets"])
        self.assertEqual(tauri_conf["app"]["windows"][0]["backgroundColor"], "#0A0A0B")

    def test_frontend_ipc_commands_match_rust_handler_registry(self) -> None:
        client_src = (DESKTOP / "src/ipc/client.ts").read_text(encoding="utf-8")
        lib_src = (SRC_TAURI / "src/lib.rs").read_text(encoding="utf-8")

        invoked = set(re.findall(r'invoke<[^>]+>\(\s*"([a-z0-9_]+)"', client_src))
        registered = set(re.findall(r"commands::([a-z0-9_]+)", lib_src))

        self.assertTrue(invoked, "No IPC commands found in desktop/src/ipc/client.ts")
        missing = invoked - registered
        self.assertEqual(missing, set(), f"Unregistered frontend IPC commands: {sorted(missing)}")

    def test_python_default_keymap_fields_match_rust_rules_struct(self) -> None:
        py_fields = set(default_keymap().to_mapping().keys()) | {"input_rules"}
        rust_rules = ((ROOT / "crates/adaptive-core/src/rules.rs")).read_text(encoding="utf-8")
        for field in py_fields:
            self.assertIn(f"pub {field}:", rust_rules, f"Rust KeymapConfig missing field: {field}")

    def test_rust_core_modules_and_integration_tests_exist(self) -> None:
        required_rs = [
            "capabilities/default.json",
            "src/lib.rs",
            "src/main.rs",
            "src/project_store.rs",
            "src/win32_io.rs",
            "src/platform_io.rs",
            "src/hid_usage.rs",
            "src/hid_bridge.rs",
            "src/raw_input_guard.rs",
            "src/motor.rs",
            "src/llm.rs",
            "src/runner.rs",
            "src/vision_adapter.rs",
            "src/commands.rs",
            "tests/e2e_safety_and_motor.rs",
        ]
        for rel in required_rs:
            path = SRC_TAURI / rel
            self.assertTrue(path.is_file(), f"Missing Rust file: {rel}")
            self.assertGreater(path.stat().st_size, 60, f"Rust file unexpectedly empty: {rel}")
        for core_rel in ["rules.rs", "authority.rs", "integrity.rs", "telemetry_adapter.rs", "provenance.rs", "arlog_store.rs"]:
            cpath = ROOT / "crates/adaptive-core/src" / core_rel
            self.assertTrue(cpath.is_file(), f"Missing adaptive-core file: {core_rel}")
            self.assertGreater(cpath.stat().st_size, 60)
        self.assertTrue(
            (ROOT / "harness/context/ar-hub-protocol.md").is_file(),
            "Missing AR Hub 3-subsystem protocol specification",
        )

    def test_windows_release_script_runs_cargo_test_before_bundle(self) -> None:
        script = (DESKTOP / "scripts/build_windows_release.ps1").read_text(encoding="utf-8")
        cargo_pos = script.find("cargo test")
        build_pos = script.find("tauri build")
        self.assertNotEqual(cargo_pos, -1, "Release script must run cargo test")
        self.assertNotEqual(build_pos, -1, "Release script must run tauri build")
        self.assertLess(cargo_pos, build_pos, "cargo test must run before tauri build")

    def test_cross_platform_native_io_feature_and_linux_script(self) -> None:
        cargo = tomllib.loads((SRC_TAURI / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertIn("native-io", cargo.get("features", {}))
        self.assertIn("dep:enigo", cargo["features"]["native-io"])
        self.assertIn("dep:rdev", cargo["features"]["native-io"])
        self.assertIn("hardware-hid", cargo.get("features", {}))
        self.assertIn("dep:serialport", cargo["features"]["hardware-hid"])
        linux_script = (DESKTOP / "scripts/verify_linux.sh").read_text(encoding="utf-8")
        self.assertIn("cargo test", linux_script)
        self.assertIn("--features native-io", linux_script)


if __name__ == "__main__":
    unittest.main()
