import type { RuntimeSnapshot } from "../ipc/client";

const KEYBOARD_ROWS = [
  ["`", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "="],
  ["TAB", "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "[", "]"],
  ["CAPS", "A", "S", "D", "F", "G", "H", "J", "K", "L", ";", "'"],
  ["SHIFT", "Z", "X", "C", "V", "B", "N", "M", ",", ".", "/", "UP"],
  ["CTRL", "ALT", "SPACE", "LEFT", "DOWN", "RIGHT"],
];

interface KeyboardReactorProps {
  activeKey: string | null;
  isWindowsTarget: boolean;
  selectedTitle: string;
  snapshot: RuntimeSnapshot | null;
  running: boolean;
}

export function KeyboardReactor({
  activeKey,
  isWindowsTarget,
  selectedTitle,
  snapshot,
  running,
}: KeyboardReactorProps) {
  return (
    <section className="py-4 border-y border-zinc-800/80 flex items-center justify-between gap-6">
      <div className="rounded-xl border border-zinc-800 bg-[#111113] p-3 flex flex-col gap-1.5 shrink-0">
        {KEYBOARD_ROWS.map((row, rowIdx) => (
          <div key={rowIdx} className="flex gap-1">
            {row.map((key) => {
              const lit = activeKey === key;
              return (
                <div
                  key={key}
                  className={`h-7 px-2 min-w-[26px] rounded border text-[10px] font-mono flex items-center justify-center transition ${
                    key === "SPACE" ? "flex-1 min-w-[110px]" : ""
                  } ${
                    lit
                      ? "bg-white text-black border-white"
                      : "bg-zinc-900/90 text-zinc-400 border-zinc-800"
                  }`}
                >
                  {key}
                </div>
              );
            })}
          </div>
        ))}
      </div>

      <div className="flex-1 flex flex-col items-center justify-center gap-4 text-[11px] text-zinc-400 min-w-[140px]">
        <div className="w-full flex items-center gap-2">
          <div className={`h-px flex-1 transition ${activeKey ? "bg-white" : "bg-zinc-700"}`} />
          <span className={activeKey ? "text-white font-medium" : "text-zinc-400"}>
            → Key Out
          </span>
          <div className={`h-px flex-1 transition ${activeKey ? "bg-white" : "bg-zinc-700"}`} />
        </div>
        <div className="w-full flex items-center gap-2">
          <div className="h-px flex-1 bg-zinc-800" />
          <span className="text-zinc-500">← Focus / Override In</span>
          <div className="h-px flex-1 bg-zinc-800" />
        </div>
      </div>

      <div className="w-52 h-36 rounded-xl border border-zinc-800 bg-[#111113] flex flex-col shrink-0">
        <div className="h-6 border-b border-zinc-800 px-2.5 flex items-center justify-between">
          <div className="flex items-center gap-1">
            <span className="w-1.5 h-1.5 rounded-full bg-zinc-700" />
            <span className="w-1.5 h-1.5 rounded-full bg-zinc-700" />
            <span className="w-1.5 h-1.5 rounded-full bg-zinc-700" />
          </div>
          <span className="text-[10px] font-mono text-zinc-500">
            {isWindowsTarget ? "WIN32" : "VIRTUAL"}
          </span>
        </div>
        <div className="flex-1 flex flex-col items-center justify-center px-3 text-center">
          <span className="text-xs font-medium text-zinc-200 line-clamp-2">{selectedTitle}</span>
          <span className="text-[11px] text-zinc-500 mt-1">
            {snapshot?.waiting_for_focus
              ? "Waiting for window focus"
              : running
              ? isWindowsTarget
                ? "Sending SendInput"
                : "Simulating rule dispatch"
              : "Automation Idle"}
          </span>
        </div>
      </div>
    </section>
  );
}
