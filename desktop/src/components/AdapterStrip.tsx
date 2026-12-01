import { Clock, Eye, Gamepad2, Link2, RefreshCw, Usb } from "lucide-react";
import type { AdapterStatusItem, HidSerialPortItem, RuntimeSnapshot } from "../ipc/client";

interface AdapterStripProps {
  adapters: AdapterStatusItem[];
  snapshot: RuntimeSnapshot | null;
  hidPorts: HidSerialPortItem[];
  selectedHidPort: string;
  hidConnecting: boolean;
  onSelectHidPort: (portName: string) => void;
  onRefreshHidPorts: () => void;
  onConnectHid: () => void;
  onDisconnectHid?: () => void;
}

function adapterIcon(id: string) {
  if (id === "visual_observer") return <Eye className="w-4 h-4 text-zinc-400" />;
  if (id === "sensor_hook") return <Link2 className="w-4 h-4 text-zinc-400" />;
  if (id === "controller_adapter") return <Gamepad2 className="w-4 h-4 text-zinc-400" />;
  if (id === "hardware_hid") return <Usb className="w-4 h-4 text-zinc-400" />;
  return <Clock className="w-4 h-4 text-zinc-400" />;
}

export function AdapterStrip({
  adapters,
  snapshot,
  hidPorts,
  selectedHidPort,
  hidConnecting,
  onSelectHidPort,
  onRefreshHidPorts,
  onConnectHid,
  onDisconnectHid,
}: AdapterStripProps) {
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
      <div className="grid grid-cols-2 xl:grid-cols-5 gap-3">
        {adapters.map((item) => (
          <div
            key={item.id}
            className={`relative rounded-xl border border-zinc-800/90 bg-[#111113] px-3.5 py-3 flex items-center gap-3 ${
              item.id === "hardware_hid" ? "min-h-[88px] pb-11" : "min-h-[64px]"
            }`}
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
            {item.id === "hardware_hid" && !item.connected && (
              <div className="absolute left-3 right-3 bottom-2 flex items-center gap-1.5">
                <select
                  aria-label="USB HID serial port"
                  value={selectedHidPort}
                  onChange={(event) => onSelectHidPort(event.target.value)}
                  disabled={hidConnecting || hidPorts.length === 0}
                  className="min-w-0 h-6 flex-1 rounded border border-zinc-700 bg-zinc-900 px-1.5 text-[10px] text-zinc-300 disabled:opacity-50"
                >
                  {hidPorts.length === 0 ? (
                    <option value="">No USB CDC ports</option>
                  ) : (
                    hidPorts.map((port) => (
                      <option key={port.port_name} value={port.port_name}>
                        {port.port_name} · {port.vendor_id.toString(16).padStart(4, "0")}:{port.product_id.toString(16).padStart(4, "0")}
                      </option>
                    ))
                  )}
                </select>
                <button
                  type="button"
                  aria-label="Refresh USB HID ports"
                  title="Refresh USB HID ports"
                  onClick={onRefreshHidPorts}
                  disabled={hidConnecting}
                  className="w-6 h-6 shrink-0 flex items-center justify-center rounded border border-zinc-700 text-zinc-400 hover:text-white disabled:opacity-40"
                >
                  <RefreshCw className="w-3 h-3" />
                </button>
                <button
                  type="button"
                  onClick={onConnectHid}
                  disabled={hidConnecting || !selectedHidPort}
                  className="h-6 px-2 shrink-0 flex items-center gap-1 rounded border border-zinc-700 text-[10px] text-zinc-300 hover:text-white disabled:opacity-40"
                >
                  <Link2 className="w-3 h-3" />
                  Connect
                </button>
              </div>
            )}
            {item.id === "hardware_hid" && item.connected && onDisconnectHid && (
              <div className="absolute left-3 right-3 bottom-2 flex items-center justify-end">
                <button
                  type="button"
                  onClick={onDisconnectHid}
                  disabled={hidConnecting}
                  className="h-6 px-2.5 flex items-center gap-1 rounded border border-zinc-700 text-[10px] text-zinc-300 hover:text-rose-300 hover:border-rose-700/60 disabled:opacity-40"
                >
                  Disconnect
                </button>
              </div>
            )}
          </div>
        ))}
      </div>
    </section>
  );
}
