"""Phase 21–25 (v3.4.0) Red-Team Hardening, 3-Way IPC/OpenAPI/TS Parity & Live Regression Suite."""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

import numpy as np

from adaptive_runner.llm_chat import BlueprintChatEngine
from adaptive_runner.train_mtpp import GruMixLogNormModel
def check_balanced_rust_delimiters(path: Path) -> None:
    text = path.read_text(encoding="utf-8")
    stack: list[str] = []
    pairs = {"(": ")", "[": "]", "{": "}"}
    closers = set(pairs.values())
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        # Line comment
        if ch == "/" and nxt == "/":
            nl = text.find("\n", i)
            i = n if nl == -1 else nl + 1
            continue
        # Block comment
        if ch == "/" and nxt == "*":
            end = text.find("*/", i + 2)
            i = n if end == -1 else end + 2
            continue
        # Raw string r#"..."#
        if ch == "r" and nxt in ('"', "#"):
            j = i + 1
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                end_tok = '"' + ("#" * hashes)
                end = text.find(end_tok, j + 1)
                i = n if end == -1 else end + len(end_tok)
                continue
        # Standard string literal
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    i += 1
                    break
                i += 1
            continue
        # Rust char literal `'x'` or `'\x'` (distinguished from lifetime `'a`)
        if ch == "'":
            if i + 2 < n and text[i + 1] != "\\" and text[i + 2] == "'":
                i += 3
                continue
            if i + 3 < n and text[i + 1] == "\\" and text[i + 3] == "'":
                i += 4
                continue
            i += 1
            continue
        if ch in pairs:
            stack.append(pairs[ch])
        elif ch in closers:
            if not stack or stack[-1] != ch:
                raise AssertionError(f"Unbalanced delimiter {ch!r} in {path.name} near offset {i}")
            stack.pop()
        i += 1
    if stack:
        raise AssertionError(f"Unclosed delimiters {stack} in {path.name}")

ROOT = Path(__file__).resolve().parent.parent
SRC_TAURI = ROOT / "desktop" / "src-tauri"
RUST_SRC = SRC_TAURI / "src"
TS_SRC = ROOT / "desktop" / "src"


class TestPhase21To25V34Hardening(unittest.TestCase):
    def test_all_25_rust_files_have_balanced_delimiters_and_zero_try_lock_drops(self) -> None:
        rs_files = sorted(list(RUST_SRC.glob("*.rs")) + list((ROOT / "crates" / "adaptive-core" / "src").glob("*.rs")))
        self.assertGreaterEqual(len(rs_files), 25)
        for rs in rs_files:
            check_balanced_rust_delimiters(rs)
        win32_io = (RUST_SRC / "win32_io.rs").read_text(encoding="utf-8")
        self.assertNotIn("HOOK_SIGNAL_TX.try_lock()", win32_io)
        self.assertIn("SAFETY_SIGNAL_TX", win32_io)
        self.assertIn("std::panic::catch_unwind", win32_io)

    def test_openapi_rust_ts_three_way_parity_zero_drift(self) -> None:
        spec = json.loads((ROOT / "docs" / "openapi-v3.3.json").read_text(encoding="utf-8"))
        lib_rs = (RUST_SRC / "lib.rs").read_text(encoding="utf-8")
        client_ts = (TS_SRC / "ipc" / "client.ts").read_text(encoding="utf-8")

        # Every OpenAPI operationId must be registered in Rust lib.rs
        for path_key, methods in spec["paths"].items():
            for method, op in methods.items():
                op_id = op["operationId"]
                self.assertIn(
                    f"commands::{op_id}",
                    lib_rs,
                    f"OpenAPI operationId {op_id} ({method} {path_key}) missing from lib.rs",
                )

        # HubHealthResponse required fields in OpenAPI must all exist in TS client.ts
        req_fields = set(spec["components"]["schemas"]["HubHealthResponse"]["required"])
        m = re.search(r"export interface HubHealthResponse\s*\{([^}]+)\}", client_ts)
        self.assertIsNotNone(m)
        ts_fields = set(re.findall(r"^\s*([a-zA-Z0-9_]+)\s*:", m.group(1), re.M))
        self.assertTrue(req_fields.issubset(ts_fields), f"Missing TS fields: {req_fields - ts_fields}")

    def test_strict_csp_and_3_4_0_manifest_alignment(self) -> None:
        tauri_conf = json.loads((SRC_TAURI / "tauri.conf.json").read_text(encoding="utf-8"))
        cargo_toml = (SRC_TAURI / "Cargo.toml").read_text(encoding="utf-8")
        csp = tauri_conf["app"]["security"]["csp"]
        self.assertIsInstance(csp, str)
        self.assertIn("default-src 'self'", csp)
        self.assertEqual(tauri_conf["version"], "3.4.0")
        self.assertIn('version = "3.4.0"', cargo_toml)

    def test_rt_hardening_invariants_across_rust_and_ts(self) -> None:
        prov_rs = ((ROOT / "crates" / "adaptive-core" / "src" / "provenance.rs")).read_text(encoding="utf-8")
        self.assertIn("DRAINING_WATCHDOG_MS", prov_rs)
        self.assertIn("pub fn admit_mouse_event", prov_rs)
        self.assertIn("pub fn effective_state", prov_rs)

        runner_rs = (RUST_SRC / "runner.rs").read_text(encoding="utf-8")
        self.assertIn("pub fn monotonic_secs()", runner_rs)
        self.assertIn("admit_and_record_mouse_event", runner_rs)
        self.assertIn("PressedKeyLedger", runner_rs)
        self.assertIn("EventTimelineScheduler", runner_rs)

        hid_rs = (RUST_SRC / "hid_bridge.rs").read_text(encoding="utf-8")
        self.assertNotIn("fn is_connected(&self) -> bool {\n        true\n    }", hid_rs)
        self.assertIn("alive: AtomicBool", hid_rs)

        motor_rs = (RUST_SRC / "motor.rs").read_text(encoding="utf-8")
        self.assertIn("missing required artifact_sha256", motor_rs)

        app_tsx = (TS_SRC / "App.tsx").read_text(encoding="utf-8")
        self.assertIn("let disposed = false;", app_tsx)
        self.assertIn("applySnapshotFenced", app_tsx)
        self.assertIn("getPlatformCapabilities", app_tsx)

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
