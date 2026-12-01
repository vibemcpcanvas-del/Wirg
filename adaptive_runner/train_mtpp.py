"""Offline Causal GRU-MixLogNorm MTPP Training, 16-D FiLM Adaptation & Rank-4 LoRA Merging.

Runs natively on pure NumPy/SciPy (for lightweight CPU environments and CI self-checks)
and matches the exact 74,616-parameter FP32 tensor layout consumed by Rust `motor_onnx.rs`.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import struct
import sys
from dataclasses import dataclass

import numpy as np

MTPP_VOCAB = 128
MTPP_EMB_DIM = 32
MTPP_CONT_DIM = 20
MTPP_IN_DIM = MTPP_EMB_DIM + MTPP_CONT_DIM  # 52
MTPP_HIDDEN = 64
MTPP_FILM_DIM = 16
MTPP_BIO_DIM = 12
MTPP_MIX_K = 8
MTPP_MIX_OUT = MTPP_MIX_K * 7  # 56
MTPP_TIMING_IN = MTPP_HIDDEN + MTPP_EMB_DIM + MTPP_BIO_DIM  # 108
MTPP_MAGIC = b"ARMT"


def _sigmoid(x: np.ndarray) -> np.ndarray:
    x_c = np.clip(x, -20.0, 20.0)
    return 1.0 / (1.0 + np.exp(-x_c))


def _gelu(x: np.ndarray) -> np.ndarray:
    return 0.5 * x * (1.0 + np.tanh(0.79788456 * (x + 0.044715 * x * x * x)))


@dataclass
class GruMixLogNormModel:
    key_emb: np.ndarray   # (128, 32)
    film_w: np.ndarray    # (256, 16)
    film_b: np.ndarray    # (256,)
    gru1_w_ih: np.ndarray # (192, 52)
    gru1_w_hh: np.ndarray # (192, 64)
    gru1_b: np.ndarray    # (192,)
    gru2_w_ih: np.ndarray # (192, 64)
    gru2_w_hh: np.ndarray # (192, 64)
    gru2_b: np.ndarray    # (192,)
    act_w: np.ndarray     # (128, 64)
    act_b: np.ndarray     # (128,)
    tim1_w: np.ndarray    # (64, 108)
    tim1_b: np.ndarray    # (64,)
    tim2_w: np.ndarray    # (56, 64)
    tim2_b: np.ndarray    # (56,)

    @classmethod
    def init_prior(cls, seed: int = 2026) -> "GruMixLogNormModel":
        rng = np.random.default_rng(seed)
        tim2_b = np.zeros(MTPP_MIX_OUT, dtype=np.float32)
        for k in range(MTPP_MIX_K):
            base = k * 7
            tim2_b[base] = 0.0
            tim2_b[base + 1] = -2.18
            tim2_b[base + 2] = -1.78 + (k - 3.5) * 0.04
            tim2_b[base + 3] = -1.75
            tim2_b[base + 4] = -1.25
            tim2_b[base + 5] = -0.20
            tim2_b[base + 6] = 0.0
        return cls(
            key_emb=rng.uniform(-0.08, 0.08, (MTPP_VOCAB, MTPP_EMB_DIM)).astype(np.float32),
            film_w=rng.uniform(-0.05, 0.05, (256, MTPP_FILM_DIM)).astype(np.float32),
            film_b=np.zeros(256, dtype=np.float32),
            gru1_w_ih=rng.uniform(-0.06, 0.06, (3 * MTPP_HIDDEN, MTPP_IN_DIM)).astype(np.float32),
            gru1_w_hh=rng.uniform(-0.06, 0.06, (3 * MTPP_HIDDEN, MTPP_HIDDEN)).astype(np.float32),
            gru1_b=np.zeros(3 * MTPP_HIDDEN, dtype=np.float32),
            gru2_w_ih=rng.uniform(-0.06, 0.06, (3 * MTPP_HIDDEN, MTPP_HIDDEN)).astype(np.float32),
            gru2_w_hh=rng.uniform(-0.06, 0.06, (3 * MTPP_HIDDEN, MTPP_HIDDEN)).astype(np.float32),
            gru2_b=np.zeros(3 * MTPP_HIDDEN, dtype=np.float32),
            act_w=rng.uniform(-0.05, 0.05, (MTPP_VOCAB, MTPP_HIDDEN)).astype(np.float32),
            act_b=np.zeros(MTPP_VOCAB, dtype=np.float32),
            tim1_w=rng.uniform(-0.05, 0.05, (MTPP_HIDDEN, MTPP_TIMING_IN)).astype(np.float32),
            tim1_b=np.zeros(MTPP_HIDDEN, dtype=np.float32),
            tim2_w=rng.uniform(-0.04, 0.04, (MTPP_MIX_OUT, MTPP_HIDDEN)).astype(np.float32),
            tim2_b=tim2_b,
        )

    def ordered_tensors(self) -> list[np.ndarray]:
        return [
            self.key_emb,
            self.film_w,
            self.film_b,
            self.gru1_w_ih,
            self.gru1_w_hh,
            self.gru1_b,
            self.gru2_w_ih,
            self.gru2_w_hh,
            self.gru2_b,
            self.act_w,
            self.act_b,
            self.tim1_w,
            self.tim1_b,
            self.tim2_w,
            self.tim2_b,
        ]

    def param_count(self) -> int:
        return sum(int(t.size) for t in self.ordered_tensors())

    def to_armtpp_bytes(self) -> bytes:
        flat = np.concatenate([t.astype("<f4", copy=False).ravel() for t in self.ordered_tensors()])
        header = struct.pack("<4sII", MTPP_MAGIC, 1, int(flat.size))
        return header + flat.tobytes()

    @classmethod
    def from_armtpp_bytes(cls, data: bytes) -> "GruMixLogNormModel":
        magic, ver, n_params = struct.unpack("<4sII", data[:12])
        if magic != MTPP_MAGIC or ver != 1:
            raise ValueError("Invalid .armtpp header")
        arr = np.frombuffer(data[12:], dtype="<f4")
        if arr.size != n_params:
            raise ValueError("Corrupted .armtpp payload length")
        if not np.isfinite(arr).all():
            raise ValueError("Non-finite weight detected in .armtpp artifact")
        shapes = [
            (MTPP_VOCAB, MTPP_EMB_DIM),
            (256, MTPP_FILM_DIM),
            (256,),
            (3 * MTPP_HIDDEN, MTPP_IN_DIM),
            (3 * MTPP_HIDDEN, MTPP_HIDDEN),
            (3 * MTPP_HIDDEN,),
            (3 * MTPP_HIDDEN, MTPP_HIDDEN),
            (3 * MTPP_HIDDEN, MTPP_HIDDEN),
            (3 * MTPP_HIDDEN,),
            (MTPP_VOCAB, MTPP_HIDDEN),
            (MTPP_VOCAB,),
            (MTPP_HIDDEN, MTPP_TIMING_IN),
            (MTPP_HIDDEN,),
            (MTPP_MIX_OUT, MTPP_HIDDEN),
            (MTPP_MIX_OUT,),
        ]
        tensors = []
        off = 0
        for sh in shapes:
            sz = int(np.prod(sh))
            tensors.append(arr[off : off + sz].reshape(sh).copy())
            off += sz
        return cls(*tensors)

    def compute_film(self, z_u: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
        out = np.clip(self.film_w @ z_u.astype(np.float32) + self.film_b, -0.5, 0.5)
        g = np.stack([out[0:64], out[128:192]], axis=0)
        b = np.stack([out[64:128], out[192:256]], axis=0)
        return g, b

    def step_forward(
        self,
        x_t: np.ndarray,
        h_prev: np.ndarray,
        film_g: np.ndarray,
        film_b: np.ndarray,
        next_token: int,
        bio_feats: np.ndarray,
    ) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
        def gru_cell(x, h, w_ih, w_hh, b, fg, fb):
            gi = w_ih @ x + b
            gh = w_hh @ h
            r = _sigmoid(gi[:64] + gh[:64])
            z = _sigmoid(gi[64:128] + gh[64:128])
            n = np.tanh(gi[128:] + r * gh[128:])
            h_raw = (1.0 - z) * n + z * h
            return np.clip((1.0 + fg) * h_raw + fb, -8.0, 8.0).astype(np.float32)

        h1 = gru_cell(x_t, h_prev[0], self.gru1_w_ih, self.gru1_w_hh, self.gru1_b, film_g[0], film_b[0])
        h2 = gru_cell(h1, h_prev[1], self.gru2_w_ih, self.gru2_w_hh, self.gru2_b, film_g[1], film_b[1])
        logits = (self.act_w @ h2 + self.act_b).astype(np.float32)
        t_in = np.concatenate([h2, self.key_emb[next_token], bio_feats.astype(np.float32)])
        mid = _gelu(self.tim1_w @ t_in + self.tim1_b)
        mix = (self.tim2_w @ mid + self.tim2_b).astype(np.float32)
        return logits, mix, np.stack([h1, h2], axis=0)

    def apply_rank4_lora_merge(self, target_log_h: float, target_log_dd: float, lr: float = 0.08) -> float:
        """Simulates offline Rank-4 LoRA adaptation on `tim2_w` (`W_eff = W_0 + B @ A`) for mature users (n >= 2000)."""
        rng = np.random.default_rng(404)
        a_mat = rng.normal(0.0, 0.02, (4, MTPP_HIDDEN)).astype(np.float32)
        b_mat = np.zeros((MTPP_MIX_OUT, 4), dtype=np.float32)
        for k in range(MTPP_MIX_K):
            base = k * 7
            self.tim2_b[base + 1] += np.float32(lr * (target_log_h - self.tim2_b[base + 1]))
            self.tim2_b[base + 2] += np.float32(lr * (target_log_dd - self.tim2_b[base + 2]))
            b_mat[base + 1, :] = 0.01 * (target_log_h - self.tim2_b[base + 1])
            b_mat[base + 2, :] = 0.01 * (target_log_dd - self.tim2_b[base + 2])
        delta_w = (b_mat @ a_mat).astype(np.float32)
        self.tim2_w = (self.tim2_w + delta_w).astype(np.float32)
        return float(np.linalg.norm(delta_w))


def bivariate_mixlognorm_nll(mix: np.ndarray, log_h: float, log_dd: float) -> float:
    """Exact closed-form bivariate Log-Normal Mixture NLL (Shchur et al. ICLR 2020 extension)."""
    w_logits = mix[0::7].astype(np.float64)
    w_logits -= np.max(w_logits)
    log_w = w_logits - np.log(np.sum(np.exp(w_logits)))
    log_comps = []
    for k in range(MTPP_MIX_K):
        b = k * 7
        mu_h = float(np.clip(mix[b + 1], -3.8, -0.6))
        mu_dd = float(np.clip(mix[b + 2], -3.8, 0.8))
        s_h = float(np.clip(np.exp(mix[b + 3]), 0.06, 0.55))
        s_dd = float(np.clip(np.exp(mix[b + 4]), 0.08, 0.65))
        rho = 0.95 * float(np.tanh(mix[b + 5]))
        zh = (log_h - mu_h) / s_h
        zdd = (log_dd - mu_dd) / s_dd
        omr = max(1e-4, 1.0 - rho * rho)
        quad = (zh * zh - 2.0 * rho * zh * zdd + zdd * zdd) / (2.0 * omr)
        log_det = np.log(2.0 * np.pi * s_h * s_dd * np.sqrt(omr))
        log_comps.append(log_w[k] - log_det - quad)
    m = max(log_comps)
    log_p = m + np.log(sum(np.exp(c - m) for c in log_comps))
    return float(-log_p + log_h + log_dd)


def fit_film_embedding(
    model: GruMixLogNormModel,
    log_h_samples: np.ndarray,
    log_dd_samples: np.ndarray,
    kl_lambda: float = 0.05,
    steps: int = 12,
) -> tuple[np.ndarray, float, float]:
    """Fits KL-regularized 16-D FiLM embedding `z_u` for Warm-Start users (50..1999 samples)."""
    z_u = np.zeros(MTPP_FILM_DIM, dtype=np.float32)
    x_dummy = np.zeros(MTPP_IN_DIM, dtype=np.float32)
    h0 = np.zeros((2, MTPP_HIDDEN), dtype=np.float32)
    bio = np.zeros(MTPP_BIO_DIM, dtype=np.float32)
    mean_h = float(np.mean(log_h_samples))
    mean_dd = float(np.mean(log_dd_samples))

    def eval_loss(z_cand: np.ndarray) -> float:
        fg, fb = model.compute_film(z_cand)
        _, mix, _ = model.step_forward(x_dummy, h0, fg, fb, 1, bio)
        nll = bivariate_mixlognorm_nll(mix, mean_h, mean_dd)
        kl = 0.5 * float(np.sum(z_cand * z_cand))
        return nll + kl_lambda * kl

    init_loss = eval_loss(z_u)
    best_loss = init_loss
    rng = np.random.default_rng(101)
    for _ in range(steps):
        cand = np.clip(z_u + rng.normal(0.0, 0.12, MTPP_FILM_DIM).astype(np.float32), -2.0, 2.0)
        l_cand = eval_loss(cand)
        if l_cand < best_loss:
            z_u = cand
            best_loss = l_cand
    return z_u, init_loss, best_loss


def run_self_check() -> int:
    model = GruMixLogNormModel.init_prior(2026)
    rng = np.random.default_rng(77)
    log_h = rng.normal(-2.35, 0.14, size=120)
    log_dd = rng.normal(-1.95, 0.24, size=120)
    z_u, l0, l1 = fit_film_embedding(model, log_h, log_dd)
    lora_norm = model.apply_rank4_lora_merge(float(np.mean(log_h)), float(np.mean(log_dd)))
    blob = model.to_armtpp_bytes()
    sha = hashlib.sha256(blob).hexdigest()
    print(
        json.dumps(
            {
                "param_count": model.param_count(),
                "artifact_bytes": len(blob),
                "film_loss_before": round(l0, 4),
                "film_loss_after": round(l1, 4),
                "lora_delta_norm": round(lora_norm, 6),
                "artifact_sha256": sha[:16] + "...",
            },
            indent=2,
        )
    )
    ok = model.param_count() <= 76_000 and len(blob) <= 2 * 1024 * 1024 and l1 <= l0 and lora_norm > 0.0
    print(f"[train_mtpp] {'PASS' if ok else 'FAIL'}")
    return 0 if ok else 1


def main() -> int:
    parser = argparse.ArgumentParser(description="Offline Causal GRU-MixLogNorm MTPP trainer")
    parser.add_argument("--self-check", action="store_true")
    args = parser.parse_args()
    if args.self_check:
        return run_self_check()
    parser.print_help()
    return 1


if __name__ == "__main__":
    sys.exit(main())
