import React, { useEffect, useState } from "react";
import { Clock, Eye, Gamepad2, Link2, Plus, Send } from "lucide-react";
import {
  AdapterStatusItem,
  InputRule,
  Project,
  QueuedInputItem,
  createProject,
  getAdapterStatus,
  listProjects,
  previewInputQueue,
  proposeRulesFromChat,
  pauseRunner,
  saveProjectRules,
  setActiveProject,
  startRunner,
} from "./ipc/client";

const KEYBOARD_ROWS = [
  ["`", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "="],
  ["TAB", "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "[", "]"],
  ["CAPS", "A", "S", "D", "F", "G", "H", "J", "K", "L", ";", "'"],
  ["SHIFT", "Z", "X", "C", "V", "B", "N", "M", ",", ".", "/", "UP"],
  ["CTRL", "ALT", "SPACE", "LEFT", "DOWN", "RIGHT"],
];

interface ChatItem {
  id: string;
  role: "user" | "assistant";
  text: string;
  proposal?: {
    summary: string;
    rule: InputRule;
    resolved?: "applied" | "cancelled";
  };
}

export default function App() {
  const [projects, setProjects] = useState<Project[]>([]);
  const [activeId, setActiveId] = useState<string>("");
  const [adapters, setAdapters] = useState<AdapterStatusItem[]>([]);
  const [queue, setQueue] = useState<QueuedInputItem[]>([]);
  const [running, setRunning] = useState(false);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [targetWindow, setTargetWindow] = useState("Target: Active Window");
  const [chatInput, setChatInput] = useState("");
  const [errorText, setErrorText] = useState<string | null>(null);
  const [messages, setMessages] = useState<ChatItem[]>([
    {
      id: "m-init",
      role: "assistant",
      text: "자연어로 입력 규칙을 말씀해 주세요. 적용 전 미리보기로 확인합니다.",
      proposal: {
        summary: "SPACE · 3초마다 실행",
        rule: { keys: ["SPACE"], minimum_interval_seconds: 0.5, refresh_interval_seconds: 3 },
      },
    },
  ]);

  const activeProject = projects.find((p) => p.meta.project_id === activeId) ?? projects[0];

  useEffect(() => {
    void (async () => {
      const loaded = await listProjects();
      setProjects(loaded);
      if (loaded.length > 0) {
        setActiveId(loaded[0].meta.project_id);
        setQueue(await previewInputQueue(loaded[0].meta.project_id));
      }
      setAdapters(await getAdapterStatus());
    })();
  }, []);

  useEffect(() => {
    if (!running || queue.length === 0) return;
    const timer = window.setInterval(() => {
      setQueue((prev) => {
        if (prev.length === 0) return prev;
        const [head, ...rest] = prev;
        setActiveKey(head.key.toUpperCase());
        window.setTimeout(() => setActiveKey(null), Math.max(120, head.dwell_ms + 80));
        const nextOffset = Number(((rest[rest.length - 1]?.offset_seconds ?? 1.5) + 0.55).toFixed(2));
        const reordered = rest.map((item, idx) => ({
          ...item,
          offset_seconds: idx === 0 ? 0.0 : Number(Math.max(0.25, item.offset_seconds - 0.42).toFixed(2)),
        }));
        return [
          ...reordered,
          {
            id: `q-${Date.now()}`,
            key: head.key,
            dwell_ms: 48 + Math.floor(Math.random() * 28),
            offset_seconds: nextOffset,
          },
        ];
      });
    }, 950);
    return () => window.clearInterval(timer);
  }, [running, queue.length]);

  async function handleSelectProject(projectId: string) {
    const selected = await setActiveProject(projectId);
    setActiveId(selected.meta.project_id);
    setQueue(await previewInputQueue(selected.meta.project_id));
    setErrorText(null);
  }

  async function handleNewProject() {
    const created = await createProject(`Routine ${projects.length + 1}`);
    setProjects((prev) => [...prev, created]);
    setActiveId(created.meta.project_id);
    setQueue(await previewInputQueue(created.meta.project_id));
  }

  async function handleApplyProposal(messageId: string) {
    if (!activeProject) return;
    const targetMsg = messages.find((m) => m.id === messageId);
    if (!targetMsg?.proposal || targetMsg.proposal.resolved) return;
    try {
      const nextRules = [...activeProject.keymap_data.input_rules, targetMsg.proposal.rule];
      const updated = await saveProjectRules(activeProject.meta.project_id, nextRules);
      setProjects((prev) =>
        prev.map((p) => (p.meta.project_id === updated.meta.project_id ? updated : p))
      );
      setQueue(await previewInputQueue(updated.meta.project_id));
      setMessages((prev) =>
        prev.map((m) =>
          m.id === messageId && m.proposal
            ? { ...m, proposal: { ...m.proposal, resolved: "applied" } }
            : m
        )
      );
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  function handleCancelProposal(messageId: string) {
    setMessages((prev) =>
      prev.map((m) =>
        m.id === messageId && m.proposal
          ? { ...m, proposal: { ...m.proposal, resolved: "cancelled" } }
          : m
      )
    );
  }

  async function handleSendChat(e: React.FormEvent) {
    e.preventDefault();
    const trimmed = chatInput.trim();
    if (!trimmed || !activeProject) return;
    setChatInput("");
    setMessages((prev) => [...prev, { id: `u-${Date.now()}`, role: "user", text: trimmed }]);
    try {
      const res = await proposeRulesFromChat(activeProject.meta.project_id, trimmed);
      const firstRule = res.proposed_rules[0];
      setMessages((prev) => [
        ...prev,
        {
          id: `a-${Date.now() + 1}`,
          role: "assistant",
          text: res.explanation,
          proposal: firstRule
            ? {
                summary: `${firstRule.keys.join(", ").toUpperCase()} · ${
                  firstRule.refresh_interval_seconds
                    ? `${firstRule.refresh_interval_seconds}초마다`
                    : `최소 ${firstRule.minimum_interval_seconds ?? 0}초`
                }`,
                rule: firstRule,
              }
            : undefined,
        },
      ]);
    } catch (err) {
      setMessages((prev) => [
        ...prev,
        { id: `e-${Date.now() + 1}`, role: "assistant", text: `규칙 제안 오류: ${String(err)}` },
      ]);
    }
  }

  function renderAdapterIcon(id: string) {
    if (id === "visual_observer") return <Eye className="w-4 h-4 text-zinc-400" />;
    if (id === "sensor_hook") return <Link2 className="w-4 h-4 text-zinc-400" />;
    if (id === "controller_adapter") return <Gamepad2 className="w-4 h-4 text-zinc-400" />;
    return <Clock className="w-4 h-4 text-zinc-400" />;
  }

  return (
    <div className="h-screen w-screen bg-[#0A0A0B] text-zinc-100 flex flex-col select-none">
      {/* Slim Top Bar */}
      <header className="h-14 border-b border-zinc-800/90 px-5 flex items-center justify-between gap-4 shrink-0">
        <div className="flex items-center gap-4 min-w-0">
          <span className="text-sm font-semibold tracking-tight text-white">Adaptive Runner</span>
          <div className="flex items-center gap-1">
            {projects.map((p) => (
              <button
                key={p.meta.project_id}
                type="button"
                onClick={() => void handleSelectProject(p.meta.project_id)}
                className={`px-3 py-1.5 rounded-lg text-xs font-medium transition ${
                  p.meta.project_id === activeProject?.meta.project_id
                    ? "bg-zinc-800 text-white"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                {p.meta.title}
              </button>
            ))}
            <button
              type="button"
              onClick={() => void handleNewProject()}
              className="w-7 h-7 rounded-lg border border-zinc-800 hover:border-zinc-700 text-zinc-400 hover:text-white flex items-center justify-center transition"
              title="새 프로젝트"
            >
              <Plus className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>

        <div className="flex items-center gap-3">
          <select
            value={targetWindow}
            onChange={(e) => setTargetWindow(e.target.value)}
            className="h-8 px-3 rounded-lg bg-zinc-900 border border-zinc-800 text-xs text-zinc-300 focus:outline-none focus:border-zinc-600"
          >
            <option value="Target: Active Window">Target: Active Window</option>
            <option value="Sandbox (Virtual)">Sandbox (Virtual)</option>
            <option value="I/O Verification Sandbox">I/O Verification Sandbox</option>
          </select>
          <button
            type="button"
            onClick={() => void (async () => { const snap = await startRunner(); setRunning(snap.active); setAdapters(await getAdapterStatus()); })()}
            disabled={running}
            className="h-8 px-4 rounded-lg bg-white text-black hover:bg-zinc-200 disabled:opacity-50 text-xs font-semibold transition"
          >
            Run
          </button>
          <button
            type="button"
            onClick={() => void (async () => { const snap = await pauseRunner(); setRunning(snap.active); setAdapters(await getAdapterStatus()); })()}
            disabled={!running}
            className="h-8 px-4 rounded-lg border border-zinc-700 text-zinc-200 hover:bg-zinc-900 disabled:opacity-40 text-xs font-medium transition"
          >
            Pause
          </button>
        </div>
      </header>

      {/* Main Split */}
      <div className="flex-1 flex min-h-0">
        {/* Left Primary Canvas */}
        <main className="flex-1 flex flex-col justify-between p-6 border-r border-zinc-800/90 min-w-0 overflow-y-auto gap-6">
          {/* 1. Adapters & Observers */}
          <section className="flex flex-col gap-2.5">
            <h2 className="text-xs font-medium text-zinc-500">Adapters & Observers</h2>
            <div className="grid grid-cols-2 xl:grid-cols-4 gap-3">
              {adapters.map((item) => (
                <div
                  key={item.id}
                  className="relative rounded-xl border border-zinc-800/90 bg-[#111113] px-3.5 py-3 flex items-center gap-3"
                >
                  {renderAdapterIcon(item.id)}
                  <div className="min-w-0">
                    <div className="text-xs font-medium text-zinc-100 truncate">{item.label}</div>
                    <div className="text-[11px] text-zinc-500 truncate">{item.detail}</div>
                  </div>
                  <span
                    className={`absolute top-2.5 right-2.5 w-1.5 h-1.5 rounded-full ${
                      item.connected || (running && item.id === "cadence_monitor")
                        ? "bg-emerald-400"
                        : "bg-zinc-600"
                    }`}
                  />
                </div>
              ))}
            </div>
          </section>

          {/* 2. Keyboard ↔ Target Window Patchbay */}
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

            <div className="flex-1 flex flex-col items-center justify-center gap-4 text-[11px] text-zinc-400 min-w-[150px]">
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

            <div className="w-48 h-36 rounded-xl border border-zinc-800 bg-[#111113] flex flex-col shrink-0">
              <div className="h-6 border-b border-zinc-800 px-2.5 flex items-center gap-1">
                <span className="w-1.5 h-1.5 rounded-full bg-zinc-700" />
                <span className="w-1.5 h-1.5 rounded-full bg-zinc-700" />
                <span className="w-1.5 h-1.5 rounded-full bg-zinc-700" />
              </div>
              <div className="flex-1 flex flex-col items-center justify-center px-3 text-center">
                <span className="text-xs font-medium text-zinc-200">{targetWindow}</span>
                <span className="text-[11px] text-zinc-500 mt-1">
                  {running ? "Receiving humanized input" : "Standby"}
                </span>
              </div>
            </div>
          </section>

          {/* 3. Behavior Rules + Sliding Input Queue */}
          <section className="flex flex-col gap-4">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs font-medium text-zinc-300 mr-1">Behavior Rules</span>
              {(activeProject?.keymap_data.input_rules ?? []).map((rule, idx) => (
                <span
                  key={idx}
                  className="px-3 py-1 rounded-full border border-zinc-800 bg-zinc-900/90 text-xs text-zinc-200"
                >
                  {rule.keys.join(", ").toUpperCase()} ·{" "}
                  {rule.refresh_interval_seconds
                    ? `every ${rule.refresh_interval_seconds}s`
                    : `min ${rule.minimum_interval_seconds ?? 0}s`}
                </span>
              ))}
              {errorText && <span className="text-xs text-amber-400">{errorText}</span>}
            </div>

            {/* Sliding Input Queue */}
            <div className="flex items-center gap-3 overflow-hidden">
              <span className="text-xs text-zinc-500 shrink-0">Input Queue</span>
              <div className="flex items-center gap-2.5 overflow-hidden flex-1">
                {queue.map((item, idx) => {
                  const isFront = idx === 0;
                  const opacity = idx === 0 ? "opacity-100" : idx === 1 ? "opacity-85" : idx === 2 ? "opacity-65" : idx === 3 ? "opacity-45" : "opacity-25";
                  return (
                    <React.Fragment key={item.id}>
                      <div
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
                          {isFront ? `${item.dwell_ms}ms · now` : `+${item.offset_seconds.toFixed(2)}s`}
                        </span>
                      </div>
                      {isFront && <span className="text-zinc-600 text-xs shrink-0">←</span>}
                    </React.Fragment>
                  );
                })}
              </div>
            </div>

            <div className="pt-2 border-t border-zinc-900 text-[11px] font-mono text-zinc-500">
              Auto-pause on manual input or mechanical cadence
            </div>
          </section>
        </main>

        {/* Right Monochrome Assistant Drawer */}
        <aside className="w-80 flex flex-col bg-[#0C0C0E] shrink-0">
          <div className="h-12 px-4 border-b border-zinc-800/90 flex items-center justify-between">
            <span className="text-xs font-semibold text-zinc-200">Assistant</span>
            <span className="text-[11px] text-zinc-500">AI Chat</span>
          </div>

          <div className="flex-1 overflow-y-auto p-4 flex flex-col gap-3">
            {messages.map((msg) => (
              <div
                key={msg.id}
                className={`rounded-xl border px-3.5 py-2.5 text-xs leading-relaxed ${
                  msg.role === "user"
                    ? "self-end bg-zinc-800 border-zinc-700 text-white max-w-[85%]"
                    : "self-start bg-[#141417] border-zinc-800 text-zinc-300 w-full"
                }`}
              >
                <p>{msg.text}</p>
                {msg.proposal && (
                  <div className="mt-2.5 pt-2.5 border-t border-zinc-800 flex flex-col gap-2">
                    <div className="text-zinc-100 font-medium">{msg.proposal.summary}</div>
                    {!msg.proposal.resolved ? (
                      <div className="flex gap-2">
                        <button
                          type="button"
                          onClick={() => void handleApplyProposal(msg.id)}
                          className="flex-1 h-7 rounded-lg bg-white text-black hover:bg-zinc-200 text-xs font-semibold transition"
                        >
                          Apply
                        </button>
                        <button
                          type="button"
                          onClick={() => handleCancelProposal(msg.id)}
                          className="flex-1 h-7 rounded-lg border border-zinc-700 text-zinc-300 hover:bg-zinc-900 text-xs font-medium transition"
                        >
                          Cancel
                        </button>
                      </div>
                    ) : (
                      <span className="text-[11px] text-zinc-500">
                        {msg.proposal.resolved === "applied" ? "적용됨" : "취소됨"}
                      </span>
                    )}
                  </div>
                )}
              </div>
            ))}
          </div>

          <form onSubmit={(e) => void handleSendChat(e)} className="p-3 border-t border-zinc-800/90 flex gap-2">
            <input
              value={chatInput}
              onChange={(e) => setChatInput(e.target.value)}
              placeholder="Type a message..."
              className="flex-1 h-9 px-3 rounded-lg bg-[#111113] border border-zinc-800 text-xs text-zinc-100 placeholder:text-zinc-600 focus:outline-none focus:border-zinc-600"
            />
            <button
              type="submit"
              className="w-9 h-9 rounded-lg border border-zinc-800 hover:border-zinc-600 text-zinc-300 flex items-center justify-center transition"
            >
              <Send className="w-3.5 h-3.5" />
            </button>
          </form>
        </aside>
      </div>
    </div>
  );
}
