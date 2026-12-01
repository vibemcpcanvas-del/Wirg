"""Phase 17–20 (v3.3) contract, OpenAPI 3.1 lint, provenance, and Hub UI parity tests."""

from __future__ import annotations

import json
import unittest
from pathlib import Path

from tests.test_phase13_motor_v3_phase_a import check_balanced_delimiters

ROOT = Path(__file__).resolve().parent.parent
SRC_TAURI = ROOT / "desktop" / "src-tauri"


class TestPhase17To20V33Hub(unittest.TestCase):
    def test_v33_deliverables_and_roadmap_exist(self) -> None:
        required = [
            "harness/build/phase-17-20-v3.3-hub-roadmap.md",
            "crates/adaptive-core/src/provenance.rs",
            "desktop/src-tauri/src/security_io.rs",
            "desktop/src-tauri/src/rt_affinity.rs",
            "desktop/src-tauri/src/hub_contract.rs",
            "docs/openapi-v3.3.json",
            "desktop/src/components/HubControlStrip.tsx",
        ]
        for rel in required:
            self.assertTrue((ROOT / rel).is_file(), f"Missing v3.3 deliverable: {rel}")

    def test_all_v33_rust_modules_balanced_and_registered(self) -> None:
        for rel in [
            "src/security_io.rs",
            "src/rt_affinity.rs",
            "src/hub_contract.rs",
            "src/habit_profiler.rs",
            "src/runner.rs",
            "src/commands.rs",
            "src/lib.rs",
            "tests/e2e_safety_and_motor.rs",
        ]:
            check_balanced_delimiters(SRC_TAURI / rel)
        check_balanced_delimiters(ROOT / "crates/adaptive-core/src/provenance.rs")

        lib_src = (SRC_TAURI / "src/lib.rs").read_text(encoding="utf-8")
        for mod in ["pub use adaptive_core::provenance;", "pub mod security_io;", "pub mod rt_affinity;", "pub mod hub_contract;"]:
            self.assertIn(mod, lib_src)
        for cmd in ["commands::collector_start", "commands::collector_pause", "commands::collector_status", "commands::hub_health"]:
            self.assertIn(cmd, lib_src)

    def test_hub_control_strip_is_mounted_in_app_tsx(self) -> None:
        app_src = (ROOT / "desktop/src/App.tsx").read_text(encoding="utf-8")
        self.assertIn('import { HubControlStrip } from "./components/HubControlStrip"', app_src)
        self.assertIn("<HubControlStrip", app_src)

    def test_openapi_v33_spec_valid_and_all_responses_have_descriptions(self) -> None:
        spec = json.loads((ROOT / "docs/openapi-v3.3.json").read_text(encoding="utf-8"))
        self.assertEqual(spec.get("openapi"), "3.1.0")
        paths = spec.get("paths", {})
        for expected_path in [
            "/v1/hub/health",
            "/v1/collector/start",
            "/v1/collector/pause",
            "/v1/collector/status",
            "/v1/runner/arm",
            "/v1/runner/disarm",
            "/v1/motor/policy",
            "/v1/calibration/promote",
        ]:
            self.assertIn(expected_path, paths, f"Missing OpenAPI path: {expected_path}")

        # Enforce Track 1 lint rule: every response object must have a non-empty `description`.
        for path_key, methods in paths.items():
            for method, op in methods.items():
                for status_code, resp in op.get("responses", {}).items():
                    desc = resp.get("description", "")
                    self.assertTrue(
                        isinstance(desc, str) and desc.strip(),
                        f"Empty OpenAPI response description at {method.upper()} {path_key} [{status_code}]",
                    )


if __name__ == "__main__":
    unittest.main()
