"""Phase 21-25 (v3.4.0): 3-Way Contract Parity, CSP Alignment & Live Python Runtime Gates."""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

import numpy as np

from adaptive_runner.llm_chat import BlueprintChatEngine
from adaptive_runner.train_mtpp import GruMixLogNormModel

ROOT = Path(__file__).resolve().parent.parent
SRC_TAURI = ROOT / "desktop" / "src-tauri"
RUST_SRC = SRC_TAURI / "src"
TS_SRC = ROOT / "desktop" / "src"


class TestPhase21To25V34Hardening(unittest.TestCase):
    def test_openapi_rust_ts_three_way_parity_zero_drift(self) -> None:
        spec = json.loads((ROOT / "docs" / "openapi-v3.3.json").read_text(encoding="utf-8"))
        lib_rs = (RUST_SRC / "lib.rs").read_text(encoding="utf-8")
        client_ts = (TS_SRC / "ipc" / "client.ts").read_text(encoding="utf-8")

        for path_key, methods in spec["paths"].items():
            for _method, op in methods.items():
                op_id = op["operationId"]
                self.assertIn(
                    f"commands::{op_id}",
                    lib_rs,
                    f"OpenAPI operationId `{op_id}` ({path_key}) not registered in lib.rs",
                )

        schemas = spec["components"]["schemas"]
        for name in ("CollectorStatusResponse", "HubHealthResponse"):
            req_fields = set(schemas[name]["required"])
            m = re.search(rf"export interface {name}\s*\{{([^}}]+)\}}", client_ts)
            self.assertIsNotNone(m, f"Missing TS interface {name}")
            assert m is not None
            ts_fields = set(re.findall(r"^\s*([a-zA-Z0-9_]+)\??\s*:", m.group(1), re.M))
            self.assertTrue(req_fields.issubset(ts_fields), f"Missing TS fields: {req_fields - ts_fields}")

    def test_strict_csp_and_3_4_0_manifest_alignment(self) -> None:
        tauri_conf = json.loads((SRC_TAURI / "tauri.conf.json").read_text(encoding="utf-8"))
        cargo_toml = (SRC_TAURI / "Cargo.toml").read_text(encoding="utf-8")
        csp = tauri_conf["app"]["security"]["csp"]
        self.assertIsInstance(csp, str)
        self.assertIn("default-src 'self'", csp)
        self.assertEqual(tauri_conf["version"], "3.4.0")
        self.assertIn('version = "3.4.0"', cargo_toml)

    def test_python_live_nan_rejection_and_brace_in_string_extraction(self) -> None:
        # RT-28: NaN weight must raise ValueError
        model = GruMixLogNormModel.init_prior(2026)
        model.tim2_b[0] = np.float32("nan")
        with self.assertRaises(ValueError):
            GruMixLogNormModel.from_armtpp_bytes(model.to_armtpp_bytes())

        # RT-29: literal `}` inside JSON string must not truncate
        raw = '{"explanation": "닫는 괄호 } 테스트 설명입니다.", "commands": []}'
        extracted = BlueprintChatEngine._extract_json(raw)
        parsed = json.loads(extracted)
        self.assertEqual(parsed["commands"], [])
        self.assertIn("}", parsed["explanation"])


if __name__ == "__main__":
    unittest.main()
