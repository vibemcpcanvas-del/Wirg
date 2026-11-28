import { Clock, Eye, Gamepad2, Link2 } from "lucide-react";
import type { AdapterStatusItem, RuntimeSnapshot } from "../ipc/client";

interface AdapterStripProps {
  adapters: AdapterStatusItem[];
  snapshot: RuntimeSnapshot | null;
}

function adapterIcon(id: string) {
  if (id === "visual_observer") return <Eye className="w-4 h-4 text-zinc-400" />;
  if (id === "sensor_hook") return <Link2 className="w-4 h-4 text-zinc-400" />;
  if (id === "controller_adapter") return <Gamepad2 className="w-4 h-4 text-zinc-400" />;
  return <Clock className="w-4 h-4 text-zinc-400" />;
}

export function AdapterStrip({ adapters, snapshot }: AdapterStripProps) {
  return (
    <section className="flex flex-col gap-2.5">
      <div className="flex items-center justify-between">
        <h2 className="text-xs font-medium text-zinc-500">Adapters &amp; Observers</h2>
        {snapshot && (
          <span
            className={`text-[11px] font-mono ${
              snapshot.waiting_for_focus
                ? "text-amber-400"
                : snapshot.active
                ? "text-emerald-400"
                : "text-zinc-500"
            }`}
          >
            {snapshot.status_detail} · dispatches={snapshot.dispatched_count}
          </span>
        )}
      </div>
      <div className="grid grid-cols-2 xl:grid-cols-4 gap-3">
        {adapters.map((item) => (
          <div
            key={item.id}
            className="relative rounded-xl border border-zinc-800/90 bg-[#111113] px-3.5 py-3 flex items-center gap-3"
          >
            {adapterIcon(item.id)}
            <div className="min-w-0">
              <div className="text-xs font-medium text-zinc-100 truncate">{item.label}</div>
              <div className="text-[11px] text-zinc-500 truncate">{item.detail}</div>
            </div>
            <span
              className={`absolute top-2.5 right-2.5 w-1.5 h-1.5 rounded-full ${
                item.connected ? "bg-emerald-400" : "bg-amber-400"
              }`}
            />
          </div>
        ))}
      </div>
    </section>
  );
}
