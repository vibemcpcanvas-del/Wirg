import { Activity, ChevronDown, ChevronUp, Database, Fingerprint, Minimize2, RotateCcw } from "lucide-react";
import type { CadenceSeriesSnapshot, HabitProfilerStatus } from "../ipc/client";
import { CadenceMonitorPanel } from "./CadenceMonitorPanel";

export type RibbonTab = "profiler" | "monitor" | "archive" | null;

interface RibbonMenuProps {
  activeTab: RibbonTab;
  onSelectTab: (tab: RibbonTab) => void;
  profilerStatus: HabitProfilerStatus | null;
  cadenceSeries: CadenceSeriesSnapshot | null;
  rotatedArchiveCount?: number;
  onToggleProfiler: (enabled: boolean) => void;
  onToggleLogging: (enabled: boolean) => void;
  onResetProfiler: () => void;
  onMinimizeToTray: () => void;
  autoPauseOnHumanInput: boolean;
  onToggleAutoPause: (enabled: boolean) => void;
}

export function RibbonMenu({
  activeTab,
  onSelectTab,
  profilerStatus,
  cadenceSeries,
  rotatedArchiveCount,
  onToggleProfiler,
  onToggleLogging,
  onResetProfiler,
  onMinimizeToTray,
  autoPauseOnHumanInput,
  onToggleAutoPause,
}: RibbonMenuProps) {
  const enabled = profilerStatus?.enabled ?? true;
  const loggingEnabled = profilerStatus?.logging_enabled ?? true;
  const state = profilerStatus?.state ?? "collecting";

  const stateBadge =
    !enabled || state === "off"
      ? { label: "OFF", cls: "text-zinc-500" }
      : state === "auto_paused_converged"
      ? { label: "AUTO · 수렴 완료", cls: "text-emerald-400" }
      : { label: "AUTO · 백그라운드", cls: "text-zinc-300" };

  function toggleTab(tab: Exclude<RibbonTab, null>) {
    onSelectTab(activeTab === tab ? null : tab);
  }

  return (
    <div className="border-b border-zinc-800/90 bg-[#0D0D10] shrink-0">
      {/* Slim Modern Black Ribbon Strip */}
      <div className="h-9 px-5 flex items-center justify-between gap-4">
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={() => toggleTab("profiler")}
            className={`h-6 px-2.5 rounded-md text-[11px] font-medium flex items-center gap-1.5 border transition ${
              activeTab === "profiler"
                ? "bg-zinc-800 border-zinc-600 text-white"
                : "border-transparent text-zinc-400 hover:text-zinc-200 hover:bg-zinc-900"
            }`}
          >
            <Fingerprint className="w-3 h-3" />
            <span>Habit Profiler</span>
            <span className={`text-[10px] font-mono ${stateBadge.cls}`}>{stateBadge.label}</span>
          </button>

          <button
            type="button"
            onClick={() => toggleTab("monitor")}
            className={`h-6 px-2.5 rounded-md text-[11px] font-medium flex items-center gap-1.5 border transition ${
              activeTab === "monitor"
                ? "bg-zinc-800 border-zinc-600 text-white"
                : "border-transparent text-zinc-400 hover:text-zinc-200 hover:bg-zinc-900"
            }`}
          >
            <Activity className="w-3 h-3" />
            <span>Monitor Graph</span>
          </button>

          <button
            type="button"
            onClick={() => toggleTab("archive")}
            className={`h-6 px-2.5 rounded-md text-[11px] font-medium flex items-center gap-1.5 border transition ${
              activeTab === "archive"
                ? "bg-zinc-800 border-zinc-600 text-white"
                : "border-transparent text-zinc-400 hover:text-zinc-200 hover:bg-zinc-900"
            }`}
          >
            <Database className="w-3 h-3" />
            <span>.arlog Archive</span>
            <span className="text-[10px] font-mono text-zinc-500">
              {loggingEnabled ? `${profilerStatus?.log_record_count ?? 0}` : "OFF"}
            </span>
          </button>
        </div>

        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={onMinimizeToTray}
            className="text-[11px] text-zinc-400 hover:text-white flex items-center gap-1 transition"
            title="작업 표시줄 트레이로 최소화 (백그라운드 수집 유지)"
          >
            <Minimize2 className="w-3 h-3" />
            <span>트레이로 최소화</span>
          </button>
          <button
            type="button"
            onClick={() => onSelectTab(activeTab ? null : "profiler")}
            className="text-[11px] text-zinc-500 hover:text-zinc-300 flex items-center gap-1 transition"
          >
            <span>{activeTab ? "패널 접기" : "모듈 설정"}</span>
            {activeTab ? <ChevronUp className="w-3 h-3" /> : <ChevronDown className="w-3 h-3" />}
          </button>
        </div>
      </div>

      {/* Expandable Ribbon Panel */}
      {activeTab === "profiler" && (
        <div className="px-5 py-3.5 border-t border-zinc-800/80 bg-[#111114] flex flex-wrap items-center justify-between gap-4">
          <div className="flex flex-wrap items-center gap-5">
            <label className="flex items-center gap-2.5 cursor-pointer">
              <input
                type="checkbox"
                checked={enabled}
                onChange={(e) => onToggleProfiler(e.target.checked)}
                className="accent-white w-3.5 h-3.5"
              />
              <div className="flex flex-col">
                <span className="text-xs font-medium text-zinc-100">
                  키보드·마우스 습관 자동 프로파일링 (Auto)
                </span>
                <span className="text-[11px] text-zinc-500">
                  평소 입력을 백그라운드에서 조용히 학습하며 통계 수렴 시 자동 정지합니다.
                </span>
              </div>
            </label>

            <div className="h-7 w-px bg-zinc-800 hidden sm:block" />

            <label className="flex items-center gap-2.5 cursor-pointer">
              <input
                type="checkbox"
                checked={autoPauseOnHumanInput}
                onChange={(e) => onToggleAutoPause(e.target.checked)}
                className="accent-white w-3.5 h-3.5"
              />
              <div className="flex flex-col">
                <span className="text-xs font-medium text-zinc-100">
                  수동 입력 감지 시 자동 일시정지
                </span>
                <span className="text-[11px] text-zinc-500">
                  기본 OFF · CAPS_LOCK으로 직접 시작/정지합니다.
                </span>
              </div>
            </label>

            <div className="h-7 w-px bg-zinc-800 hidden sm:block" />

            <div className="flex items-center gap-4 text-[11px] font-mono text-zinc-400">
              <span>
                상태: <strong className={stateBadge.cls}>{stateBadge.label}</strong>
              </span>
              <span>
                KB 표본: <strong className="text-zinc-200">{profilerStatus?.keyboard_samples ?? 0}</strong>
              </span>
              <span>
                Mouse 표본: <strong className="text-zinc-200">{profilerStatus?.mouse_samples ?? 0}</strong>
              </span>
              <span>
                프로파일:{" "}
                <strong className="text-zinc-200">
                  {profilerStatus?.keyboard_calibration.custom ? ".arprof 적용됨" : "기본 인체 모델"}
                </strong>
              </span>
            </div>
          </div>

          <button
            type="button"
            onClick={onResetProfiler}
            className="h-7 px-2.5 rounded-md border border-zinc-800 hover:border-zinc-600 text-[11px] text-zinc-300 hover:text-white flex items-center gap-1.5 transition"
            title="수렴 상태를 초기화하고 백그라운드 수집을 다시 시작합니다"
          >
            <RotateCcw className="w-3 h-3" />
            <span>수집 재시작</span>
          </button>
        </div>
      )}

      {activeTab === "monitor" && (
        <div className="px-5 py-3.5 border-t border-zinc-800/80 bg-[#111114]">
          <CadenceMonitorPanel series={cadenceSeries} />
        </div>
      )}

      {activeTab === "archive" && (
        <div className="px-5 py-3.5 border-t border-zinc-800/80 bg-[#111114] flex flex-wrap items-center justify-between gap-4">
          <label className="flex items-center gap-2.5 cursor-pointer">
            <input
              type="checkbox"
              checked={loggingEnabled}
              onChange={(e) => onToggleLogging(e.target.checked)}
              className="accent-white w-3.5 h-3.5"
            />
            <div className="flex flex-col">
              <span className="text-xs font-medium text-zinc-100">
                전용 시계열 로깅 모듈 (.arlog · 비동기 Writer · 10MB Gzip 로테이션)
              </span>
              <span className="text-[11px] text-zinc-500">
                습관 표본과 패시브 감시 시계열을 비간섭 append-only 파일로 보존합니다.
              </span>
            </div>
          </label>

          <div className="flex flex-wrap items-center gap-4 text-[11px] font-mono text-zinc-400">
            <span>
              누적 레코드: <strong className="text-zinc-200">{profilerStatus?.log_record_count ?? 0}</strong>
            </span>
            <span>
              아카이브(.gz):{" "}
              <strong className="text-zinc-200">
                {rotatedArchiveCount ?? cadenceSeries?.log_stats.rotated_archive_count ?? 0}
              </strong>
            </span>
            <span className="truncate max-w-[300px]" title={profilerStatus?.profile_path ?? ""}>
              프로파일: <strong className="text-zinc-300">habit-profile.arprof</strong>
            </span>
            <span className="truncate max-w-[300px]" title={profilerStatus?.log_path ?? ""}>
              로그: <strong className="text-zinc-300">session.arlog</strong>
            </span>
          </div>
        </div>
      )}
    </div>
  );
}
