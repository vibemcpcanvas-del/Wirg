"""Phase 14 contract, parity, and FailSafeMotorPolicy tests for Adaptive Runner v3.0 Phase B."""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

from tests.test_phase13_motor_v3_phase_a import check_balanced_delimiters

ROOT = Path(__file__).resolve().parent.parent
SRC_TAURI = ROOT / "desktop" / "src-tauri" / "src"


class TestPhase14MotorV3PhaseB(unittest.TestCase):
    def test_phase_14_deliverables_exist_and_are_registered(self) -> None:
        required = [
            "harness/build/phase-14-motor-v3-phase-b.md",
            "desktop/src-tauri/src/motor_onnx.rs",
            "adaptive_runner/train_mtpp.py",
            "scripts/export_mtpp_artifact.py",
        ]
        for rel in required:
            self.assertTrue((ROOT / rel).is_file(), f"Missing Phase 14 deliverable: {rel}")

        lib_text = (SRC_TAURI / "lib.rs").read_text(encoding="utf-8")
        self.assertIn("pub mod motor_onnx;", lib_text)
        check_balanced_delimiters(SRC_TAURI / "motor_onnx.rs")

    def test_failsafe_policy_symbols_present_in_motor_onnx(self) -> None:
        src = (SRC_TAURI / "motor_onnx.rs").read_text(encoding="utf-8")
        for sym in [
            "pub struct NeuralPolicyManifest",
            "pub struct GruMixLogNormWeights",
            "pub struct PureRustMtppBackend",
            "pub struct FailSafeMotorPolicy",
            "MTPP_COLD_START_MIN_SAMPLES",
            "MTPP_LATENCY_BUDGET_US",
        ]:
            self.assertIn(sym, src, f"Missing Phase B symbol in motor_onnx.rs: {sym}")

    def test_train_mtpp_and_export_gates_pass(self) -> None:
        for cmd in [
            [sys.executable, "-m", "adaptive_runner.train_mtpp", "--self-check"],
            [sys.executable, str(ROOT / "scripts" / "export_mtpp_artifact.py"), "--self-check"],
        ]:
            res = subprocess.run(cmd, cwd=str(ROOT), capture_output=True, text=True, check=False)
            self.assertEqual(res.returncode, 0, f"Command failed {cmd}:\n{res.stdout}\n{res.stderr}")


if __name__ == "__main__":
    unittest.main()
