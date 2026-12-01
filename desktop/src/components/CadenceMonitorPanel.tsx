import { useState } from "react";
import type { CadenceSeriesSnapshot } from "../ipc/client";

type MetricKey = "robotic_risk_score" | "interval_cv" | "autocorr_lag1" | "dwell_entropy";

interface MetricConfig {
  key: MetricKey;
  label: string;
  unit: string;
  yMin: number;
  yMax: number;
  threshold: number;
  breachDirection: "above" | "below";
  description: string;
}

interface CadenceMonitorPanelProps {
  series: CadenceSeriesSnapshot | null;
}

export function CadenceMonitorPanel({ series }: CadenceMonitorPanelProps) {
  const [selectedMetric, setSelectedMetric] = useState<MetricKey>("robotic_risk_score");

  const thresholds = series?.thresholds ?? {
    robotic_risk_max: 0.7,
    interval_cv_min: 0.08,
    autocorr_max: 0.85,
    dwell_entropy_min: 1.1,
  };

  const configs: Record<MetricKey, MetricConfig> = {
    robotic_risk_score: {
      key: "robotic_risk_score",
      label: "Robotic Risk",
      unit: "",
      yMin: 0,
      yMax: 1.0,
      threshold: thresholds.robotic_risk_max,
      breachDirection: "above",
      description: "임계치(상한) 미만 유지 권장 · 높을수록 기계적 패턴에 근접",
    },
    interval_cv: {
      key: "interval_cv",
      label: "Interval CV",
      unit: "",
      yMin: 0,
      yMax: 0.5,
      threshold: thresholds.interval_cv_min,
      breachDirection: "below",
      description: "임계치(하한) 이상 유지 권장 · 낮을수록 간격이 일정함",
    },
    autocorr_lag1: {
      key: "autocorr_lag1",
      label: "Autocorr (Lag-1)",
      unit: "",
      yMin: -1.0,
      yMax: 1.0,
      threshold: thresholds.autocorr_max,
      breachDirection: "above",
      description: "임계치(상한) 미만 유지 권장 · 높을수록 이전 간격 반복 성향 증가",
    },
    dwell_entropy: {
      key: "dwell_entropy",
      label: "Dwell Entropy",
      unit: "bits",
      yMin: 0,
      yMax: 3.5,
      threshold: thresholds.dwell_entropy_min,
      breachDirection: "below",
      description: "임계치(하한) 이상 유지 권장 · 낮을수록 누름 시간 다양성 부족",
    },
  };

  const cfg = configs[selectedMetric];
  const points = series?.points ?? [];
  const values = points.map((p) => p[cfg.key]);

  const width = 640;
  const height = 156;
  const padLeft = 44;
  const padRight = 18;
  const padTop = 14;
  const padBottom = 22;
  const plotW = width - padLeft - padRight;
  const plotH = height - padTop - padBottom;

  const yToPx = (val: number) => {
    const safeVal = Number.isFinite(val) ? val : cfg.yMin;
    const clamped = Math.max(cfg.yMin, Math.min(cfg.yMax, safeVal));
    const ratio = (clamped - cfg.yMin) / Math.max(1e-6, cfg.yMax - cfg.yMin);
    return padTop + plotH * (1 - ratio);
  };

  const xToPx = (idx: number, total: number) => {
    if (total <= 1) return padLeft + plotW;
    return padLeft + (idx / (total - 1)) * plotW;
  };

  const thresholdY = yToPx(cfg.threshold);
  const dangerZoneY = cfg.breachDirection === "above" ? padTop : thresholdY;
  const dangerZoneH =
    cfg.breachDirection === "above"
      ? Math.max(0, thresholdY - padTop)
      : Math.max(0, padTop + plotH - thresholdY);

  const polylinePoints = values
    .map((v, idx) => `${xToPx(idx, values.length).toFixed(1)},${yToPx(v).toFixed(1)}`)
    .join(" ");

  const latest = values.length > 0 ? values[values.length - 1] : null;
  const worst =
    values.length > 0
      ? cfg.breachDirection === "above"
        ? Math.max(...values)
        : Math.min(...values)
      : null;

  const isBreaching =
    latest !== null &&
    (cfg.breachDirection === "above" ? latest >= cfg.threshold : latest <= cfg.threshold);

  const yTicks = [0, 0.25, 0.5, 0.75, 1].map((t) => cfg.yMin + (cfg.yMax - cfg.yMin) * t);

  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5">
          {(Object.keys(configs) as MetricKey[]).map((key) => {
            const active = key === selectedMetric;
            return (
              <button
                key={key}
                type="button"
                onClick={() => setSelectedMetric(key)}
                className={`px-2.5 py-1 rounded-md text-[11px] font-medium border transition ${
                  active
                    ? "bg-white text-black border-white"
                    : "bg-zinc-900/80 text-zinc-400 border-zinc-800 hover:text-zinc-200 hover:border-zinc-700"
                }`}
              >
                {configs[key].label}
              </button>
            );
          })}
        </div>

        <div className="flex items-center gap-3 text-[11px] font-mono">
          <span className="text-zinc-400">
            현재:{" "}
            <strong className={isBreaching ? "text-rose-400" : "text-zinc-100"}>
              {latest !== null ? latest.toFixed(3) : "—"}
              {cfg.unit ? ` ${cfg.unit}` : ""}
            </strong>
          </span>
          <span className="text-zinc-400">
            임계치:{" "}
            <strong className="text-amber-400">
              {cfg.breachDirection === "above" ? "≤ " : "≥ "}
              {cfg.threshold.toFixed(2)}
            </strong>
          </span>
          <span className="text-zinc-500">
            {cfg.breachDirection === "above" ? "최고" : "최저"}:{" "}
            {worst !== null ? worst.toFixed(3) : "—"}
          </span>
          <span className="text-zinc-500">
            표본 {points.length} · .arlog {series?.log_stats.record_count ?? 0}건
          </span>
        </div>
      </div>

      <div className="rounded-lg border border-zinc-800/90 bg-[#0A0A0B] p-2">
        <svg
          viewBox={`0 0 ${width} ${height}`}
          className="w-full h-[156px] overflow-visible"
          role="img"
          aria-label={`${cfg.label} 실시간 모니터링 함수 그래프`}
        >
          {/* Danger zone beyond Y-axis threshold */}
          <rect
            x={padLeft}
            y={dangerZoneY}
            width={plotW}
            height={dangerZoneH}
            fill="rgba(244, 63, 94, 0.08)"
          />

          {/* Horizontal Y-axis gridlines & labels */}
          {yTicks.map((tick, i) => {
            const y = yToPx(tick);
            return (
              <g key={i}>
                <line
                  x1={padLeft}
                  y1={y}
                  x2={padLeft + plotW}
                  y2={y}
                  stroke="#27272A"
                  strokeWidth="1"
                />
                <text
                  x={padLeft - 6}
                  y={y + 3}
                  textAnchor="end"
                  fill="#71717A"
                  fontSize="9"
                  fontFamily="ui-monospace, SFMono-Regular, Menlo, monospace"
                >
                  {tick.toFixed(2)}
                </text>
              </g>
            );
          })}

          {/* Explicit Threshold Line on Y-axis */}
          <line
            x1={padLeft}
            y1={thresholdY}
            x2={padLeft + plotW}
            y2={thresholdY}
            stroke="#F59E0B"
            strokeWidth="1.25"
            strokeDasharray="4 3"
          />
          <text
            x={padLeft + plotW - 4}
            y={Math.max(padTop + 10, thresholdY - 4)}
            textAnchor="end"
            fill="#F59E0B"
            fontSize="9.5"
            fontFamily="ui-monospace, SFMono-Regular, Menlo, monospace"
          >
            Threshold {cfg.threshold.toFixed(2)}
          </text>

          {/* Time-series function curve */}
          {values.length > 1 ? (
            <polyline
              fill="none"
              stroke={isBreaching ? "#FB7185" : "#E4E4E7"}
              strokeWidth="1.75"
              strokeLinejoin="round"
              strokeLinecap="round"
              points={polylinePoints}
            />
          ) : values.length === 1 ? (
            <circle
              cx={xToPx(0, 1)}
              cy={yToPx(values[0])}
              r="3"
              fill={isBreaching ? "#FB7185" : "#E4E4E7"}
            />
          ) : (
            <text
              x={padLeft + plotW / 2}
              y={padTop + plotH / 2 + 4}
              textAnchor="middle"
              fill="#52525B"
              fontSize="11"
            >
              실행 시 패시브 시계열 지표가 간섭 없이 기록됩니다 (Read-Only Observer)
            </text>
          )}

          {/* Latest point marker */}
          {latest !== null && values.length > 0 && (
            <circle
              cx={xToPx(values.length - 1, values.length)}
              cy={yToPx(latest)}
              r="3.2"
              fill={isBreaching ? "#FB7185" : "#FFFFFF"}
            />
          )}

          {/* X-axis caption */}
          <text
            x={padLeft}
            y={height - 4}
            fill="#52525B"
            fontSize="9"
            fontFamily="ui-monospace, SFMono-Regular, Menlo, monospace"
          >
            {points.length > 0 ? `#${points[0].index}` : "#0"}
          </text>
          <text
            x={padLeft + plotW}
            y={height - 4}
            textAnchor="end"
            fill="#52525B"
            fontSize="9"
            fontFamily="ui-monospace, SFMono-Regular, Menlo, monospace"
          >
            {points.length > 0 ? `#${points[points.length - 1].index} (latest)` : "time →"}
          </text>
        </svg>
      </div>

      <p className="text-[11px] text-zinc-500">
        {cfg.description} · 실시간 모방 엔진에 개입하지 않고 시계열 로그(`.arlog`)로만 축적합니다.
      </p>
    </div>
  );
}
