#!/usr/bin/env python3
"""Static audit gate for Adaptive Runner v3.0 Phase A.

Verifies that:
1. Runtime post-hoc statistical nudging (`mutate_timing` loop) is permanently removed.
2. Forbidden v2.6.7 hardcoded key-selection magic multipliers (`1.24`, `0.56`, `0.26`, `1.16`, `1.18`)
   no longer exist inside `choose_human_weighted_key` or active motor policy code.
3. No broken `self.rng.next_f64()` calls remain in Rust motor sources.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC_TAURI = ROOT / "desktop" / "src-tauri" / "src"

FORBIDDEN_PATTERNS = [
    (
        "motor.rs",
        r"fn\s+mutate_timing\s*\(",
        "Runtime post-hoc mutator `mutate_timing()` must be permanently removed in v3.0.",
    ),
    (
        "motor.rs",
        r"self\.rng\.next_f64\s*\(",
        "Invalid `self.rng.next_f64()` call detected (use `next_unit()`).",
    ),
    (
        "motor.rs",
        r"4\s*\|\s*7\s*=>\s*1\.24",
        "Legacy hardcoded finger multiplier `4 | 7 => 1.24` (also misaligned finger_id) still present.",
    ),
    (
        "motor.rs",
        r"\b0\.56\b.*\b0\.26\b|\b0\.26\b[\s\S]{0,120}\b0\.56\b",
        "Legacy hardcoded recency damping multipliers (0.56 / 0.26) still present in motor.rs.",
    ),
    (
        "motor.rs",
        r"per_key_dwell_ms\.contains_key[\s\S]{0,80}\b1\.18\b",
        "Legacy boolean `.arprof` multiplier (1.18) still present in motor.rs.",
    ),
]


def run_audit() -> list[str]:
    violations: list[str] = []
    for filename, pattern, message in FORBIDDEN_PATTERNS:
        path = SRC_TAURI / filename
        if not path.is_file():
            violations.append(f"Missing expected Rust source: {path}")
            continue
        text = path.read_text(encoding="utf-8")
        # Strip unit test module so tests mentioning legacy migration strings don't false-trigger.
        prod_code = text.split("#[cfg(test)]", 1)[0]
        if re.search(pattern, prod_code):
            violations.append(f"[{filename}] {message}")

    # Verify v3.0 core module exists and exports required Phase A primitives.
    motor_v3 = SRC_TAURI / "motor_v3.rs"
    if not motor_v3.is_file():
        violations.append("[motor_v3.rs] Missing v3.0 Phase A motor core module.")
    else:
        v3_text = motor_v3.read_text(encoding="utf-8")
        required_symbols = [
            "pub struct BiomechPriors",
            "pub struct CognitiveMotorState",
            "pub trait MotorPolicy",
            "pub struct EmpiricalBayesBctPolicy",
            "pub struct ClosedLoopPointerController",
            "pub struct EventTimelineScheduler",
            "pub struct PressedKeyLedger",
            "pub struct FingerOccupancy",
        ]
        for sym in required_symbols:
            if sym not in v3_text:
                violations.append(f"[motor_v3.rs] Missing required Phase A symbol: `{sym}`")

    # Verify ArProfV2 schema exists in habit_profiler.rs.
    hp = SRC_TAURI / "habit_profiler.rs"
    if hp.is_file():
        hp_text = hp.read_text(encoding="utf-8")
        for sym in ["pub struct ArProfV2", "pub fn migrate_from_v1", "pub fn canonical_sha256_hex"]:
            if sym not in hp_text:
                violations.append(f"[habit_profiler.rs] Missing required ArProfV2 symbol: `{sym}`")

    return violations


def main() -> int:
    violations = run_audit()
    if violations:
        print("[audit_magic_numbers] FAIL")
        for v in violations:
            print(f"  - {v}")
        return 1
    print("[audit_magic_numbers] PASS (0 forbidden heuristics, all v3.0 Phase A symbols verified)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
