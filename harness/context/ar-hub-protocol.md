# Adaptive Runner (AR) Hub — Extensible Protocol & Adapter Contract (v1.0)

AR Hub acts as an extensible orchestration core (`HumanMotorEngine` + `InputRunner` + `ControlAuthority`) connected to upstream subsystems strictly through open, minimal adapter boundaries.

```
[ Telemetry Producers ]  ──(Extensible Signals + Events)──►  AR Hub
[ Gate / Watchers     ]  ──(GateDecision: Allow | Halt)───►  AR Hub
```

---

## 1. Extensible Telemetry Boundary (`TelemetryAdapter`)

Adapters must **never** truncate upstream schemas into a fixed-width array (e.g., 14-D). Instead, any number of named numeric signals and discrete events pass through without schema loss:

- `sequence`: `u64`
- `tick`: `u64`
- `signals`: `Map<string, f64>` — open key-value map of finite metrics (e.g., `player.hp_ratio`, `player.x`, `mob.alive_count`, `cooldown.<skill>`, or domain-specific metrics).
- `events`: `Array<{ kind: string, payload: object }>` — open list of discrete transition events.
- `metadata`: optional arbitrary JSON map for future fields.

---

## 2. Pluggable Safety Gate Boundary (`GateAdapter`)

Watchers (such as `myoi` localhost vision endpoints or external monitors) connect strictly as thin **Safety Gate Adapters** with zero hardcoded domain wordlists inside the adapter layer:

- Interface: `check_gate() -> GateDecision`
  - `Allow`
  - `Halt { source: string, reason: string, metadata?: object }`
- Custom classifiers, predicates, or endpoints inject their own match logic via configuration/closure rather than embedding fixed rule dictionaries in the core adapter.
- Transport for HTTP-based watchers (e.g. `myoi` on `127.0.0.1:8000`):
  - `GET /api/status`
  - `GET /api/capture/frame`
  - `POST /api/predict` (`file`, optional `imgsz`, `conf`, `iou`, `useCloud`, `useOnnx`, `onnxModel`) -> `{ success, inferenceWidth, inferenceHeight, results[] }`
