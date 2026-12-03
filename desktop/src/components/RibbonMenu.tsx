import { Activity, ChevronDown, ChevronUp, Minimize2 } from "lucide-react";
import type { CadenceSeriesSnapshot } from "../ipc/client";
import { CadenceMonitorPanel } from "./CadenceMonitorPanel";

export type RibbonTab = "monitor" | null;

interface RibbonMenuProps {
  activeTab: RibbonTab;
  onSelectTab: (tab: RibbonTab) => void;
  cadenceSeries: CadenceSeriesSnapshot | null;
  onMinimizeToTray: () => void;
  autoPauseOnHumanInput: boolean;
  onToggleAutoPause: (enabled: boolean) => void;
}

export function RibbonMenu({
  activeTab,
  onSelectTab,
  cadenceSeries,
  onMinimizeToTray,
  autoPauseOnHumanInput,
  onToggleAutoPause,
}: RibbonMenuProps) {
  function toggleMonitor() {
    onSelectTab(activeTab === "monitor" ? null : "monitor");
  }

  return (
    <div className="border-b border-zinc-800/90 bg-[#0D0D10] shrink-0">
      <div className="h-9 px-5 flex items-center justify-between gap-4">
        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={toggleMonitor}
            className={`h-6 px-2.5 rounded-md text-[11px] font-medium flex items-center gap-1.5 border transition ${
              activeTab === "monitor"
                ? "bg-zinc-800 border-zinc-600 text-white"
                : "border-transparent text-zinc-400 hover:text-zinc-200 hover:bg-zinc-900"
            }`}
          >
            <Activity className="w-3 h-3" />
            <span>Monitor Graph</span>
          </button>

          <label className="flex items-center gap-1.5 text-[11px] text-zinc-400 hover:text-zinc-200 cursor-pointer select-none">
            <input
              type="checkbox"
              checked={autoPauseOnHumanInput}
              onChange={(e) => onToggleAutoPause(e.target.checked)}
              className="accent-white rounded"
            />
            <span>수동 입력 시 자동 일시정지</span>
          </label>

          <span className="hidden md:inline text-[11px] font-mono text-zinc-500">
            CAPS_LOCK 실행/정지 · PAUSE 긴급정지
          </span>
        </div>

        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={onMinimizeToTray}
            className="text-[11px] text-zinc-400 hover:text-white flex items-center gap-1 transition"
            title="작업 표시줄 트레이로 최소화"
          >
            <Minimize2 className="w-3 h-3" />
            <span>트레이로 최소화</span>
          </button>
          <button
            type="button"
            onClick={toggleMonitor}
            className="text-[11px] text-zinc-500 hover:text-zinc-300 flex items-center gap-1 transition"
          >
            <span>{activeTab === "monitor" ? "그래프 접기" : "그래프 보기"}</span>
            {activeTab === "monitor" ? <ChevronUp className="w-3 h-3" /> : <ChevronDown className="w-3 h-3" />}
          </button>
        </div>
      </div>

      {activeTab === "monitor" && (
        <div className="px-5 py-3 border-t border-zinc-800/80 bg-[#0A0A0D]">
          <CadenceMonitorPanel series={cadenceSeries} />
        </div>
      )}
    </div>
  );
}
