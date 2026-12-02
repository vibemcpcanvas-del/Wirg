import type { ExecutedKeyEvent, QueuedInputItem } from "../ipc/client";

interface InputQueueBarProps {
  queue: QueuedInputItem[];
  recentEvents: ExecutedKeyEvent[];
}

export function InputQueueBar({ queue, recentEvents }: InputQueueBarProps) {
  return (
    <>
      <div className="flex items-center gap-3 overflow-hidden">
        <span className="text-xs text-zinc-500 shrink-0">Input Queue</span>
        <div className="flex items-center gap-2.5 overflow-hidden flex-1">
          {queue.length === 0 ? (
            <span className="text-xs text-zinc-600">등록된 규칙이 없습니다.</span>
          ) : (
            queue.map((item, idx) => {
              const isFront = idx === 0;
              const opacity =
                idx === 0
                  ? "opacity-100"
                  : idx === 1
                  ? "opacity-85"
                  : idx === 2
                  ? "opacity-65"
                  : idx === 3
                  ? "opacity-45"
                  : "opacity-25";
              return (
                <span key={item.id} className="contents">
                  <div
                    title={`dwell ${item.dwell_ms}ms · flight ${item.flight_ms}ms · rollover ${item.rollover_ms}ms`}
                    className={`queue-tile relative px-3.5 py-2 rounded-lg border font-mono text-xs shrink-0 ${opacity} ${
                      isFront
                        ? "border-white bg-zinc-900 text-white"
                        : "border-zinc-800 bg-[#111113] text-zinc-300"
                    }`}
                  >
                    {isFront && (
                      <span className="absolute -top-2 left-1/2 -translate-x-1/2 px-1.5 bg-[#0A0A0B] text-[9px] font-semibold tracking-wider text-zinc-300">
                        NEXT
                      </span>
                    )}
                    <span className="font-semibold">[ {item.key.toUpperCase()} ]</span>{" "}
                    <span className="text-zinc-400">
                      {isFront
                        ? `${item.dwell_ms}ms${item.rollover_ms > 0 ? ` · r${item.rollover_ms}ms` : ""} · ready`
                        : `+${item.offset_seconds.toFixed(2)}s`}
                    </span>
                  </div>
                  {isFront && <span className="text-zinc-600 text-xs shrink-0">←</span>}
                </span>
              );
            })
          )}
        </div>
      </div>

      {recentEvents.length > 0 && (
        <div className="flex items-center gap-2 overflow-hidden text-[11px] font-mono text-zinc-500">
          <span className="shrink-0 text-zinc-400">Recent:</span>
          {recentEvents
            .slice(-4)
            .reverse()
            .map((ev) => (
              <span
                key={ev.id}
                className="px-2 py-0.5 rounded bg-zinc-900/80 border border-zinc-800 text-zinc-300 shrink-0"
              >
                {ev.key.toUpperCase()} ({ev.dwell_ms}ms · {ev.status})
              </span>
            ))}
        </div>
      )}

      <div className="pt-2 border-t border-zinc-900 text-[11px] font-mono text-zinc-500">
        Hotkeys: CAPS_LOCK Arm/Pause · PAUSE Emergency Stop · Manual CAPS_LOCK Control
      </div>
    </>
  );
}
