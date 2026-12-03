import { useEffect, useRef, useState } from "react";
import {
  collectorPause,
  collectorStart,
  checkCalibrationDrift,
  collectorStatus,
  type DriftReport,
  hubHealth,
  type HubHealthResponse,
  rollbackCalibrationArtifact,
  runNativeCalibration,
  type NativeCalibrationReport,
  subscribeCollectorState,
  type CollectorStatusResponse,
} from "../ipc/client";

interface HubControlStripProps {
  runnerArmed: boolean;
  externalCollector?: CollectorStatusResponse | null;
  onCollectorUpdated?: (next: CollectorStatusResponse) => void;
}

/**
 * Phase 20 (T7): Independent Collector vs Runner Hub control strip.
 * Replaces the legacy coupled Run/Stop assumption so background human habit collection
 * runs independently of Runner automation execution with visible provenance isolation.
 */
export function HubControlStrip({
  runnerArmed,
  externalCollector,
  onCollectorUpdated,
}: HubControlStripProps) {
  const [collector, setCollector] = useState<CollectorStatusResponse | null>(null);
  const [busy, setBusy] = useState(false);
  const [calBusy, setCalBusy] = useState(false);
  const [calNote, setCalNote] = useState<{ text: string; isError: boolean } | null>(null);
  const [drift, setDrift] = useState<DriftReport | null>(null);
  const [health, setHealth] = useState<HubHealthResponse | null>(null);
  const lastSeqRef = useRef<number>(0);
  const onCollectorUpdatedRef = useRef(onCollectorUpdated);
  onCollectorUpdatedRef.current = onCollectorUpdated;

  const applyFenced = (res: CollectorStatusResponse) => {
    const seq = res.state_seq;
    if (seq > 0 && seq <= lastSeqRef.current) return;
    if (seq > 0) lastSeqRef.current = seq;
    setCollector(res);
    onCollectorUpdatedRef.current?.(res);
  };

  useEffect(() => {
    if (externalCollector) {
      applyFenced(externalCollector);
    }
  }, [externalCollector]);

  useEffect(() => {
    let disposed = false;
    let unsub: (() => void) | undefined;
    const apply = (res: CollectorStatusResponse) => {
      if (disposed) return;
      applyFenced(res);
    };
    const refreshDrift = () => {
      checkCalibrationDrift().then((d) => { if (!disposed) setDrift(d); }).catch(() => {});
      hubHealth().then((h) => { if (!disposed) setHealth(h); }).catch(() => {});
    };
    collectorStatus().then(apply).catch(() => {});
    refreshDrift();
    const driftTimer = window.setInterval(refreshDrift, 15000);
    subscribeCollectorState(apply)
      .then((fn) => {
        if (disposed) fn();
        else unsub = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      window.clearInterval(driftTimer);
      unsub?.();
    };
  }, [runnerArmed]);

  const handleNativeCalibrate = async () => {
    if (calBusy) return;
    setCalBusy(true);
    try {
      const report: NativeCalibrationReport = await runNativeCalibration();
      setCalNote({
        text: `Calibrated (${report.artifact_sha256.slice(0, 8)} · W2 ${report.w2_fit_ms.toFixed(1)}ms)`,
        isError: false,
      });
      checkCalibrationDrift().then(setDrift).catch(() => {});
    } catch (err) {
      setCalNote({ text: `Calibration failed: ${String(err)}`, isError: true });
    } finally {
      setCalBusy(false);
    }
  };

  const handleRollback = async () => {
    if (calBusy) return;
    setCalBusy(true);
    try {
      await rollbackCalibrationArtifact();
      setCalNote({ text: "Rolled back to .prev", isError: false });
      checkCalibrationDrift().then(setDrift).catch(() => {});
    } catch {
      setCalNote({ text: "No .prev backup", isError: true });
    } finally {
      setCalBusy(false);
    }
  };

  const toggleCollector = async () => {
    if (busy) return;
    setBusy(true);
    try {
      const next = collector?.enabled ? await collectorPause() : await collectorStart();
      applyFenced(next);
    } catch (err) {
      setCalNote({ text: `Collector toggle failed: ${String(err)}`, isError: true });
    } finally {
      setBusy(false);
    }
  };

  const gateLabel =
    collector?.gate_state === "human_collectable"
      ? "Human Collectable"
      : collector?.gate_state === "armed"
        ? "Blocked (Runner Armed)"
        : collector?.gate_state === "draining"
          ? "Draining KeyUp"
          : "Cooldown (500ms)";

  const rejectedTotal =
    (collector?.provenance_stats.rejected_synthetic_software ?? 0) +
    (collector?.provenance_stats.rejected_synthetic_hid ?? 0) +
    (collector?.provenance_stats.rejected_during_armed_or_cooldown ?? 0);

  return (
    <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-zinc-800 bg-zinc-950/90 px-3 py-2 text-xs text-zinc-200">
      <div className="flex items-center gap-3">
        <span className="font-semibold text-zinc-100">Hub v3.4</span>
        <span
          className={`rounded px-2 py-0.5 font-medium ${
            collector?.enabled
              ? "bg-emerald-950 text-emerald-300 border border-emerald-800/60"
              : "bg-zinc-900 text-zinc-400 border border-zinc-700"
          }`}
        >
          Collector: {collector?.enabled ? "ON (Independent)" : "PAUSED"}
        </span>
        <span
          className={`rounded px-2 py-0.5 font-medium ${
            runnerArmed
              ? "bg-amber-950 text-amber-300 border border-amber-800/60"
              : "bg-zinc-900 text-zinc-400 border border-zinc-700"
          }`}
        >
          Runner: {runnerArmed ? "ARMED" : "DISARMED"}
        </span>
        {drift && drift.status !== "insufficient_data" && (
          <span
            className={`rounded px-2 py-0.5 font-medium ${
              drift.status === "stable"
                ? "bg-emerald-950/70 text-emerald-300 border border-emerald-800/60"
                : drift.status === "warn"
                  ? "bg-amber-950/70 text-amber-300 border border-amber-800/60"
                  : "bg-rose-950/70 text-rose-300 border border-rose-800/60"
            }`}
            title={drift.recommendation}
          >
            PSI: {drift.psi_ln.toFixed(2)} ({drift.status === "stable" ? "Stable" : drift.status === "warn" ? "Warn" : "Drift"})
          </span>
        )}
        <span className="text-zinc-400">
          Barrier: <strong className="text-zinc-200">{gateLabel}</strong> · Human:{" "}
          <strong className="text-emerald-300">
            KB {collector?.keyboard_samples ?? 0} / M {collector?.mouse_samples ?? 0}
          </strong>{" "}·
          Blocked Synthetic: <strong className="text-zinc-300">{rejectedTotal}</strong>
          {health && (
            <>
              {" "}· Motor:{" "}
              <strong className={health.motor_stats.circuit_open ? "text-rose-300" : "text-zinc-200"}>
                {health.motor_stats.circuit_open
                  ? "CB OPEN"
                  : `N:${health.motor_stats.neural_calls}/F:${health.motor_stats.fallback_calls} (${health.motor_stats.last_latency_us}µs)`}
              </strong>
            </>
          )}
        </span>
      </div>
      <div className="flex items-center gap-2">
        {calNote && (
          <span
            className={`text-[11px] select-text ${calNote.isError ? "text-rose-300" : "text-emerald-300"}`}
          >
            {calNote.text}
          </span>
        )}
        <button
          type="button"
          disabled={calBusy}
          onClick={handleNativeCalibrate}
          className="rounded border border-emerald-800/70 bg-emerald-950/60 px-2.5 py-1 text-xs font-medium text-emerald-200 hover:bg-emerald-900/60 disabled:opacity-50"
        >
          {calBusy ? "Calibrating..." : "Auto-Calibrate"}
        </button>
        <button
          type="button"
          disabled={calBusy}
          onClick={handleRollback}
          className="rounded border border-zinc-700 bg-zinc-900 px-2 py-1 text-xs font-medium text-zinc-300 hover:bg-zinc-800 disabled:opacity-50"
        >
          Rollback
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={toggleCollector}
          className="rounded border border-zinc-700 bg-zinc-900 px-2.5 py-1 text-xs font-medium text-zinc-100 hover:bg-zinc-800 disabled:opacity-50"
        >
          {collector?.enabled ? "Pause Collector" : "Start Collector"}
        </button>
      </div>
    </div>
  );
}
