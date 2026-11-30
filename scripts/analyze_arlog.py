#!/usr/bin/env python3
"""Offline analyzer for Adaptive Runner `.arlog` and rotated `.arlog.gz` telemetry archives."""

from __future__ import annotations

import argparse
import gzip
import json
import zlib
from collections import Counter
from pathlib import Path
from typing import Iterator


def iter_arlog_records(path: Path) -> Iterator[dict]:
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8", errors="replace") as fh:
        for raw_line in fh:
            line = raw_line.strip()
            if not line or line.startswith("ARLOG\t"):
                continue
            parts = line.split("|", 3)
            if len(parts) != 4 or parts[0] != "ARLOG1":
                continue
            seq_s, crc_hex, payload_json = parts[1], parts[2], parts[3]
            try:
                expected_seq = int(seq_s)
                expected_crc = int(crc_hex, 16)
            except ValueError:
                continue
            actual_crc = zlib.crc32(payload_json.encode("utf-8")) & 0xFFFFFFFF
            if actual_crc != expected_crc:
                continue
            try:
                rec = json.loads(payload_json)
            except json.JSONDecodeError:
                continue
            if rec.get("seq") == expected_seq:
                yield rec


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Verify CRC32 integrity and summarize Adaptive Runner .arlog / .arlog.gz files."
    )
    parser.add_argument(
        "telemetry_dir",
        nargs="?",
        default=".adaptive-runner/telemetry",
        help="Directory containing session.arlog and archive/*.arlog.gz",
    )
    args = parser.parse_args()
    base = Path(args.telemetry_dir)
    files = sorted(base.glob("archive/*.arlog.gz")) + sorted(base.glob("*.arlog"))
    if not files:
        print(f"No .arlog files found in {base}")
        return

    stream_counts: Counter[str] = Counter()
    risks: list[float] = []
    dwells: list[float] = []

    for f in files:
        for rec in iter_arlog_records(f):
            stream = str(rec.get("stream", "unknown"))
            stream_counts[stream] += 1
            payload = rec.get("payload", {})
            if stream == "cadence_metric" and isinstance(payload, dict):
                if isinstance(payload.get("robotic_risk_score"), (int, float)):
                    risks.append(float(payload["robotic_risk_score"]))
            elif stream == "habit_key" and isinstance(payload, dict):
                if isinstance(payload.get("dwell_ms"), (int, float)):
                    dwells.append(float(payload["dwell_ms"]))

    total = sum(stream_counts.values())
    print(f"Scanned {len(files)} file(s), {total} CRC32-verified record(s):")
    for stream, count in sorted(stream_counts.items()):
        print(f"  - {stream}: {count}")
    if dwells:
        print(f"  - habit_key mean dwell: {sum(dwells) / len(dwells):.1f} ms ({len(dwells)} samples)")
    if risks:
        print(
            f"  - cadence robotic_risk: mean={sum(risks) / len(risks):.3f}, "
            f"max={max(risks):.3f} (threshold=0.700)"
        )


if __name__ == "__main__":
    main()
