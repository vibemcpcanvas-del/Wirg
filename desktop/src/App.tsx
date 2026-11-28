import React, { useEffect, useState } from "react";
import {
  Check,
  Clock,
  Download,
  Eye,
  Gamepad2,
  KeyRound,
  Link2,
  Pencil,
  Plus,
  RefreshCw,
  Save,
  Send,
  Upload,
  X,
} from "lucide-react";
import {
  AdapterStatusItem,
  AssistantStatus,
  BehaviorRule,
  ExecutedKeyEvent,
  InputRule,
  Project,
  QueuedInputItem,
  ReactionWindowDef,
  RuntimeSnapshot,
  StateVarDef,
  TimerPoolDef,
  WindowTarget,
  configureTarget,
  createProject,
  deleteProject,
  enumerateWindows,
  exportProjectJson,
  getAdapterStatus,
  getAssistantStatus,
  getRuntimeSnapshot,
  importProjectJson,
  listProjects,
  pauseRunner,
  previewInputQueue,
  proposeRulesFromChat,
  renameProject,
  saveProject,
  saveProjectChat,
  saveProjectRules,
  setActiveProject,
  setAssistantApiKey,
  setAssistantModel,
  startRunner,
  subscribeRunnerEvents,
} from "./ipc/client";

const KEYBOARD_ROWS = [
  ["`", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "="],
  ["TAB", "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "[", "]"],
  ["CAPS", "A", "S", "D", "F", "G", "H", "J", "K", "L", ";", "'"],
  ["SHIFT", "Z", "X", "C", "V", "B", "N", "M", ",", ".", "/", "UP"],
  ["CTRL", "ALT", "SPACE", "LEFT", "DOWN", "RIGHT"],
];

interface ChatProposal {
  rules: InputRule[];
  stateVars?: StateVarDef[];
  timerPools?: TimerPoolDef[];
  reactionWindows?: ReactionWindowDef[];
  behaviorRules?: BehaviorRule[];
  modelUsed: string;
  usedRemote: boolean;
  resolved?: "applied" | "cancelled";
}

function formatBehaviorRuleLabel(rule: BehaviorRule): string {
  const trig =
    rule.trigger.kind === "on_key"
      ? `ON ${rule.trigger.key.toUpperCase()}`
      : rule.trigger.kind === "on_interval"
      ? `EVERY ${rule.trigger.seconds}s`
      : rule.trigger.kind === "on_timer_expire"
      ? `EXPIRE ${rule.trigger.pool_id}`
      : `SIG ${rule.trigger.signal}`;
  const eff = (rule.effects ?? [])
    .map((e) => {
      if (e.kind === "cycle_var") return `Cycle(${e.var} ${e.min}..${e.max})`;
      if (e.kind === "trigger_pool") return `Pool(${e.pool_id}${e.key_by_var ? `@${e.key_by_var}` : ""})`;
      if (e.kind === "cancel_window") return `Cancel(${e.window_id})`;
      if (e.kind === "open_window") return `Open(${e.window_id})`;
      if (e.kind === "dispatch_keys") return `Key(${e.keys.join("+").toUpperCase()})`;
      return e.kind;
    })
    .join(", ");
  return eff ? `${trig} → ${eff}` : trig;
}

interface ChatItem {
  id: string;
  role: "user" | "assistant";
  text: string;
  proposal?: ChatProposal;
}

const DEFAULT_WELCOME_MESSAGE: ChatItem = {
  id: "m-init",
  role: "assistant",
  text: "자연어로 입력 규칙을 말씀해 주세요. (예: \"D키 19초마다 그리고 방향키 위 2초마다 눌러줘\") 적용 전 미리보기로 확인합니다.",
  proposal: {
    rules: [{ keys: ["d"], minimum_interval_seconds: 0.5, refresh_interval_seconds: 19 }],
    modelUsed: "preset",
    usedRemote: false,
  },
};

function formatRuleLabel(rule: InputRule): string {
  const keys = rule.keys.join(", ").toUpperCase();
  const timing = rule.refresh_interval_seconds
    ? `every ${rule.refresh_interval_seconds}s`
    : `min ${rule.minimum_interval_seconds ?? 0}s`;
  return `${keys} · ${timing}`;
}

function hydrateChatHistory(raw: Record<string, unknown>[]): ChatItem[] {
  if (!Array.isArray(raw) || raw.length === 0) {
    return [DEFAULT_WELCOME_MESSAGE];
  }
  const items: ChatItem[] = [];
  for (let i = 0; i < raw.length; i++) {
    const entry = raw[i];
    if (!entry || typeof entry !== "object") continue;
    const role = entry.role === "user" ? "user" : "assistant";
    const text = String(entry.text ?? entry.content ?? "");
    const prop = entry.proposal as ChatProposal | undefined;
    items.push({
      id: String(entry.id ?? `h-${i}`),
      role,
      text,
      proposal: prop && Array.isArray(prop.rules) ? prop : undefined,
    });
  }
  return items.length > 0 ? items : [DEFAULT_WELCOME_MESSAGE];
}

export default function App() {
  const [projects, setProjects] = useState<Project[]>([]);
  const [activeId, setActiveId] = useState<string>("");
  const [editingProjectId, setEditingProjectId] = useState<string | null>(null);
  const [editingTitle, setEditingTitle] = useState<string>("");

  const [adapters, setAdapters] = useState<AdapterStatusItem[]>([]);
  const [queue, setQueue] = useState<QueuedInputItem[]>([]);
  const [recentEvents, setRecentEvents] = useState<ExecutedKeyEvent[]>([]);
  const [snapshot, setSnapshot] = useState<RuntimeSnapshot | null>(null);
  const [activeKey, setActiveKey] = useState<string | null>(null);

  const [windows, setWindows] = useState<WindowTarget[]>([
    { title: "Sandbox (Virtual)", is_virtual: true },
  ]);
  const [selectedTitle, setSelectedTitle] = useState<string>("Sandbox (Virtual)");
  const [targetConfirmed, setTargetConfirmed] = useState<boolean>(false);

  const [manualRuleKind, setManualRuleKind] = useState<"periodic" | "cycle" | "pool" | "gate">("periodic");
  const [manualKey, setManualKey] = useState<string>("d");
  const [manualRefresh, setManualRefresh] = useState<string>("15");
  const [manualParamA, setManualParamA] = useState<string>("pos");
  const [manualParamB, setManualParamB] = useState<string>("3");
  const [manualPoolPolicy, setManualPoolPolicy] = useState<"refresh_oldest" | "relocate_keep_expiry">("refresh_oldest");
  const [showAddRule, setShowAddRule] = useState<boolean>(false);

  const [chatInput, setChatInput] = useState<string>("");
  const [chatBusy, setChatBusy] = useState<boolean>(false);
  const [messages, setMessages] = useState<ChatItem[]>([DEFAULT_WELCOME_MESSAGE]);

  const [assistantStatus, setAssistantStatus] = useState<AssistantStatus>({
    has_api_key: false,
    key_source: "none",
    selected_model: "gpt-6-luna",
    available_models: ["gpt-6-luna", "gemini-3-8-flash", "deepseek-v4-1-flash-1017"],
  });
  const [showAiSettings, setShowAiSettings] = useState<boolean>(false);
  const [apiKeyDraft, setApiKeyDraft] = useState<string>("");
  const [errorText, setErrorText] = useState<string | null>(null);
  const [saveNotice, setSaveNotice] = useState<string | null>(null);
  const chatEndRef = React.useRef<HTMLDivElement | null>(null);
  const importInputRef = React.useRef<HTMLInputElement | null>(null);
  const saveTimerRef = React.useRef<number | null>(null);

  function flashSaved(label = "✓ 저장됨") {
    setSaveNotice(label);
    if (saveTimerRef.current) window.clearTimeout(saveTimerRef.current);
    saveTimerRef.current = window.setTimeout(() => setSaveNotice(null), 2000);
  }

  useEffect(() => {
    chatEndRef.current?.scrollIntoView({ behavior: "auto" });
  }, [messages.length, activeId]);

  const activeProject = projects.find((p) => p.meta.project_id === activeId) ?? projects[0];
  const selectedWindowObj = windows.find((w) => w.title === selectedTitle);
  const isWindowsTarget = Boolean(selectedWindowObj && !selectedWindowObj.is_virtual);
  const running = Boolean(snapshot?.active);

  async function refreshWindowsList() {
    try {
      const list = await enumerateWindows();
      if (list.length > 0) {
        setWindows(list);
        if (!list.some((w) => w.title === selectedTitle)) {
          setSelectedTitle(list[0].title);
          setTargetConfirmed(false);
          const snap = await configureTarget(
            list[0].is_virtual ? "virtual" : "windows",
            list[0].title,
            false
          );
          setSnapshot(snap);
        }
      }
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function syncProjectUi(project: Project, availableWindows: WindowTarget[]) {
    setActiveId(project.meta.project_id);
    setMessages(hydrateChatHistory(project.chat_history));
    const savedWindow = project.settings?.target_window || "Sandbox (Virtual)";
    const matchedWindow = availableWindows.find((w) => w.title === savedWindow);
    setSelectedTitle(matchedWindow ? matchedWindow.title : "Sandbox (Virtual)");
    setTargetConfirmed(false);
    if (project.settings?.assistant_model) {
      setAssistantStatus((prev) => ({
        ...prev,
        selected_model: project.settings?.assistant_model || prev.selected_model,
      }));
    }
    setQueue(await previewInputQueue(project.meta.project_id));
  }

  useEffect(() => {
    void (async () => {
      try {
        const [loaded, winList, aStatus, snap, adapterList] = await Promise.all([
          listProjects(),
          enumerateWindows(),
          getAssistantStatus(),
          getRuntimeSnapshot(),
          getAdapterStatus(),
        ]);
        const effectiveWindows = winList.length > 0 ? winList : windows;
        if (winList.length > 0) setWindows(winList);
        setProjects(loaded);
        setAssistantStatus(aStatus);
        if (loaded.length > 0) {
          await syncProjectUi(loaded[0], effectiveWindows);
        }
        setSnapshot(snap);
        setRecentEvents(snap.recent_events ?? []);
        setAdapters(adapterList);
      } catch (err) {
        setErrorText(String(err));
      }
    })();
  }, []);

  // Subscribe to real-time backend dispatch & authority state events (plus light sync fallback while active).
  useEffect(() => {
    let cleanup: (() => void) | undefined;
    let highlightTimer: number | undefined;
    void subscribeRunnerEvents(
      (ev) => {
        setActiveKey(ev.key.toUpperCase());
        if (highlightTimer) window.clearTimeout(highlightTimer);
        highlightTimer = window.setTimeout(
          () => setActiveKey(null),
          Math.max(110, ev.dwell_ms + 40)
        );
        setRecentEvents((prev) => [...prev.slice(-15), ev]);
        if (activeId) {
          void previewInputQueue(activeId).then(setQueue).catch(() => {});
        }
      },
      (snap) => {
        setSnapshot(snap);
        if (snap.recent_events) setRecentEvents(snap.recent_events);
        void getAdapterStatus().then(setAdapters).catch(() => {});
      }
    ).then((fn) => {
      cleanup = fn;
    });

    return () => {
      if (highlightTimer) window.clearTimeout(highlightTimer);
      cleanup?.();
    };
  }, [activeId]);

  useEffect(() => {
    if (!running) return;
    const poll = window.setInterval(() => {
      void (async () => {
        try {
          const [snap, adapterList] = await Promise.all([
            getRuntimeSnapshot(),
            getAdapterStatus(),
          ]);
          setSnapshot(snap);
          setRecentEvents(snap.recent_events ?? []);
          setAdapters(adapterList);
        } catch {
          // ignore transient poll failures
        }
      })();
    }, 650);
    return () => window.clearInterval(poll);
  }, [running]);

  async function persistMessages(projectId: string, nextMessages: ChatItem[]) {
    setMessages(nextMessages);
    try {
      const updated = await saveProjectChat(
        projectId,
        nextMessages as unknown as Record<string, unknown>[]
      );
      setProjects((prev) =>
        prev.map((p) => (p.meta.project_id === updated.meta.project_id ? updated : p))
      );
    } catch {
      // non-fatal during transient offline fallback
    }
  }

  async function handleSelectProject(projectId: string) {
    try {
      const selected = await setActiveProject(projectId);
      await syncProjectUi(selected, windows);
      setAdapters(await getAdapterStatus());
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleNewProject() {
    try {
      const created = await createProject(`Routine ${projects.length + 1}`);
      setProjects((prev) => [...prev, created]);
      await syncProjectUi(created, windows);
      flashSaved("✓ 새 프로젝트 생성됨");
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleSaveCurrentProject() {
    if (!activeProject) return;
    try {
      const updated = await saveProject({
        projectId: activeProject.meta.project_id,
        title: activeProject.meta.title,
        rules: activeProject.keymap_data.input_rules,
        chatHistory: messages as unknown as Record<string, unknown>[],
        settings: {
          target_mode: isWindowsTarget ? "windows" : "virtual",
          target_window: selectedTitle,
          assistant_model: assistantStatus.selected_model,
        },
      });
      setProjects((prev) =>
        prev.map((p) => (p.meta.project_id === updated.meta.project_id ? updated : p))
      );
      flashSaved("✓ 저장됨");
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleExportProject() {
    if (!activeProject) return;
    try {
      await handleSaveCurrentProject();
      const jsonText = await exportProjectJson(activeProject.meta.project_id);
      const safeName = `${activeProject.meta.title.replace(/[\\/:*?"<>|]/g, "_") || "project"}.json`;
      const winAny = window as unknown as {
        showSaveFilePicker?: (opts: unknown) => Promise<{
          createWritable: () => Promise<{ write: (data: string) => Promise<void>; close: () => Promise<void> }>;
        }>;
      };
      if (typeof winAny.showSaveFilePicker === "function") {
        try {
          const handle = await winAny.showSaveFilePicker({
            suggestedName: safeName,
            types: [{ description: "Adaptive Runner Project", accept: { "application/json": [".json"] } }],
          });
          const writable = await handle.createWritable();
          await writable.write(jsonText);
          await writable.close();
          flashSaved("✓ 내보내기 완료");
          return;
        } catch (pickerErr) {
          if ((pickerErr as { name?: string })?.name === "AbortError") return;
        }
      }
      const blob = new Blob([jsonText], { type: "application/json;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const anchor = document.createElement("a");
      anchor.href = url;
      anchor.download = safeName;
      document.body.appendChild(anchor);
      anchor.click();
      anchor.remove();
      URL.revokeObjectURL(url);
      flashSaved("✓ 내보내기 완료");
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleImportFile(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    try {
      const rawJson = await file.text();
      const imported = await importProjectJson(rawJson);
      setProjects((prev) => [...prev, imported]);
      await syncProjectUi(imported, windows);
      setAdapters(await getAdapterStatus());
      flashSaved("✓ 불러오기 완료");
      setErrorText(null);
    } catch (err) {
      setErrorText(`불러오기 실패: ${String(err)}`);
    }
  }

  async function handleCommitRename(projectId: string) {
    const trimmed = editingTitle.trim();
    setEditingProjectId(null);
    if (!trimmed) return;
    try {
      const updated = await renameProject(projectId, trimmed);
      setProjects((prev) =>
        prev.map((p) => (p.meta.project_id === updated.meta.project_id ? updated : p))
      );
      flashSaved("✓ 이름 저장됨");
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleDeleteProject(e: React.MouseEvent, projectId: string) {
    e.stopPropagation();
    if (projects.length <= 1) {
      setErrorText("마지막 프로젝트는 삭제할 수 없습니다.");
      return;
    }
    try {
      const remaining = await deleteProject(projectId);
      setProjects(remaining);
      const nextActive = remaining.find((p) => p.meta.project_id === activeId) ?? remaining[0];
      if (nextActive) {
        await syncProjectUi(nextActive, windows);
      }
      flashSaved("✓ 삭제됨");
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleTargetChange(title: string) {
    setSelectedTitle(title);
    const targetObj = windows.find((w) => w.title === title);
    const isWin = Boolean(targetObj && !targetObj.is_virtual);
    const nextConfirmed = isWin ? false : true;
    setTargetConfirmed(false);
    try {
      const snap = await configureTarget(isWin ? "windows" : "virtual", title, nextConfirmed && !isWin);
      setSnapshot(snap);
      setAdapters(await getAdapterStatus());
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleConfirmToggle(checked: boolean) {
    setTargetConfirmed(checked);
    try {
      const snap = await configureTarget(
        isWindowsTarget ? "windows" : "virtual",
        selectedTitle,
        checked
      );
      setSnapshot(snap);
      setAdapters(await getAdapterStatus());
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleStartRunner() {
    try {
      await configureTarget(
        isWindowsTarget ? "windows" : "virtual",
        selectedTitle,
        isWindowsTarget ? targetConfirmed : true
      );
      const snap = await startRunner();
      setSnapshot(snap);
      setAdapters(await getAdapterStatus());
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handlePauseRunner() {
    try {
      const snap = await pauseRunner();
      setSnapshot(snap);
      setActiveKey(null);
      setAdapters(await getAdapterStatus());
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleRemovePrimitive(
    kind: "state_vars" | "timer_pools" | "reaction_windows" | "behavior_rules",
    index: number
  ) {
    if (!activeProject) return;
    try {
      const current = activeProject.keymap_data[kind] ?? [];
      const nextList = current.filter((_, i) => i !== index);
      const updated = await saveProject({
        projectId: activeProject.meta.project_id,
        keymapData: {
          ...activeProject.keymap_data,
          [kind]: nextList,
        },
      });
      setProjects((prev) =>
        prev.map((p) => (p.meta.project_id === updated.meta.project_id ? updated : p))
      );
      flashSaved("✓ 저장됨");
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleRemoveRule(index: number) {
    if (!activeProject) return;
    try {
      const nextRules = activeProject.keymap_data.input_rules.filter((_, i) => i !== index);
      const updated = await saveProjectRules(activeProject.meta.project_id, nextRules);
      setProjects((prev) =>
        prev.map((p) => (p.meta.project_id === updated.meta.project_id ? updated : p))
      );
      setQueue(await previewInputQueue(updated.meta.project_id));
      flashSaved("✓ 저장됨");
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleAddManualRule(e: React.FormEvent) {
    e.preventDefault();
    if (!activeProject) return;
    const key = manualKey.trim();
    const sec = parseFloat(manualRefresh);
    try {
      if (manualRuleKind === "periodic") {
        if (!key || !Number.isFinite(sec) || sec <= 0) {
          setErrorText("키와 유효한 반복 초(>0)를 입력해 주세요.");
          return;
        }
        const nextRules: InputRule[] = [
          ...activeProject.keymap_data.input_rules,
          {
            keys: [key],
            minimum_interval_seconds: Math.min(0.5, sec),
            refresh_interval_seconds: sec,
          },
        ];
        const updated = await saveProjectRules(activeProject.meta.project_id, nextRules);
        setProjects((prev) =>
          prev.map((p) => (p.meta.project_id === updated.meta.project_id ? updated : p))
        );
        setQueue(await previewInputQueue(updated.meta.project_id));
      } else {
        const km = activeProject.keymap_data;
        const nextStateVars = [...(km.state_vars ?? [])];
        const nextPools = [...(km.timer_pools ?? [])];
        const nextWindows = [...(km.reaction_windows ?? [])];
        const nextBehavior = [...(km.behavior_rules ?? [])];
        const stamp = Date.now().toString().slice(-4);

        if (manualRuleKind === "cycle") {
          const varName = manualParamA.trim() || "pos";
          const maxVal = Math.max(2, parseInt(manualParamB, 10) || 3);
          if (!nextStateVars.some((v) => v.name === varName)) {
            nextStateVars.push({ name: varName, initial: 1 });
          }
          nextBehavior.push({
            id: `cycle_${varName}_${stamp}`,
            priority: 10,
            trigger: { kind: "on_key", key: key || "UP" },
            effects: [{ kind: "cycle_var", var: varName, min: 1, max: maxVal, step: 1 }],
          });
        } else if (manualRuleKind === "pool") {
          const poolId = manualParamA.trim() || `pool_${stamp}`;
          const slots = Math.max(1, parseInt(manualParamB, 10) || 3);
          const dur = Number.isFinite(sec) && sec > 0 ? sec : 30;
          if (!nextPools.some((p) => p.id === poolId)) {
            nextPools.push({
              id: poolId,
              duration_seconds: dur,
              max_slots: slots,
              on_full: "refresh_oldest",
              on_retrigger:
                manualPoolPolicy === "relocate_keep_expiry"
                  ? "relocate_keep_expiry"
                  : "add_or_full_policy",
            });
          }
          const refVar = nextStateVars[0]?.name ?? null;
          nextBehavior.push({
            id: `trig_${poolId}_${stamp}`,
            priority: 10,
            trigger: { kind: "on_key", key: key || "d" },
            effects: [{ kind: "trigger_pool", pool_id: poolId, key_by_var: refVar }],
          });
        } else {
          const winId = manualParamA.trim() || `gate_${stamp}`;
          const dur = Number.isFinite(sec) && sec > 0 ? sec : 5;
          const cancelKeys = (manualParamB || "a,d")
            .split(",")
            .map((k) => k.trim())
            .filter(Boolean);
          if (!nextWindows.some((w) => w.id === winId)) {
            nextWindows.push({
              id: winId,
              duration_seconds: dur,
              cancel_keys: cancelKeys.length > 0 ? cancelKeys : ["a", "d"],
              suppress_target_on_cancel: true,
            });
          }
          for (const ck of cancelKeys.length > 0 ? cancelKeys : ["a", "d"]) {
            nextBehavior.push({
              id: `cancel_${winId}_${ck}_${stamp}`,
              priority: 100,
              trigger: { kind: "on_key", key: ck },
              guards: [{ kind: "window_open", window_id: winId }],
              effects: [{ kind: "cancel_window", window_id: winId }],
            });
          }
        }

        const updated = await saveProject({
          projectId: activeProject.meta.project_id,
          keymapData: {
            ...km,
            state_vars: nextStateVars,
            timer_pools: nextPools,
            reaction_windows: nextWindows,
            behavior_rules: nextBehavior,
          },
        });
        setProjects((prev) =>
          prev.map((p) => (p.meta.project_id === updated.meta.project_id ? updated : p))
        );
      }
      setShowAddRule(false);
      flashSaved("✓ 저장됨");
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleApplyProposal(messageId: string) {
    if (!activeProject) return;
    const targetMsg = messages.find((m) => m.id === messageId);
    if (!targetMsg?.proposal || targetMsg.proposal.resolved) return;
    try {
      const nextRules = [
        ...activeProject.keymap_data.input_rules,
        ...targetMsg.proposal.rules,
      ];
      const hasPrimitives =
        (targetMsg.proposal.stateVars?.length ?? 0) > 0 ||
        (targetMsg.proposal.timerPools?.length ?? 0) > 0 ||
        (targetMsg.proposal.reactionWindows?.length ?? 0) > 0 ||
        (targetMsg.proposal.behaviorRules?.length ?? 0) > 0;
      const updated = hasPrimitives
        ? await saveProject({
            projectId: activeProject.meta.project_id,
            keymapData: {
              ...activeProject.keymap_data,
              input_rules: nextRules,
              state_vars: [
                ...(activeProject.keymap_data.state_vars ?? []),
                ...(targetMsg.proposal.stateVars ?? []),
              ],
              timer_pools: [
                ...(activeProject.keymap_data.timer_pools ?? []),
                ...(targetMsg.proposal.timerPools ?? []),
              ],
              reaction_windows: [
                ...(activeProject.keymap_data.reaction_windows ?? []),
                ...(targetMsg.proposal.reactionWindows ?? []),
              ],
              behavior_rules: [
                ...(activeProject.keymap_data.behavior_rules ?? []),
                ...(targetMsg.proposal.behaviorRules ?? []),
              ],
            },
          })
        : await saveProjectRules(activeProject.meta.project_id, nextRules);
      setProjects((prev) =>
        prev.map((p) => (p.meta.project_id === updated.meta.project_id ? updated : p))
      );
      setQueue(await previewInputQueue(updated.meta.project_id));
      const nextMsgs = messages.map((m) =>
        m.id === messageId && m.proposal
          ? { ...m, proposal: { ...m.proposal, resolved: "applied" as const } }
          : m
      );
      await persistMessages(updated.meta.project_id, nextMsgs);
      flashSaved("✓ 적용·저장됨");
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleCancelProposal(messageId: string) {
    if (!activeProject) return;
    const nextMsgs = messages.map((m) =>
      m.id === messageId && m.proposal
        ? { ...m, proposal: { ...m.proposal, resolved: "cancelled" as const } }
        : m
    );
    await persistMessages(activeProject.meta.project_id, nextMsgs);
  }

  async function handleSendChat(e: React.FormEvent) {
    e.preventDefault();
    const trimmed = chatInput.trim();
    if (!trimmed || !activeProject || chatBusy) return;
    setChatInput("");
    setChatBusy(true);
    const withUser: ChatItem[] = [
      ...messages,
      { id: `u-${Date.now()}`, role: "user", text: trimmed },
    ];
    setMessages(withUser);
    try {
      const res = await proposeRulesFromChat(
        activeProject.meta.project_id,
        trimmed,
        assistantStatus.selected_model
      );
      const nextMsgs: ChatItem[] = [
        ...withUser,
        {
          id: `a-${Date.now() + 1}`,
          role: "assistant",
          text: res.explanation,
          proposal:
            res.proposed_rules.length > 0 || (res.proposed_behavior_rules?.length ?? 0) > 0
              ? {
                  rules: res.proposed_rules,
                  stateVars: res.proposed_state_vars,
                  timerPools: res.proposed_timer_pools,
                  reactionWindows: res.proposed_reaction_windows,
                  behaviorRules: res.proposed_behavior_rules,
                  modelUsed: res.model_used,
                  usedRemote: res.used_remote_llm,
                }
              : undefined,
        },
      ];
      await persistMessages(activeProject.meta.project_id, nextMsgs);
      setErrorText(null);
    } catch (err) {
      const errMsgs: ChatItem[] = [
        ...withUser,
        { id: `e-${Date.now() + 1}`, role: "assistant", text: `규칙 제안 오류: ${String(err)}` },
      ];
      await persistMessages(activeProject.meta.project_id, errMsgs);
    } finally {
      setChatBusy(false);
    }
  }

  async function handleSaveApiKey(e: React.FormEvent) {
    e.preventDefault();
    try {
      await setAssistantApiKey(apiKeyDraft);
      setApiKeyDraft("");
      setAssistantStatus(await getAssistantStatus());
      setShowAiSettings(false);
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleModelChange(model: string) {
    try {
      setAssistantStatus(await setAssistantModel(model));
    } catch (err) {
      setErrorText(String(err));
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
        <div className="flex items-center gap-3 min-w-0 overflow-x-auto">
          <span className="text-sm font-semibold tracking-tight text-white shrink-0">
            Adaptive Runner
          </span>
          <div className="flex items-center gap-1">
            {projects.map((p) => {
              const isActive = p.meta.project_id === activeProject?.meta.project_id;
              const isEditing = editingProjectId === p.meta.project_id;
              if (isEditing) {
                return (
                  <input
                    key={p.meta.project_id}
                    autoFocus
                    value={editingTitle}
                    onChange={(e) => setEditingTitle(e.target.value)}
                    onBlur={() => void handleCommitRename(p.meta.project_id)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") void handleCommitRename(p.meta.project_id);
                      if (e.key === "Escape") setEditingProjectId(null);
                    }}
                    className="h-7 w-28 px-2 rounded-lg bg-zinc-900 border border-zinc-600 text-xs text-white focus:outline-none"
                  />
                );
              }
              return (
                <div
                  key={p.meta.project_id}
                  className={`group flex items-center gap-1 px-2.5 py-1 rounded-lg text-xs font-medium transition ${
                    isActive ? "bg-zinc-800 text-white" : "text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  <button
                    type="button"
                    onClick={() => void handleSelectProject(p.meta.project_id)}
                    onDoubleClick={() => {
                      setEditingProjectId(p.meta.project_id);
                      setEditingTitle(p.meta.title);
                    }}
                    className="truncate max-w-[110px]"
                    title="클릭하여 전환 · 더블클릭하여 이름 변경"
                  >
                    {p.meta.title}
                  </button>
                  {isActive && (
                    <button
                      type="button"
                      onClick={() => {
                        setEditingProjectId(p.meta.project_id);
                        setEditingTitle(p.meta.title);
                      }}
                      className="text-zinc-500 hover:text-white transition"
                      title="프로젝트 이름 변경"
                    >
                      <Pencil className="w-2.5 h-2.5" />
                    </button>
                  )}
                  {projects.length > 1 && (
                    <button
                      type="button"
                      onClick={(e) => void handleDeleteProject(e, p.meta.project_id)}
                      className="text-zinc-600 hover:text-rose-400 transition"
                      title="프로젝트 삭제"
                    >
                      <X className="w-3 h-3" />
                    </button>
                  )}
                </div>
              );
            })}
            <button
              type="button"
              onClick={() => void handleNewProject()}
              className="w-7 h-7 rounded-lg border border-zinc-800 hover:border-zinc-700 text-zinc-400 hover:text-white flex items-center justify-center transition shrink-0"
              title="새 프로젝트"
            >
              <Plus className="w-3.5 h-3.5" />
            </button>
            <div className="h-4 w-px bg-zinc-800 mx-1 shrink-0" />
            <button
              type="button"
              onClick={() => void handleSaveCurrentProject()}
              className="h-7 px-2 rounded-lg border border-zinc-800 hover:border-zinc-600 text-zinc-300 hover:text-white text-[11px] flex items-center gap-1 transition shrink-0"
              title="현재 프로젝트 저장 (규칙·채팅·대상창·모델)"
            >
              <Save className="w-3 h-3" />
              Save
            </button>
            <button
              type="button"
              onClick={() => void handleExportProject()}
              className="w-7 h-7 rounded-lg border border-zinc-800 hover:border-zinc-600 text-zinc-400 hover:text-white flex items-center justify-center transition shrink-0"
              title="프로젝트 JSON 내보내기"
            >
              <Download className="w-3.5 h-3.5" />
            </button>
            <button
              type="button"
              onClick={() => importInputRef.current?.click()}
              className="w-7 h-7 rounded-lg border border-zinc-800 hover:border-zinc-600 text-zinc-400 hover:text-white flex items-center justify-center transition shrink-0"
              title="프로젝트 JSON 불러오기"
            >
              <Upload className="w-3.5 h-3.5" />
            </button>
            <input
              ref={importInputRef}
              type="file"
              accept=".json,application/json"
              onChange={(e) => void handleImportFile(e)}
              className="hidden"
            />
            {saveNotice && (
              <span className="text-[11px] text-emerald-400 font-medium px-1.5 shrink-0">
                {saveNotice}
              </span>
            )}
          </div>
        </div>

        <div className="flex items-center gap-2 shrink-0">
          <div className="flex items-center gap-1">
            <select
              value={selectedTitle}
              onChange={(e) => void handleTargetChange(e.target.value)}
              disabled={running}
              className="h-8 max-w-[210px] px-2.5 rounded-lg bg-zinc-900 border border-zinc-800 text-xs text-zinc-200 focus:outline-none focus:border-zinc-600 disabled:opacity-60"
            >
              {windows.map((w) => (
                <option key={w.title} value={w.title}>
                  {w.is_virtual ? `🧪 ${w.title}` : `🪟 ${w.title}`}
                </option>
              ))}
            </select>
            <button
              type="button"
              onClick={() => void refreshWindowsList()}
              disabled={running}
              className="w-8 h-8 rounded-lg border border-zinc-800 hover:border-zinc-700 text-zinc-400 hover:text-white flex items-center justify-center disabled:opacity-40 transition"
              title="열린 Windows 창 목록 새로고침"
            >
              <RefreshCw className="w-3.5 h-3.5" />
            </button>
          </div>

          {isWindowsTarget && (
            <label className="flex items-center gap-1.5 px-2.5 h-8 rounded-lg border border-zinc-800 bg-zinc-900/70 text-[11px] text-zinc-300 cursor-pointer">
              <input
                type="checkbox"
                checked={targetConfirmed}
                disabled={running}
                onChange={(e) => void handleConfirmToggle(e.target.checked)}
                className="accent-white"
              />
              실행 확인
            </label>
          )}

          <button
            type="button"
            onClick={() => void handleStartRunner()}
            disabled={running || (isWindowsTarget && !targetConfirmed)}
            className="h-8 px-4 rounded-lg bg-white text-black hover:bg-zinc-200 disabled:opacity-40 text-xs font-semibold transition"
          >
            Run
          </button>
          <button
            type="button"
            onClick={() => void handlePauseRunner()}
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
        <main className="flex-1 flex flex-col justify-between p-6 border-r border-zinc-800/90 min-w-0 overflow-y-auto gap-5">
          {/* 1. Adapters & Observers */}
          <section className="flex flex-col gap-2.5">
            <div className="flex items-center justify-between">
              <h2 className="text-xs font-medium text-zinc-500">Adapters & Observers</h2>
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
                  {renderAdapterIcon(item.id)}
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
                <span className="text-xs font-medium text-zinc-200 line-clamp-2">
                  {selectedTitle}
                </span>
                <span className="text-[11px] text-zinc-500 mt-1">
                  {snapshot?.waiting_for_focus
                    ? "Waiting for window focus"
                    : running
                    ? isWindowsTarget
                      ? "Sending SendInput"
                      : "Simulating rule dispatch"
                    : "Standby"}
                </span>
              </div>
            </div>
          </section>

          {/* 3. Behavior Rules + Lookahead / Recent Dispatches */}
          <section className="flex flex-col gap-3">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs font-medium text-zinc-300 mr-1">Behavior Rules</span>
              {(activeProject?.keymap_data.input_rules ?? []).map((rule, idx) => (
                <span
                  key={`ir-${idx}`}
                  className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full border border-zinc-800 bg-zinc-900/90 text-xs text-zinc-200"
                >
                  <span>{formatRuleLabel(rule)}</span>
                  <button
                    type="button"
                    onClick={() => void handleRemoveRule(idx)}
                    className="text-zinc-500 hover:text-rose-400 transition"
                    title="규칙 삭제"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </span>
              ))}
              {(activeProject?.keymap_data.state_vars ?? []).map((sv, idx) => (
                <span
                  key={`sv-${idx}`}
                  className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full border border-emerald-800/70 bg-emerald-950/40 text-xs text-emerald-200"
                >
                  <span>{`VAR ${sv.name}=${sv.initial}`}</span>
                  <button
                    type="button"
                    onClick={() => void handleRemovePrimitive("state_vars", idx)}
                    className="text-emerald-400/70 hover:text-rose-400 transition"
                    title="상태 변수 삭제"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </span>
              ))}
              {(activeProject?.keymap_data.timer_pools ?? []).map((tp, idx) => (
                <span
                  key={`tp-${idx}`}
                  className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full border border-sky-800/70 bg-sky-950/40 text-xs text-sky-200"
                >
                  <span>{`POOL ${tp.id} (${tp.duration_seconds}s × ${tp.max_slots} · ${
                    tp.on_retrigger === "relocate_keep_expiry"
                      ? "위치이전유지"
                      : tp.on_full === "drop_oldest"
                      ? "선입교체"
                      : "선입갱신"
                  })`}</span>
                  <button
                    type="button"
                    onClick={() => void handleRemovePrimitive("timer_pools", idx)}
                    className="text-sky-400/70 hover:text-rose-400 transition"
                    title="타이머 풀 삭제"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </span>
              ))}
              {(activeProject?.keymap_data.reaction_windows ?? []).map((rw, idx) => (
                <span
                  key={`rw-${idx}`}
                  className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full border border-amber-800/70 bg-amber-950/40 text-xs text-amber-200"
                >
                  <span>{`GATE ${rw.id} (${rw.duration_seconds}s · ${rw.cancel_keys
                    .map((k) => k.toUpperCase())
                    .join("/")})`}</span>
                  <button
                    type="button"
                    onClick={() => void handleRemovePrimitive("reaction_windows", idx)}
                    className="text-amber-400/70 hover:text-rose-400 transition"
                    title="반응창 삭제"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </span>
              ))}
              {(activeProject?.keymap_data.behavior_rules ?? []).map((br, idx) => (
                <span
                  key={`br-${idx}`}
                  className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full border border-violet-800/70 bg-violet-950/40 text-xs text-violet-200"
                >
                  <span>{formatBehaviorRuleLabel(br)}</span>
                  <button
                    type="button"
                    onClick={() => void handleRemovePrimitive("behavior_rules", idx)}
                    className="text-violet-400/70 hover:text-rose-400 transition"
                    title="상태 규칙 삭제"
                  >
                    <X className="w-3 h-3" />
                  </button>
                </span>
              ))}
              <button
                type="button"
                onClick={() => setShowAddRule((v) => !v)}
                className="px-2.5 py-1 rounded-full border border-dashed border-zinc-700 hover:border-zinc-500 text-[11px] text-zinc-400 hover:text-white transition"
              >
                + Rule
              </button>
              {errorText && <span className="text-xs text-amber-400">{errorText}</span>}
            </div>

            {showAddRule && (
              <form
                onSubmit={(e) => void handleAddManualRule(e)}
                className="flex flex-wrap items-center gap-2 p-2.5 rounded-xl border border-zinc-800 bg-[#111113] w-fit"
              >
                <select
                  value={manualRuleKind}
                  onChange={(e) => {
                    const kind = e.target.value as "periodic" | "cycle" | "pool" | "gate";
                    setManualRuleKind(kind);
                    if (kind === "cycle") {
                      setManualKey("UP");
                      setManualParamA("pos");
                      setManualParamB("3");
                    } else if (kind === "pool") {
                      setManualKey("d");
                      setManualParamA("d_pool");
                      setManualParamB("3");
                      setManualRefresh("30");
                    } else if (kind === "gate") {
                      setManualParamA("breather");
                      setManualParamB("a,d");
                      setManualRefresh("5");
                    } else {
                      setManualKey("d");
                      setManualRefresh("15");
                    }
                  }}
                  className="h-7 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
                >
                  <option value="periodic">주기 키 입력</option>
                  <option value="cycle">상태 순환 (Cycle)</option>
                  <option value="pool">타이머 풀 (Pool)</option>
                  <option value="gate">반응창 (Gate)</option>
                </select>
                {manualRuleKind !== "gate" && (
                  <input
                    value={manualKey}
                    onChange={(e) => setManualKey(e.target.value)}
                    placeholder="Key (예: d, UP, 2)"
                    className="h-7 w-24 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
                  />
                )}
                {manualRuleKind !== "periodic" && (
                  <>
                    <input
                      value={manualParamA}
                      onChange={(e) => setManualParamA(e.target.value)}
                      placeholder={manualRuleKind === "cycle" ? "변수명" : "ID"}
                      className="h-7 w-24 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
                    />
                    <input
                      value={manualParamB}
                      onChange={(e) => setManualParamB(e.target.value)}
                      placeholder={
                        manualRuleKind === "cycle"
                          ? "최대값"
                          : manualRuleKind === "pool"
                          ? "슬롯수"
                          : "취소키(a,d)"
                      }
                      className="h-7 w-20 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
                    />
                  </>
                )}
                {manualRuleKind !== "cycle" && (
                  <>
                    <input
                      type="number"
                      step="any"
                      min="0.1"
                      value={manualRefresh}
                      onChange={(e) => setManualRefresh(e.target.value)}
                      className="h-7 w-16 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
                    />
                    <span className="text-xs text-zinc-500">초</span>
                  </>
                )}
                {manualRuleKind === "pool" && (
                  <select
                    value={manualPoolPolicy}
                    onChange={(e) =>
                      setManualPoolPolicy(
                        e.target.value as "refresh_oldest" | "relocate_keep_expiry"
                      )
                    }
                    className="h-7 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
                  >
                    <option value="refresh_oldest">선입 갱신</option>
                    <option value="relocate_keep_expiry">위치 이전(만료 유지)</option>
                  </select>
                )}
                <button
                  type="submit"
                  className="h-7 px-3 rounded bg-white text-black text-xs font-semibold hover:bg-zinc-200"
                >
                  추가
                </button>
              </form>
            )}

            {/* Sliding Input Queue */}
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
                            {isFront
                              ? `${item.dwell_ms}ms · ready`
                              : `+${item.offset_seconds.toFixed(2)}s`}
                          </span>
                        </div>
                        {isFront && <span className="text-zinc-600 text-xs shrink-0">←</span>}
                      </React.Fragment>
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
              Hotkeys: CAPS_LOCK Arm/Pause · PAUSE Emergency Stop · Auto-pause on manual input
            </div>
          </section>
        </main>

        {/* Right Monochrome Assistant Drawer */}
        <aside className="w-80 flex flex-col bg-[#0C0C0E] shrink-0">
          <div className="h-12 px-4 border-b border-zinc-800/90 flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 min-w-0">
              <span className="text-xs font-semibold text-zinc-200">Assistant</span>
              <span
                className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-[10px] border ${
                  assistantStatus.has_api_key
                    ? "border-emerald-800/60 text-emerald-400 bg-emerald-950/30"
                    : "border-zinc-800 text-zinc-500 bg-zinc-900"
                }`}
              >
                {assistantStatus.has_api_key ? assistantStatus.selected_model : "offline"}
              </span>
            </div>
            <button
              type="button"
              onClick={() => setShowAiSettings((v) => !v)}
              className="w-7 h-7 rounded-lg border border-zinc-800 hover:border-zinc-600 text-zinc-400 hover:text-white flex items-center justify-center transition"
              title="API 키 및 모델 설정"
            >
              <KeyRound className="w-3.5 h-3.5" />
            </button>
          </div>

          {showAiSettings && (
            <div className="p-3.5 border-b border-zinc-800/90 bg-[#111114] flex flex-col gap-2.5 text-xs">
              <div className="flex items-center justify-between text-[11px] text-zinc-400">
                <span>CoArena API Key ({assistantStatus.key_source})</span>
                <span className={assistantStatus.has_api_key ? "text-emerald-400" : "text-amber-400"}>
                  {assistantStatus.has_api_key ? "연결됨" : "미설정"}
                </span>
              </div>
              <select
                value={assistantStatus.selected_model}
                onChange={(e) => void handleModelChange(e.target.value)}
                className="h-8 px-2.5 rounded-lg bg-zinc-900 border border-zinc-800 text-xs text-zinc-200"
              >
                {assistantStatus.available_models.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
              <form onSubmit={(e) => void handleSaveApiKey(e)} className="flex gap-1.5">
                <input
                  type="password"
                  value={apiKeyDraft}
                  onChange={(e) => setApiKeyDraft(e.target.value)}
                  placeholder="coa_... (빈 값 저장 시 삭제)"
                  className="flex-1 h-8 px-2.5 rounded-lg bg-zinc-900 border border-zinc-800 text-xs text-zinc-100 placeholder:text-zinc-600 focus:outline-none focus:border-zinc-600"
                />
                <button
                  type="submit"
                  className="h-8 px-3 rounded-lg bg-white text-black hover:bg-zinc-200 text-xs font-semibold flex items-center gap-1"
                >
                  <Check className="w-3 h-3" />
                  저장
                </button>
              </form>
            </div>
          )}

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
                {msg.proposal &&
                  (msg.proposal.rules.length > 0 ||
                    (msg.proposal.behaviorRules?.length ?? 0) > 0) && (
                  <div className="mt-2.5 pt-2.5 border-t border-zinc-800 flex flex-col gap-2">
                    <div className="flex flex-col gap-1">
                      {msg.proposal.rules.map((r, rIdx) => (
                        <div
                          key={rIdx}
                          className="text-[11px] font-mono text-zinc-100 bg-zinc-900/90 border border-zinc-800 rounded px-2 py-1"
                        >
                          {formatRuleLabel(r)}
                        </div>
                      ))}
                      {(msg.proposal.behaviorRules?.length ?? 0) > 0 && (
                        <div className="text-[11px] font-mono text-emerald-300 bg-zinc-900/90 border border-zinc-800 rounded px-2 py-1">
                          상태 규칙 {msg.proposal.behaviorRules?.length ?? 0}개 · 변수{" "}
                          {msg.proposal.stateVars?.length ?? 0} · 타이머 풀{" "}
                          {msg.proposal.timerPools?.length ?? 0} · 반응창{" "}
                          {msg.proposal.reactionWindows?.length ?? 0}
                        </div>
                      )}
                    </div>
                    {!msg.proposal.resolved ? (
                      <div className="flex gap-2">
                        <button
                          type="button"
                          onClick={() => void handleApplyProposal(msg.id)}
                          className="flex-1 h-7 rounded-lg bg-white text-black hover:bg-zinc-200 text-xs font-semibold transition"
                        >
                          {msg.proposal.rules.length + (msg.proposal.behaviorRules?.length ?? 0) > 1
                            ? `Apply All (${msg.proposal.rules.length + (msg.proposal.behaviorRules?.length ?? 0)})`
                            : "Apply"}
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleCancelProposal(msg.id)}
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
            <div ref={chatEndRef} />
          </div>

          <form
            onSubmit={(e) => void handleSendChat(e)}
            className="p-3 border-t border-zinc-800/90 flex gap-2"
          >
            <input
              value={chatInput}
              onChange={(e) => setChatInput(e.target.value)}
              disabled={chatBusy}
              placeholder={chatBusy ? "분석 중..." : "Type a message..."}
              className="flex-1 h-9 px-3 rounded-lg bg-[#111113] border border-zinc-800 text-xs text-zinc-100 placeholder:text-zinc-600 focus:outline-none focus:border-zinc-600 disabled:opacity-50"
            />
            <button
              type="submit"
              disabled={chatBusy}
              className="w-9 h-9 rounded-lg border border-zinc-800 hover:border-zinc-600 text-zinc-300 flex items-center justify-center disabled:opacity-40 transition"
            >
              <Send className="w-3.5 h-3.5" />
            </button>
          </form>
        </aside>
      </div>
    </div>
  );
}
