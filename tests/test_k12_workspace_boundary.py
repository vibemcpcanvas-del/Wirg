"""K-12 Cargo Workspace & Hexagonal Core boundary contract tests."""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class TestK12WorkspaceBoundary(unittest.TestCase):
    def test_root_workspace_declares_core_and_desktop(self) -> None:
        ws = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        self.assertIn("[workspace]", ws)
        self.assertIn('"crates/adaptive-core"', ws)
        self.assertIn('"desktop/src-tauri"', ws)

    def test_adaptive_core_has_zero_os_or_gui_dependencies(self) -> None:
        core_toml = (ROOT / "crates/adaptive-core/Cargo.toml").read_text(encoding="utf-8")
        for forbidden in ("tauri", "enigo", "rdev", "serialport", "keyring", "reqwest", "windows-sys"):
            self.assertNotIn(forbidden, core_toml, f"adaptive-core must not depend on {forbidden}")

    def test_tauri_reexports_all_six_core_modules(self) -> None:
        lib_rs = (ROOT / "desktop/src-tauri/src/lib.rs").read_text(encoding="utf-8")
        for mod in ("arlog_store", "authority", "integrity", "provenance", "rules", "telemetry_adapter"):
            self.assertIn(f"pub use adaptive_core::{mod};", lib_rs)


if __name__ == "__main__":
    unittest.main()
