"""Phase 14: Runtime verification gate for MTPP trainer & ONNX/ARMT export."""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class TestPhase14MotorV3PhaseB(unittest.TestCase):
    def test_train_mtpp_and_export_gates_pass(self) -> None:
        for cmd in (
            [sys.executable, "-m", "adaptive_runner.train_mtpp", "--self-check"],
            [sys.executable, "scripts/export_mtpp_artifact.py", "--self-check"],
        ):
            res = subprocess.run(cmd, cwd=str(ROOT), capture_output=True, text=True, check=False)
            self.assertEqual(res.returncode, 0, f"Command failed {cmd}:\n{res.stdout}\n{res.stderr}")


if __name__ == "__main__":
    unittest.main()
