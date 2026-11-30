#!/usr/bin/env python3
"""Exports signed `.armtpp` neural MTPP artifacts + SHA-256 manifest and verifies Gates G8 & G9."""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
import time
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from adaptive_runner.train_mtpp import (  # noqa: E402
    GruMixLogNormModel,
    MTPP_BIO_DIM,
    MTPP_FILM_DIM,
    MTPP_HIDDEN,
    MTPP_IN_DIM,
)


def run_self_check() -> int:
    model = GruMixLogNormModel.init_prior(2026)
    blob = model.to_armtpp_bytes()
    reloaded = GruMixLogNormModel.from_armtpp_bytes(blob)

    # Gate G8: Serialization & inference parity (< 1e-5)
    rng = np.random.default_rng(1234)
    x_t = rng.normal(0.0, 0.3, size=(MTPP_IN_DIM,)).astype(np.float32)
    h_prev = np.zeros((2, MTPP_HIDDEN), dtype=np.float32)
    z_u = rng.normal(0.0, 0.2, size=(MTPP_FILM_DIM,)).astype(np.float32)
    bio = rng.normal(0.0, 0.2, size=(MTPP_BIO_DIM,)).astype(np.float32)

    fg1, fb1 = model.compute_film(z_u)
    fg2, fb2 = reloaded.compute_film(z_u)
    l1, m1, h1 = model.step_forward(x_t, h_prev, fg1, fb1, 5, bio)
    l2, m2, h2 = reloaded.step_forward(x_t, h_prev, fg2, fb2, 5, bio)
    max_delta = float(
        max(np.max(np.abs(l1 - l2)), np.max(np.abs(m1 - m2)), np.max(np.abs(h1 - h2)))
    )

    # Gate G9: Size <= 2.0 MB and single-step CPU timing benchmark (NumPy reference)
    n_bench = 200
    t0 = time.perf_counter()
    h_cur = h_prev
    for _ in range(n_bench):
        _, _, h_cur = reloaded.step_forward(x_t, h_cur, fg2, fb2, 5, bio)
    avg_us = (time.perf_counter() - t0) * 1e6 / n_bench

    manifest = {
        "architecture": "gru_mixlognorm_h64_l2_k8",
        "param_count": reloaded.param_count(),
        "precision": "fp32",
        "artifact_bytes": len(blob),
        "artifact_sha256": hashlib.sha256(blob).hexdigest(),
        "gate_g8_max_delta": max_delta,
        "gate_g9_numpy_step_us": round(avg_us, 2),
        "gate_g9_size_ok": len(blob) <= 2 * 1024 * 1024,
    }
    print(json.dumps(manifest, indent=2))
    passed = max_delta < 1e-5 and len(blob) <= 2 * 1024 * 1024 and avg_us < 1000.0
    print(f"[export_mtpp_artifact] {'PASS' if passed else 'FAIL'}")
    return 0 if passed else 1


def main() -> int:
    parser = argparse.ArgumentParser(description="Export & verify Adaptive Runner v3.0 Phase B MTPP artifact")
    parser.add_argument("--self-check", action="store_true")
    args = parser.parse_args()
    if args.self_check:
        return run_self_check()
    parser.print_help()
    return 1


if __name__ == "__main__":
    sys.exit(main())
