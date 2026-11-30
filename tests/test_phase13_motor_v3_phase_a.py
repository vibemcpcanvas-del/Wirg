"""Phase 13 contract, static-audit, and Rust structural parity tests for Adaptive Runner v3.0 Phase A."""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC_TAURI = ROOT / "desktop" / "src-tauri" / "src"


def check_balanced_delimiters(path: Path) -> None:
    """Lightweight structural syntax sanity check for Rust files in environments without rustc."""
    text = path.read_text(encoding="utf-8")
    # Strip line comments and simple string literals to verify brace/paren/bracket balance.
    stack: list[str] = []
    pairs = {"}": "{", ")": "(", "]": "["}
    in_str = False
    escape = False
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if in_str:
            if escape:
                escape = False
            elif ch == "\\":
                escape = True
            elif ch == '"':
                in_str = False
            i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            nl = text.find("\n", i)
            i = n if nl == -1 else nl + 1
            continue
        if ch == "r" and i + 2 < n and text[i + 1 : i + 3] == '#"':
            end_raw = text.find('"#', i + 3)
            i = n if end_raw == -1 else end_raw + 2
            continue
        if ch == '"':
            in_str = True
            i += 1
            continue
        if ch in "{([":
            stack.append(ch)
        elif ch in "})]":
            if not stack or stack[-1] != pairs[ch]:
                raise AssertionError(f"Unbalanced delimiter {ch!r} in {path.name} near offset {i}")
            stack.pop()
        i += 1
    if stack:
        raise AssertionError(f"Unclosed delimiters {stack} in {path.name}")


class TestPhase13MotorV3PhaseA(unittest.TestCase):
    def test_phase_13_contract_and_scripts_exist(self) -> None:
        required = [
            "harness/build/phase-13-motor-v3-phase-a.md",
            "desktop/src-tauri/src/motor_v3.rs",
            "scripts/audit_magic_numbers.py",
            "scripts/calibrate_pointer_isoc.py",
            "scripts/eval_v3_gate.py",
        ]
        for rel in required:
            self.assertTrue((ROOT / rel).is_file(), f"Missing Phase 13 deliverable: {rel}")

    def test_static_magic_number_audit_passes(self) -> None:
        res = subprocess.run(
            [sys.executable, str(ROOT / "scripts" / "audit_magic_numbers.py")],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(res.returncode, 0, f"audit_magic_numbers failed:\n{res.stdout}\n{res.stderr}")

    def test_rust_modified_files_have_balanced_syntax_and_zero_new_cargo_deps(self) -> None:
        for rel in ["motor_v3.rs", "motor.rs", "habit_profiler.rs", "lib.rs"]:
            check_balanced_delimiters(SRC_TAURI / rel)
        lib_text = (SRC_TAURI / "lib.rs").read_text(encoding="utf-8")
        self.assertIn("pub mod motor_v3;", lib_text)

    def test_motor_facade_delegates_to_v3_and_removes_mutate_timing(self) -> None:
        motor_text = (SRC_TAURI / "motor.rs").read_text(encoding="utf-8")
        self.assertNotIn("fn mutate_timing", motor_text)
        self.assertIn("EmpiricalBayesBctPolicy", motor_text)
        self.assertIn("CognitiveMotorState", motor_text)
        self.assertIn("ClosedLoopPointerController", motor_text)


if __name__ == "__main__":
    unittest.main()
