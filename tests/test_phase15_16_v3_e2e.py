"""Phase 15–16 final integration, self-calibration governance, and CI workflow tests."""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

from tests.test_phase13_motor_v3_phase_a import check_balanced_delimiters

ROOT = Path(__file__).resolve().parent.parent
SRC_TAURI = ROOT / "desktop" / "src-tauri"


class TestPhase15And16V3Final(unittest.TestCase):
    def test_phase_15_16_deliverables_exist(self) -> None:
        required = [
            "harness/build/phase-15-16-v3-final-integration.md",
            "scripts/self_calibrate_v3.py",
            "scripts/run_all_v3_gates.py",
            ".github/workflows/ci-motor-v3-gate.yml",
        ]
        for rel in required:
            self.assertTrue((ROOT / rel).is_file(), f"Missing Phase 15-16 deliverable: {rel}")

    def test_all_modified_rust_files_have_balanced_delimiters_and_wired_symbols(self) -> None:
        for rel in [
            "src/motor.rs",
            "src/motor_v3.rs",
            "src/motor_onnx.rs",
            "src/habit_profiler.rs",
            "src/lib.rs",
            "tests/e2e_safety_and_motor.rs",
        ]:
            check_balanced_delimiters(SRC_TAURI / rel)

        motor_src = (SRC_TAURI / "src/motor.rs").read_text(encoding="utf-8")
        self.assertIn("FailSafeMotorPolicy", motor_src)
        self.assertIn("pub fn load_neural_artifact", motor_src)
        self.assertIn("pub fn policy_stats", motor_src)

        hp_src = (SRC_TAURI / "src/habit_profiler.rs").read_text(encoding="utf-8")
        self.assertIn("pub fn atomic_promote", hp_src)
        self.assertIn("pub fn sha256_hex_public", hp_src)

        e2e_src = (SRC_TAURI / "tests/e2e_safety_and_motor.rs").read_text(encoding="utf-8")
        self.assertIn("v3_failsafe_neural_mtpp_cold_to_warm_and_circuit_breaker_e2e", e2e_src)
        self.assertIn("v3_arprof_v2_migration_sha256_tamper_and_atomic_promote_e2e", e2e_src)
        self.assertIn("v3_async_true_rollover_ledger_and_authority_preemption_e2e", e2e_src)

    def test_self_calibration_worker_passes_atomic_promotion_and_rollback(self) -> None:
        res = subprocess.run(
            [sys.executable, str(ROOT / "scripts" / "self_calibrate_v3.py"), "--self-check"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(res.returncode, 0, f"self_calibrate_v3 failed:\n{res.stdout}\n{res.stderr}")


if __name__ == "__main__":
    unittest.main()
