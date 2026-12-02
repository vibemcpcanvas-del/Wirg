"""3-Way Contract Parity & Fail-Closed Security Hardening Tests (v3.4.0 Hybrid)."""

from __future__ import annotations

import http.server
import json
import re
import tempfile
import threading
import unittest
from pathlib import Path

from adaptive_runner.config import KeymapConfig
from adaptive_runner.llm_chat import BlueprintChatEngine
from adaptive_runner.project_store import ProjectStore
from adaptive_runner.vision_bridge import HttpWatcherGateAdapter
from tests.test_phase13_motor_v3_phase_a import check_balanced_delimiters

ROOT = Path(__file__).resolve().parent.parent


class _RedirectToMetadataHandler(http.server.BaseHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:  # noqa: A003
        return

    def do_GET(self) -> None:  # noqa: N802
        self.send_response(302)
        self.send_header("Location", "http://169.254.169.254/latest/meta-data")
        self.end_headers()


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
        lib_rs = (ROOT / "desktop/src-tauri/src/lib.rs").read_text(encoding="utf-8")
        registered = set(re.findall(r"commands::([a-z0-9_]+)", lib_rs))

        # All 11 OpenAPI paths must bind to registered commands and define 200 JSON schemas
        paths = spec["paths"]
        self.assertEqual(len(paths), 11)
        for path_key, methods in paths.items():
            for method, op in methods.items():
                self.assertIn(op["operationId"], registered)
                resp_200 = op["responses"]["200"]
                self.assertIn("content", resp_200, f"Missing 200 schema at {method.upper()} {path_key}")
                self.assertIn("application/json", resp_200["content"])

        schemas = spec["components"]["schemas"]
        hub_rs = (ROOT / "desktop/src-tauri/src/hub_contract.rs").read_text(encoding="utf-8")
        for struct_name in ("CollectorStatusResponse", "HubHealthResponse"):
            m = re.search(rf"pub struct {struct_name}\s*\{{([^}}]*)\}}", hub_rs, re.S)
            self.assertIsNotNone(m, f"Missing Rust struct {struct_name}")
            assert m is not None
            rust_fields = set(re.findall(r"pub\s+(\w+)\s*:", m.group(1)))
            openapi_fields = set(schemas[struct_name]["properties"].keys())
            self.assertEqual(
                rust_fields,
                openapi_fields,
                f"OpenAPI vs Rust field drift on {struct_name}: {rust_fields ^ openapi_fields}",
            )

        self.assertEqual(
            schemas["CollectorStatusResponse"]["properties"]["state"]["enum"],
            ["off", "collecting", "auto_paused_converged"],
        )

        client_ts = (ROOT / "desktop/src/ipc/client.ts").read_text(encoding="utf-8")
        for schema_name, schema_def in schemas.items():
            if schema_name == "PromoteCalibrationRequest":
                continue
            req_fields = set(schema_def.get("required", ()))
            m = re.search(rf"export interface {re.escape(schema_name)}\s*\{{([^}}]+)\}}", client_ts)
            self.assertIsNotNone(m, f"Missing flat TS interface for OpenAPI schema {schema_name}")
            assert m is not None
            ts_fields = set(re.findall(r"^\s*([a-zA-Z0-9_]+)\??\s*:", m.group(1), re.M))
            self.assertTrue(
                req_fields.issubset(ts_fields),
                f"Schema {schema_name} missing TS fields: {req_fields - ts_fields}",
            )

    def test_vision_bridge_blocks_non_loopback_and_redirect_ssrf(self) -> None:
        bad_urls = [
            "http://localhost.attacker.example:8000",
            "http://169.254.169.254/latest/meta-data",
            "http://127.0.0.1.evil.com",
            "http://0.0.0.0:8000",
            "http://127.0.0.2:8000",
            "http://[::ffff:127.0.0.1]:8000",
            "http://localhost.:8000",
            "http://user:pass@127.0.0.1:8000",
            "http://127.0.0.1:8000?redirect=1",
            "http://127.0.0.1:8000#frag",
            "http://127.0.0.1:8000\\@evil.com",
            "file:///etc/passwd",
            "ftp://127.0.0.1:21",
        ]
        for url in bad_urls:
            with self.assertRaises(ValueError, msg=f"Should reject non-loopback URL: {url}"):
                HttpWatcherGateAdapter(base_url=url)

        for ok_url in ("http://127.0.0.1:8000", "http://localhost:8000", "http://[::1]:8000"):
            adapter = HttpWatcherGateAdapter(base_url=ok_url)
            self.assertEqual(adapter.base_url, ok_url)

        # Verify ProxyHandler is explicitly disabled (empty proxies dict) on _NO_REDIRECT_OPENER
        from adaptive_runner.vision_bridge import _NO_REDIRECT_OPENER
        import urllib.request

        proxy_handlers = [h for h in _NO_REDIRECT_OPENER.handlers if isinstance(h, urllib.request.ProxyHandler)]
        for handler in proxy_handlers:
            self.assertEqual(handler.proxies, {})

        # Verify loopback HTTP 302 redirect to external metadata IP is blocked Fail-Closed
        srv = http.server.HTTPServer(("127.0.0.1", 0), _RedirectToMetadataHandler)
        port = srv.server_address[1]
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            adapter = HttpWatcherGateAdapter(base_url=f"http://127.0.0.1:{port}", timeout_seconds=2.0)
            with self.assertRaises(ValueError):
                adapter.probe_status()
            decision = adapter.evaluate_gate()
            self.assertTrue(decision.halt)
            self.assertIn("redirects are disabled", decision.reason)
        finally:
            srv.shutdown()
            srv.server_close()

    def test_cross_language_keymap_project_store_and_chat_restore(self) -> None:
        km = KeymapConfig.from_mapping(
            {
                "action_keys": {
                    "TELEPORT": "q",
                    "BATTERY": "1",
                    "SNACK": "3",
                    "REST": "r",
                    "SHOWBOAT": "s",
                    "TURN_BACK": "DOWN",
                    "TURN_LEFT": "LEFT",
                    "TURN_RIGHT": "RIGHT",
                },
                "state_vars": [{"name": "phase", "initial": 0}],
                "behavior_rules": [{"id": "r1"}],
            }
        )
        dumped = km.to_mapping()
        self.assertEqual(dumped["state_vars"], [{"name": "phase", "initial": 0}])
        self.assertEqual(dumped["behavior_rules"], [{"id": "r1"}])

        with tempfile.TemporaryDirectory() as td:
            ws = Path(td)
            ps = ProjectStore(ws)
            proj = ps.create_project("Hybrid Test")
            proj.settings["assistant_model"] = "gemini-3-8-flash"
            proj.context_memory["rolling_summary"] = "verified"
            ps.save_project(proj)
            reloaded = ps.load_project(proj.meta.project_id)
            self.assertEqual(reloaded.settings["assistant_model"], "gemini-3-8-flash")
            self.assertEqual(reloaded.context_memory["rolling_summary"], "verified")

            eng = BlueprintChatEngine(workspace=ws)
            eng.restore_history([{"role": "user", "text": "hello from UI"}])
            self.assertEqual(eng._history[0].content, "hello from UI")

    def test_modified_rust_files_have_balanced_delimiters(self) -> None:
        for rel in (
            "crates/adaptive-core/src/rules.rs",
            "crates/adaptive-core/src/self_calibrate.rs",
            "desktop/src-tauri/src/commands.rs",
            "desktop/src-tauri/src/habit_profiler.rs",
            "desktop/src-tauri/src/motor.rs",
        ):
            check_balanced_delimiters(ROOT / rel)


if __name__ == "__main__":
    unittest.main()
