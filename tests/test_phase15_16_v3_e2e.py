"""Phase 15-16: Runtime verification gate for self-calibration worker & atomic rollback."""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class TestPhase15And16V3Final(unittest.TestCase):
    def test_self_calibration_worker_passes_atomic_promotion_and_rollback(self) -> None:
        res = subprocess.run(
            [sys.executable, "scripts/self_calibrate_v3.py", "--self-check"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(res.returncode, 0, f"self_calibrate_v3 failed:\n{res.stdout}\n{res.stderr}")


if __name__ == "__main__":
    unittest.main()
