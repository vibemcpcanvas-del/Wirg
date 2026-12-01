"""3-Way Contract Parity & Fail-Closed Security Hardening Tests (v3.4.0)."""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

from adaptive_runner.vision_bridge import HttpWatcherGateAdapter

ROOT = Path(__file__).resolve().parent.parent


class TestV34HardeningParity(unittest.TestCase):
    def test_100_percent_rust_to_ts_ipc_command_parity(self) -> None:
        lib_rs = (ROOT / "desktop/src-tauri/src/lib.rs").read_text(encoding="utf-8")
        client_ts = (ROOT / "desktop/src/ipc/client.ts").read_text(encoding="utf-8")

        rust_cmds = set(re.findall(r"commands::([a-z0-9_]+)", lib_rs))
        ts_cmds = set(re.findall(r'invoke(?:<[^>]+>)?\(\s*"([a-z0-9_]+)"', client_ts))

        self.assertGreaterEqual(len(rust_cmds), 50)
        self.assertEqual(
            rust_cmds,
            ts_cmds,
            f"IPC drift detected: rust_only={sorted(rust_cmds - ts_cmds)}, ts_only={sorted(ts_cmds - rust_cmds)}",
        )

    def test_three_way_openapi_rust_ts_schema_parity(self) -> None:
        spec = json.loads((ROOT / "docs/openapi-v3.3.json").read_text(encoding="utf-8"))
        schemas = spec["components"]["schemas"]
        hub_rs = (ROOT / "desktop/src-tauri/src/hub_contract.rs").read_text(encoding="utf-8")

        for struct_name in ("CollectorStatusResponse", "HubHealthResponse"):
            m = re.search(rf"pub struct {struct_name}\s*\{{([^}}]*)\}}", hub_rs, re.S)
            self.assertIsNotNone(m, f"Missing Rust struct {struct_name}")
            rust_fields = set(re.findall(r"pub\s+(\w+)\s*:", m.group(1)))
            openapi_fields = set(schemas[struct_name]["properties"].keys())
            self.assertEqual(
                rust_fields,
                openapi_fields,
                f"OpenAPI vs Rust field drift on {struct_name}: {rust_fields ^ openapi_fields}",
            )

        for required_schema in ("NativeCalibrationReport", "DriftReport"):
            self.assertIn(required_schema, schemas)

    def test_vision_bridge_blocks_non_loopback_ssrf_urls(self) -> None:
        bad_urls = [
            "http://localhost.attacker.example:8000",
            "http://169.254.169.254/latest/meta-data",
            "http://127.0.0.1.evil.com",
            "file:///etc/passwd",
            "ftp://127.0.0.1:21",
        ]
        for url in bad_urls:
            with self.assertRaises(ValueError, msg=f"Should reject non-loopback URL: {url}"):
                HttpWatcherGateAdapter(base_url=url)

        for ok_url in ("http://127.0.0.1:8000", "http://localhost:8000", "http://[::1]:8000"):
            adapter = HttpWatcherGateAdapter(base_url=ok_url)
            self.assertEqual(adapter.base_url, ok_url)

    def test_calibration_promote_and_rollback_fail_closed_invariants(self) -> None:
        cmds_rs = (ROOT / "desktop/src-tauri/src/commands.rs").read_text(encoding="utf-8")
        self.assertIn('artifact_path must have .armtpp extension (Fail-Closed)', cmds_rs)
        self.assertIn('Pre-validate .prev pair BEFORE mutating live model files', cmds_rs)
        self.assertIn('GruMixLogNormWeights::from_bytes(&bytes)', cmds_rs)

    def test_react_error_boundary_wraps_app(self) -> None:
        main_tsx = (ROOT / "desktop/src/main.tsx").read_text(encoding="utf-8")
        self.assertIn("ErrorBoundary", main_tsx)
        self.assertTrue((ROOT / "desktop/src/components/ErrorBoundary.tsx").is_file())


if __name__ == "__main__":
    unittest.main()
