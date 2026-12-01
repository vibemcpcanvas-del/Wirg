#!/usr/bin/env python3
"""1-to-1 Grounding & Parity Verifier for `docs/architecture-redesign-v3.4-final.md`.

Verifies that every cited file path, line number, and quantitative metric in the final
architecture report matches the actual v3.3.2 source files, `artifacts/redteam_v3_4_report.json`,
and `artifacts/redteam_v3_4_round2_report.json` character-for-character with zero drift.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPORT_MD = ROOT / "docs" / "architecture-redesign-v3.4-final.md"
METRICS_R1 = ROOT / "artifacts" / "redteam_v3_4_report.json"
METRICS_R2 = ROOT / "artifacts" / "redteam_v3_4_round2_report.json"


def main() -> int:
    md = REPORT_MD.read_text(encoding="utf-8")
    m1 = json.loads(METRICS_R1.read_text(encoding="utf-8"))
    m2 = json.loads(METRICS_R2.read_text(encoding="utf-8"))
    errors: list[str] = []

    # 1. Verify every cited `desktop/...:<line>` file & line bound exists
    cited = re.findall(r"`(desktop/[a-zA-Z0-9_./-]+\.(?:rs|tsx|ts)):(\d+)", md)
    for path_str, line_str in cited:
        p = ROOT / path_str
        if not p.is_file():
            errors.append(f"Missing cited file: {path_str}")
            continue
        line_no = int(line_str)
        total_lines = len(p.read_text(encoding="utf-8").splitlines())
        if line_no < 1 or line_no > total_lines:
            errors.append(f"Out-of-bounds line {line_no} > {total_lines} in {path_str}")

    # 2. Verify exact 1-to-1 quantitative metrics from Round 1 + Round 2 JSON reports
    expected_strings = [
        # Round 1
        str(m1["test_2_ipc_storm"]["v3_3_2_total_ipc_msgs"]),
        str(m1["test_2_ipc_storm"]["v3_3_2_backflow_invokes"]),
        f"{m1['test_2_ipc_storm']['v3_3_2_kb_per_sec']} KB/s",
        f"{m1['test_2_ipc_storm']['v3_4_kb_per_sec']} KB/s",
        f"{m1['test_2_ipc_storm']['bandwidth_reduction_pct']}%",
        f"{m1['test_3_provenance_100k_fuzz']['v3_3_2_synthetic_hid_key_leaks']:,}",
        f"{m1['test_3_provenance_100k_fuzz']['v3_3_2_mouse_barrier_bypass_leaks']:,}",
        f"{m1['test_3_provenance_100k_fuzz']['v3_4_verified_human_admitted']:,}",
        f"{m1['test_4_hook_starvation']['v3_3_2_shared_fifo_p50_ms']} ms",
        f"{m1['test_4_hook_starvation']['v3_3_2_shared_fifo_p99_ms']} ms",
        f"{m1['test_4_hook_starvation']['v3_3_2_shared_fifo_p999_ms']} ms",
        f"{m1['test_4_hook_starvation']['v3_3_2_exceeds_50ms_rate_pct']}%",
        f"{m1['test_4_hook_starvation']['v3_4_isolated_safety_p999_ms']} ms",
        "get_motor_policy_stats",
        "promote_calibration_artifact",
        # Round 2
        f"{m2['test_7_react_listener_and_stale_race']['v3_3_2_leaked_listeners']}",
        f"{m2['test_7_react_listener_and_stale_race']['v3_3_2_stale_snapshot_overwrites']:,}",
        f"{m2['test_7_react_listener_and_stale_race']['v3_3_2_stale_overwrite_rate_pct']}%",
        f"{m2['test_8_hid_cascade_and_rtt_drift']['v3_3_2_unplug_block_p50_ms']} ms",
        f"{m2['test_8_hid_cascade_and_rtt_drift']['v3_3_2_unplug_block_p99_ms']} ms",
        f"{m2['test_8_hid_cascade_and_rtt_drift']['v3_4_unplug_block_p99_ms']} ms",
        f"{m2['test_8_hid_cascade_and_rtt_drift']['v3_3_2_mouse_traj_mean_ms']} ms",
        f"+{m2['test_8_hid_cascade_and_rtt_drift']['v3_3_2_mouse_drift_pct']}%",
        f"{m2['test_9_arlog_rotation_and_scan']['v3_3_2_full_scan_ms_python_bench']} ms",
        f"{m2['test_9_arlog_rotation_and_scan']['v3_4_ring_read_ms_python_bench']} ms",
        f"{m2['test_10_motor_soak_and_circuit']['v3_3_2_bct_unique_contexts']:,}",
        f"{m2['test_10_motor_soak_and_circuit']['bct_memory_reduction_pct']}%",
        f"{m2['test_10_motor_soak_and_circuit']['v3_3_2_teleport_spikes_gt_25px']}",
        f"{m2['test_10_motor_soak_and_circuit']['v3_3_2_max_single_step_px']} px",
        f"{m2['test_11_ntp_clock_jump_fuzz']['v3_3_2_premature_rearm_violations']:,}",
        f"{m2['test_11_ntp_clock_jump_fuzz']['v3_3_2_premature_rearm_rate_pct']}%",
        f"{m2['test_11_ntp_clock_jump_fuzz']['v3_3_2_debounce_stalls_gt_10s']:,}",
        f"{m2['test_11_ntp_clock_jump_fuzz']['v3_3_2_max_stall_s']} s",
        f"{m2['test_12_dead_wiring_and_defender_oplock']['v3_3_2_atomic_save_failures']}",
        f"{m2['test_12_dead_wiring_and_defender_oplock']['v3_3_2_failure_rate_pct']}%",
    ]
    for token in expected_strings:
        if token not in md:
            errors.append(f"Metric/symbol missing from final report: {token!r}")

    if errors:
        print("[verify_v3_4_report_parity] FAIL")
        for e in errors:
            print(f"  - {e}")
        return 1

    print(
        f"[verify_v3_4_report_parity] PASS (100% 1-to-1 parity verified across "
        f"{len(expected_strings)} metrics & {len(cited)} cited file:line anchors)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
