#!/usr/bin/env python3
"""Single-command unified batch verification runner for Adaptive Runner v3.0 (Phases 12–16)."""

from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run_step(name: str, cmd: list[str], cwd: Path = ROOT) -> bool:
    print(f"\n=== [{name}] {' '.join(cmd)} ===")
    res = subprocess.run(cmd, cwd=str(cwd), check=False)
    ok = res.returncode == 0
    print(f"--- [{name}] {'PASS' if ok else 'FAIL'} ---")
    return ok


def main() -> int:
    parser = argparse.ArgumentParser(description="Run all Adaptive Runner v3.0 verification gates")
    parser.add_argument("--with-cargo", action="store_true", help="Also run `cargo test` in desktop/src-tauri")
    parser.add_argument("--with-frontend", action="store_true", help="Also run `npm run build` in desktop/")
    args = parser.parse_args()

    py = sys.executable
    steps: list[tuple[str, list[str], Path]] = [
        ("Workspace Strict", [py, "scripts/verify_workspace.py", "--strict"], ROOT),
        ("Static Magic Audit", [py, "scripts/audit_magic_numbers.py"], ROOT),
        ("Phase 12 IPC Contract", [py, "-m", "unittest", "discover", "-s", "tests", "-p", "test_phase12_tauri_v2_contract.py", "-v"], ROOT),
        ("Phase 13 Motor v3 Phase A", [py, "-m", "unittest", "discover", "-s", "tests", "-p", "test_phase13_motor_v3_phase_a.py", "-v"], ROOT),
        ("Phase 14 Motor v3 Phase B", [py, "-m", "unittest", "discover", "-s", "tests", "-p", "test_phase14_motor_v3_phase_b.py", "-v"], ROOT),
        ("Phase 15-16 Final E2E", [py, "-m", "unittest", "discover", "-s", "tests", "-p", "test_phase15_16_v3_e2e.py", "-v"], ROOT),
        ("Phase 17-20 v3.3 Hub", [py, "-m", "unittest", "discover", "-s", "tests", "-p", "test_phase17_20_v3_3.py", "-v"], ROOT),
        ("Phase 21-25 v3.4 Hardening", [py, "-m", "unittest", "discover", "-s", "tests", "-p", "test_phase21_25_v3_4.py", "-v"], ROOT),
        ("K-12 Workspace Boundary", [sys.executable, "-m", "unittest", "discover", "-s", "tests", "-p", "test_k12_workspace_boundary.py", "-v"], ROOT),
        ("K-13 Native Self-Calibration", [sys.executable, "-m", "unittest", "discover", "-s", "tests", "-p", "test_k13_native_self_calibration.py", "-v"], ROOT),
        ("ISOC Pointer Calibration", [py, "scripts/calibrate_pointer_isoc.py", "--self-check"], ROOT),
        ("Offline Statistical Gate", [py, "scripts/eval_v3_gate.py", "--self-check"], ROOT),
        ("MTPP Trainer Self-Check", [py, "-m", "adaptive_runner.train_mtpp", "--self-check"], ROOT),
        ("MTPP Export G8/G9", [py, "scripts/export_mtpp_artifact.py", "--self-check"], ROOT),
        ("Self-Calibration & Rollback", [py, "scripts/self_calibrate_v3.py", "--self-check"], ROOT),
    ]
    if args.with_frontend:
        steps.append(("Frontend TypeScript Build", ["npm", "run", "build"], ROOT / "desktop"))
    if args.with_cargo:
        steps.append(("Pure Core Cargo Test (adaptive-core)", ["cargo", "test", "-p", "adaptive-core"], ROOT))
        steps.append(("Rust Cargo Test (desktop)", ["cargo", "test"], ROOT / "desktop" / "src-tauri"))

    failed = [name for name, cmd, cwd in steps if not run_step(name, cmd, cwd)]
    print("\n============================================================")
    if failed:
        print(f"[run_all_v3_gates] FAIL ({len(failed)} failed: {', '.join(failed)})")
        return 1
    print(f"[run_all_v3_gates] ALL {len(steps)}/{len(steps)} GATES PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
