"""End-to-end contract & live HTTP/SSE parity tests enforcing `API_SPEC.md`."""

from __future__ import annotations

import hashlib
import json
import re
import struct
import tempfile
import threading
import unittest
import urllib.error
import urllib.request
from pathlib import Path

from adaptive_runner.config import load_keymap
from adaptive_runner.http_bridge import create_http_bridge_server
from adaptive_runner.llm_chat import BlueprintChatEngine
from adaptive_runner.project_store import ProjectStore
from tests.test_phase13_motor_v3_phase_a import check_balanced_delimiters

ROOT = Path(__file__).resolve().parent.parent


class TestApiSpecParity(unittest.TestCase):
    def test_spec_and_tasks_checklist_complete(self) -> None:
        self.assertTrue((ROOT / "API_SPEC.md").is_file())
        tasks_md = (ROOT / "TASKS.md").read_text(encoding="utf-8")
        unchecked = re.findall(r"^- \[ \] \*\*Task \d+", tasks_md, flags=re.M)
        checked = re.findall(r"^- \[x\] \*\*Task \d+", tasks_md, flags=re.M)
        self.assertEqual(unchecked, [], f"Unfinished tasks remain: {unchecked}")
        self.assertEqual(len(checked), 8)

    def test_fifty_command_bidirectional_parity_across_ts_rust_and_bridges(self) -> None:
        client_src = (ROOT / "desktop/src/ipc/client.ts").read_text(encoding="utf-8")
        lib_src = (ROOT / "desktop/src-tauri/src/lib.rs").read_text(encoding="utf-8")
        rust_http_src = (ROOT / "desktop/src-tauri/src/http_bridge.rs").read_text(encoding="utf-8")
        py_http_src = (ROOT / "adaptive_runner/http_bridge.py").read_text(encoding="utf-8")

        ts_cmds = set(re.findall(r'invoke<[^>]+>\(\s*"([a-z0-9_]+)"', client_src))
        rust_cmds = set(re.findall(r"commands::([a-z0-9_]+)", lib_src))
        rust_http_cmds = set(re.findall(r'"([a-z0-9_]+)"\s*=>', rust_http_src))
        py_http_cmds = set(re.findall(r'cmd == "([a-z0-9_]+)"', py_http_src))

        self.assertEqual(len(rust_cmds), 50)
        self.assertEqual(ts_cmds, rust_cmds, f"TS vs Rust mismatch: {ts_cmds ^ rust_cmds}")
        self.assertTrue(rust_cmds.issubset(rust_http_cmds), f"Missing in Rust HTTP bridge: {rust_cmds - rust_http_cmds}")
        self.assertEqual(py_http_cmds, rust_cmds, f"Python HTTP bridge mismatch: {py_http_cmds ^ rust_cmds}")

    def test_all_modified_rust_files_have_balanced_delimiters(self) -> None:
        for rel in (
            "crates/adaptive-core/src/rules.rs",
            "crates/adaptive-core/src/self_calibrate.rs",
            "desktop/src-tauri/src/commands.rs",
            "desktop/src-tauri/src/habit_profiler.rs",
            "desktop/src-tauri/src/http_bridge.rs",
            "desktop/src-tauri/src/lib.rs",
            "desktop/src-tauri/src/motor.rs",
        ):
            check_balanced_delimiters(ROOT / rel)

    def test_openapi_schemas_match_api_spec_contracts(self) -> None:
        spec = json.loads((ROOT / "docs/openapi-v3.3.json").read_text(encoding="utf-8"))
        lib_src = (ROOT / "desktop/src-tauri/src/lib.rs").read_text(encoding="utf-8")
        registered = set(re.findall(r"commands::([a-z0-9_]+)", lib_src))

        paths = spec["paths"]
        self.assertEqual(len(paths), 11)
        for path_key, methods in paths.items():
            for method, op in methods.items():
                self.assertIn(op["operationId"], registered)
                resp_200 = op["responses"]["200"]
                self.assertIn("content", resp_200, f"Missing 200 schema at {method.upper()} {path_key}")
                self.assertIn("application/json", resp_200["content"])

        schemas = spec["components"]["schemas"]
        self.assertEqual(
            schemas["CollectorStatusResponse"]["properties"]["state"]["enum"],
            ["off", "collecting", "auto_paused_converged"],
        )
        self.assertIn("rotated_archive_count", schemas["CollectorStatusResponse"]["required"])
        self.assertIn("state_seq", schemas["CollectorStatusResponse"]["required"])
        self.assertIn("state_seq", schemas["HubHealthResponse"]["required"])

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

    def test_live_end_to_end_calibration_rollback_drift_and_diagnostics(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            ws = Path(td)
            srv = create_http_bridge_server(ws, host="127.0.0.1", port=0)
            port = srv.server_address[1]
            threading.Thread(target=srv.serve_forever, daemon=True).start()
            try:
                def rpc(cmd: str, payload: dict | None = None) -> object:
                    req = urllib.request.Request(
                        f"http://127.0.0.1:{port}/api/ipc/{cmd}",
                        data=json.dumps(payload or {}).encode("utf-8"),
                        headers={"Content-Type": "application/json"},
                        method="POST",
                    )
                    with urllib.request.urlopen(req, timeout=4) as r:
                        return json.loads(r.read().decode("utf-8"))

                # Ingest 24 verified human keystrokes with DOM special codes
                for i in range(24):
                    rpc(
                        "ingest_habit_key_sample",
                        {
                            "sample": {
                                "key": "ArrowUp" if i % 2 == 0 else "KeyD",
                                "prev_key": "KeyD" if i % 2 == 0 else "ArrowUp",
                                "dwell_ms": 62.0 + (i % 5),
                                "flight_ms": 220.0 + (i % 7) * 3.0,
                            }
                        },
                    )

                drift = rpc("check_calibration_drift")
                assert isinstance(drift, dict)
                self.assertEqual(drift["status"], "stable")
                self.assertEqual(drift["baseline_n"], 12)
                self.assertEqual(drift["candidate_n"], 12)

                # Run native calibration twice so `.prev` backup exists, then rollback
                cal1 = rpc("run_native_calibration")
                assert isinstance(cal1, dict)
                self.assertEqual(cal1["human_samples_used"], 24)
                self.assertEqual(len(cal1["artifact_sha256"]), 64)

                # Promote custom verified ARMT v1 artifact
                custom_blob = b"ARMT" + struct.pack("<II", 1, 74_616) + (struct.pack("<f", -2.1) * 74_616)
                custom_sha = hashlib.sha256(custom_blob).hexdigest()
                custom_path = ws / "custom.armtpp"
                custom_path.write_bytes(custom_blob)
                custom_manifest = json.dumps(
                    {
                        "architecture": "gru_mixlognorm_h64_l2_k8",
                        "param_count": 74_616,
                        "precision": "fp32",
                        "artifact_sha256": custom_sha,
                        "min_samples_required": 50,
                        "user_film_embedding": [0.0] * 16,
                        "lora_merged": False,
                    }
                )
                stats_after_promote = rpc(
                    "promote_calibration_artifact",
                    {"artifactPath": str(custom_path), "manifestJson": custom_manifest},
                )
                assert isinstance(stats_after_promote, dict)
                self.assertIn("neural_calls", stats_after_promote)

                # Rollback to cal1 (.prev)
                stats_after_rb = rpc("rollback_calibration_artifact")
                assert isinstance(stats_after_rb, dict)
                restored_manifest = json.loads((ws / ".adaptive-runner/models/manifest.json").read_text("utf-8"))
                self.assertEqual(restored_manifest["artifact_sha256"], cal1["artifact_sha256"])

                # Diagnostic endpoints
                traj = rpc("preview_mouse_trajectory", {"targetDx": 120, "targetDy": -45, "durationMs": 160})
                assert isinstance(traj, list) and len(traj) >= 2
                self.assertEqual(sum(s["dx"] for s in traj), 120)
                self.assertEqual(sum(s["dy"] for s in traj), -45)

                override_snap = rpc("trigger_human_override")
                assert isinstance(override_snap, dict)
                self.assertEqual(override_snap["authority_state"], "human_takeover")

                guard_rep = rpc(
                    "evaluate_cadence_guard",
                    {
                        "telemetry": {
                            "intervals": [0.35] * 10,
                            "actions": ["BATTERY"] * 10,
                            "feeder_statuses": ["ok"] * 10,
                            "lock_jitter": [0.001] * 10,
                            "step_jitter": [0.001] * 10,
                            "model_values": [0.5] * 10,
                        }
                    },
                )
                assert isinstance(guard_rep, dict)
                self.assertTrue(guard_rep["trip"])

                # Cross-language persistence check
                active = rpc("get_active_project")
                assert isinstance(active, dict)
                pid = active["meta"]["project_id"]
                _ = load_keymap(ws / ".adaptive-runner/projects" / pid / "keymap.json")
                _ = ProjectStore(ws).load_project(pid)
                _ = BlueprintChatEngine(workspace=ws)
            finally:
                srv.shutdown()
                srv.server_close()


if __name__ == "__main__":
    unittest.main()
