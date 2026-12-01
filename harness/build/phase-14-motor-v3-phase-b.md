# Phase 14: Adaptive Runner v3.0 Phase B — Hybrid Causal MTPP, FiLM/LoRA Personalization & FailSafeMotorPolicy

- **Owner Roles:** PM (Scope & Quality Gates) / PI (MTPP Architecture & Parity Contracts) / PL (Rust Inference & Python Training Pipeline)
- **Baseline:** `adaptive-runner-v3.0.2-phase-a` (99/99 Rust tests PASS, 0 warnings)
- **Target Release:** `adaptive-runner-v3.1.0-phase-b`
- **Core Objective:** Plug a lightweight 75K-parameter causal `GRU-MixLogNorm(H=64, L=2, K=8)` Marked Temporal Point Process (MTPP) behind Phase A's `MotorPolicy` trait with 16-D FiLM personalization, Rank-4 LoRA weight merging, SHA-256 artifact verification, and a 450 µs latency circuit breaker that seamlessly falls back to `EmpiricalBayesBctPolicy`.

## 1. Model & Tensor Contract
- **Architecture:** 2-layer causal GRU (`H=64, L=2`) + 16-D FiLM modulators (`gamma_l, beta_l`) + Action Head (`V=128`) + Conditional Bivariate Log-Normal Mixture Decoder (`K=8`, `7K=56` outputs: logits `w`, means `mu_H, mu_DD`, log-scales `s_H, s_DD`, correlation `rho = 0.95 * tanh(r)`).
- **Exact Parameter Budget:**
  - Key embedding (`128 × 32`): 4,096
  - FiLM generator (`16 → 2 × 2 × 64` + bias): 4,352
  - 2-layer GRU (`input=52 → 64`, `64 → 64`): 47,616
  - Action Head (`64 → 128` + bias): 8,320
  - Conditional Timing MLP (`[64 + 32 + 12 = 108] → 64 → 56`): 10,616
  - **Total:** `75,000` parameters (`300,000` bytes = `293.0 KB` FP32, well under `<= 2.0 MB` budget).
- **Static 1-Step Signature:**
  `(x_t: [1, 52], h_prev: [2, 1, 64], film_g: [2, 64], film_b: [2, 64]) -> (action_logits: [1, 128], mix_params: [1, 56], h_next: [2, 1, 64])`

## 2. 3-Tier Personalization Ladder
1. **Cold-Start (`n < 50`)**: Neural backend bypassed; `FailSafeMotorPolicy` routes directly to `EmpiricalBayesBctPolicy`.
2. **Warm-Start (`50 <= n < 2,000`)**: Frozen 75K backbone + KL-regularized 16-D FiLM user embedding `z_u` precomputed once per session (`256 FLOPs` per step).
3. **Mature (`n >= 2,000`)**: Offline Rank-4 LoRA (`W_eff = W_0 + B @ A`) merged into static weights prior to export (0 runtime overhead), gated by offline C2ST & NLL checks.

## 3. Fail-Safe Circuit Breaker Invariants (`FailSafeMotorPolicy`)
Automatic single-tick fallback to `EmpiricalBayesBctPolicy` on any of:
1. `total_human_samples < 50` (Cold-Start guard)
2. Missing weight artifact or SHA-256 digest mismatch
3. Non-finite (`NaN`/`Inf`) logits or mixture parameters
4. 3 consecutive inference steps exceeding `450 µs` (soft latency circuit breaker)
5. Schema/architecture version mismatch

## 4. Verification Gates
- `python3 scripts/verify_workspace.py --strict` → PASS
- `python3 scripts/audit_magic_numbers.py` → PASS
- `python3 -m adaptive_runner.train_mtpp --self-check` → PASS (NLL convergence, FiLM & Rank-4 LoRA merge verified)
- `python3 scripts/export_mtpp_artifact.py --self-check` → PASS (Gate G8 parity `< 1e-5`, Gate G9 artifact `<= 2.0 MB`)
- `python3 -m unittest discover -s tests -p "test_phase12_tauri_v2_contract.py"` → 7/7 OK
- `python3 -m unittest discover -s tests -p "test_phase13_motor_v3_phase_a.py"` → 4/4 OK
- `python3 -m unittest discover -s tests -p "test_phase14_motor_v3_phase_b.py"` → All PASS
- Local Windows/Linux Rust host: `cargo test` inside `desktop/src-tauri/` (all Phase A + new Phase B `motor_onnx` tests PASS, 0 warnings).
