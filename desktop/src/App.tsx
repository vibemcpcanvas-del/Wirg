import React, { useEffect, useState } from "react";
import {
  Download,
  Pencil,
  Plus,
  RefreshCw,
  Save,
  Upload,
  X,
} from "lucide-react";
import {
  AdapterStatusItem,
  AssistantStatus,
  CadenceSeriesSnapshot,
  CollectorStatusResponse,
  HabitProfilerStatus,
  ExecutedKeyEvent,
  HidSerialPortItem,
  InputRule,
  Project,
  QueuedInputItem,
  RuntimeSnapshot,
  WindowTarget,
  applyAssistantProposal,
  collectorPause,
  collectorStart,
  collectorStatus,
  configureTarget,
  connectHidAdapter,
  createProject,
  deleteProject,
  disconnectHidAdapter,
  enumerateWindows,
  exportProjectJson,
  getActiveProject,
  getAdapterStatus,
  getHidSerialPorts,
  getAssistantStatus,
  getCadenceSeries,
  getPlatformCapabilities,
  getProfilerStatus,
  getRuntimeSnapshot,
  ingestHabitKeySample,
  ingestHabitMouseSample,
  importProjectJson,
  listProjects,
  minimizeToTray,
  pauseRunner,
  previewInputQueue,
  proposeRulesFromChat,
  renameProject,
  saveProject,
  saveProjectChat,
  saveProjectRules,
  resetHabitProfiler,
  setActiveProject,
  setAssistantApiKey,
  setAssistantModel,
  setAutoPauseOnHumanInput,
  setTelemetryLoggingEnabled,
  startRunner,
  subscribeRunnerEvents,
  toCanonicalKeyName,
} from "./ipc/client";
import { AdapterStrip } from "./components/AdapterStrip";
import { HubControlStrip } from "./components/HubControlStrip";
import { AssistantDrawer } from "./components/AssistantDrawer";
import { InputQueueBar } from "./components/InputQueueBar";
import { KeyboardReactor } from "./components/KeyboardReactor";
import { RibbonMenu, type RibbonTab } from "./components/RibbonMenu";
import {
  RuleEditorModal,
  type ManualPoolPolicy,
  type ManualRuleKind,
} from "./components/RuleEditorModal";
import type { ChatItem, ChatProposal } from "./components/types";

const DEFAULT_WELCOME_MESSAGE: ChatItem = {
  id: "m-init",
  role: "assistant",
  text: "자연어로 입력 규칙을 말씀해 주세요. (예: \"D키 19초마다 그리고 방향키 위 2초마다 눌러줘\") 적용 전 미리보기로 확인합니다.",
  proposal: {
    explanation: "자연어로 입력 규칙을 말씀해 주세요.",
    proposed_rules: [{ keys: ["d"], minimum_interval_seconds: 0.5, refresh_interval_seconds: 19 }],
    model_used: "preset",
    used_remote_llm: false,
  },
};

function normalizeStoredProposal(
  rawProp: unknown,
  fallbackExplanation: string
): ChatProposal | undefined {
  if (!rawProp || typeof rawProp !== "object") return undefined;
  const p = rawProp as Record<string, unknown>;
  const proposed_rules = Array.isArray(p.proposed_rules)
    ? p.proposed_rules
    : Array.isArray(p.rules)
    ? p.rules
    : [];
  const proposed_state_vars = Array.isArray(p.proposed_state_vars)
    ? p.proposed_state_vars
    : Array.isArray(p.stateVars)
    ? p.stateVars
    : undefined;
  const proposed_timer_pools = Array.isArray(p.proposed_timer_pools)
    ? p.proposed_timer_pools
    : Array.isArray(p.timerPools)
    ? p.timerPools
    : undefined;
  const proposed_reaction_windows = Array.isArray(p.proposed_reaction_windows)
    ? p.proposed_reaction_windows
    : Array.isArray(p.reactionWindows)
    ? p.reactionWindows
    : undefined;
  const proposed_behavior_rules = Array.isArray(p.proposed_behavior_rules)
    ? p.proposed_behavior_rules
    : Array.isArray(p.behaviorRules)
    ? p.behaviorRules
    : undefined;
  const remove_rule_keys = Array.isArray(p.remove_rule_keys)
    ? p.remove_rule_keys
    : Array.isArray(p.removeRuleKeys)
    ? p.removeRuleKeys
    : undefined;
  const remove_state_vars = Array.isArray(p.remove_state_vars)
    ? p.remove_state_vars
    : Array.isArray(p.removeStateVars)
    ? p.removeStateVars
    : undefined;
  const remove_timer_pools = Array.isArray(p.remove_timer_pools)
    ? p.remove_timer_pools
    : Array.isArray(p.removeTimerPools)
    ? p.removeTimerPools
    : undefined;
  const remove_reaction_windows = Array.isArray(p.remove_reaction_windows)
    ? p.remove_reaction_windows
    : Array.isArray(p.removeReactionWindows)
    ? p.removeReactionWindows
    : undefined;
  const remove_behavior_rules = Array.isArray(p.remove_behavior_rules)
    ? p.remove_behavior_rules
    : Array.isArray(p.removeBehaviorRules)
    ? p.removeBehaviorRules
    : undefined;

  const hasChanges =
    proposed_rules.length > 0 ||
    (proposed_state_vars?.length ?? 0) > 0 ||
    (proposed_timer_pools?.length ?? 0) > 0 ||
    (proposed_reaction_windows?.length ?? 0) > 0 ||
    (proposed_behavior_rules?.length ?? 0) > 0 ||
    (remove_rule_keys?.length ?? 0) > 0 ||
    (remove_state_vars?.length ?? 0) > 0 ||
    (remove_timer_pools?.length ?? 0) > 0 ||
    (remove_reaction_windows?.length ?? 0) > 0 ||
    (remove_behavior_rules?.length ?? 0) > 0;
  if (!hasChanges) return undefined;

  const resolved =
    p.resolved === "applied" || p.resolved === "cancelled" ? p.resolved : undefined;
  return {
    explanation: String(p.explanation ?? fallbackExplanation),
    proposed_rules: proposed_rules as ChatProposal["proposed_rules"],
    proposed_state_vars: proposed_state_vars as ChatProposal["proposed_state_vars"],
    proposed_timer_pools: proposed_timer_pools as ChatProposal["proposed_timer_pools"],
    proposed_reaction_windows: proposed_reaction_windows as ChatProposal["proposed_reaction_windows"],
    proposed_behavior_rules: proposed_behavior_rules as ChatProposal["proposed_behavior_rules"],
    remove_rule_keys: remove_rule_keys as string[] | undefined,
    remove_state_vars: remove_state_vars as string[] | undefined,
    remove_timer_pools: remove_timer_pools as string[] | undefined,
    remove_reaction_windows: remove_reaction_windows as string[] | undefined,
    remove_behavior_rules: remove_behavior_rules as string[] | undefined,
    used_remote_llm: Boolean(p.used_remote_llm ?? p.usedRemote ?? false),
    model_used: String(p.model_used ?? p.modelUsed ?? "offline-parser"),
    resolved,
  };
}

function hydrateChatHistory(raw: unknown[]): ChatItem[] {
  if (!Array.isArray(raw) || raw.length === 0) {
    return [DEFAULT_WELCOME_MESSAGE];
  }
  const items: ChatItem[] = [];
  for (let i = 0; i < raw.length; i++) {
    const entry = raw[i] as Record<string, unknown> | null;
    if (!entry || typeof entry !== "object") continue;
    const role = entry.role === "user" ? "user" : "assistant";
    const text = String(entry.text ?? entry.content ?? "");
    items.push({
      id: String(entry.id ?? `h-${i}`),
      role,
      text,
      proposal: normalizeStoredProposal(entry.proposal, text),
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
  const [hidPorts, setHidPorts] = useState<HidSerialPortItem[]>([]);
  const [selectedHidPort, setSelectedHidPort] = useState<string>("");
  const [hidConnecting, setHidConnecting] = useState<boolean>(false);
  const [queue, setQueue] = useState<QueuedInputItem[]>([]);
  const [recentEvents, setRecentEvents] = useState<ExecutedKeyEvent[]>([]);
  const [snapshot, setSnapshot] = useState<RuntimeSnapshot | null>(null);
  const [activeKey, setActiveKey] = useState<string | null>(null);

  const [windows, setWindows] = useState<WindowTarget[]>([
    { title: "Sandbox (Virtual)", is_virtual: true },
  ]);
  const [selectedTitle, setSelectedTitle] = useState<string>("Sandbox (Virtual)");
  const [targetConfirmed, setTargetConfirmed] = useState<boolean>(false);

  const [manualRuleKind, setManualRuleKind] = useState<ManualRuleKind>("periodic");
  const [manualKey, setManualKey] = useState<string>("d");
  const [manualRefresh, setManualRefresh] = useState<string>("15");
  const [manualParamA, setManualParamA] = useState<string>("pos");
  const [manualParamB, setManualParamB] = useState<string>("3");
  const [manualPoolPolicy, setManualPoolPolicy] = useState<ManualPoolPolicy>("refresh_oldest");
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
  const [ribbonTab, setRibbonTab] = useState<RibbonTab>(null);
  const [profilerStatus, setProfilerStatus] = useState<HabitProfilerStatus | null>(null);
  const [collectorSnapshot, setCollectorSnapshot] = useState<CollectorStatusResponse | null>(null);
  const [nativeWin32Host, setNativeWin32Host] = useState<boolean>(false);
  const lastSnapshotSeqRef = React.useRef<number>(0);
  const applySnapshotFenced = (next: RuntimeSnapshot) => {
    const seq = next.state_seq ?? 0;
    if (seq > 0 && seq < lastSnapshotSeqRef.current) return;
    if (seq > 0) lastSnapshotSeqRef.current = seq;
    setSnapshot(next);
  };
  const [cadenceSeries, setCadenceSeries] = useState<CadenceSeriesSnapshot | null>(null);

  const syncFromCollectorResponse = (cs: CollectorStatusResponse) => {
    setCollectorSnapshot(cs);
    setProfilerStatus((prev) =>
      prev
        ? {
            ...prev,
            enabled: cs.enabled,
            state: cs.state,
            keyboard_samples: cs.keyboard_samples,
            mouse_samples: cs.mouse_samples,
            convergence_progress: cs.convergence_progress,
          }
        : prev
    );
    setCadenceSeries((prev) =>
      prev
        ? {
            ...prev,
            log_stats: {
              ...prev.log_stats,
              rotated_archive_count: cs.rotated_archive_count,
            },
          }
        : prev
    );
  };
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
          applySnapshotFenced(snap);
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
        const [loaded, activeProj, winList, aStatus, snap, adapterList, serialPorts, profStatus, seriesSnap, caps] =
          await Promise.all([
            listProjects(),
            getActiveProject(),
            enumerateWindows(),
            getAssistantStatus(),
            getRuntimeSnapshot(),
            getAdapterStatus(),
            getHidSerialPorts(),
            getProfilerStatus(),
            getCadenceSeries(120),
            getPlatformCapabilities(),
          ]);
        setNativeWin32Host(caps.os === "windows" && caps.native_io_compiled);
        const effectiveWindows = winList.length > 0 ? winList : windows;
        if (winList.length > 0) setWindows(winList);
        setProjects(loaded);
        setAssistantStatus(aStatus);
        const initialProject =
          loaded.find((p) => p.meta.project_id === activeProj.meta.project_id) ??
          activeProj ??
          loaded[0];
        if (initialProject) {
          await syncProjectUi(initialProject, effectiveWindows);
        }
        applySnapshotFenced(snap);
        setRecentEvents(snap.recent_events ?? []);
        setAdapters(adapterList);
        setHidPorts(serialPorts);
        setSelectedHidPort(serialPorts[0]?.port_name ?? "");
        setProfilerStatus(profStatus);
        setCadenceSeries(seriesSnap);
      } catch (err) {
        setErrorText(String(err));
      }
    })();
  }, []);

  // Subscribe to real-time backend dispatch & authority state events (plus light sync fallback while active).
  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void) | undefined;
    let highlightTimer: number | undefined;
    void subscribeRunnerEvents(
      (ev) => {
        if (disposed) return;
        setActiveKey(ev.key.toUpperCase());
        if (highlightTimer) window.clearTimeout(highlightTimer);
        highlightTimer = window.setTimeout(
          () => setActiveKey(null),
          Math.max(110, ev.dwell_ms + 40)
        );
        setRecentEvents((prev) => [...prev.slice(-15), ev]);
      },
      (snap) => {
        if (disposed) return;
        applySnapshotFenced(snap);
        if (snap.recent_events) setRecentEvents(snap.recent_events);
      }
    ).then((fn) => {
      if (disposed) {
        fn();
      } else {
        cleanup = fn;
      }
    });

    return () => {
      disposed = true;
      if (highlightTimer) window.clearTimeout(highlightTimer);
      cleanup?.();
    };
  }, [activeId]);

  useEffect(() => {
    const poll = window.setInterval(() => {
      void (async () => {
        try {
          const adapterList = await getAdapterStatus();
          setAdapters(adapterList);
          if (running) {
            const snap = await getRuntimeSnapshot();
            applySnapshotFenced(snap);
            setRecentEvents(snap.recent_events ?? []);
          }
          if (ribbonTab === "profiler" || ribbonTab === "archive") {
            const ps = await getProfilerStatus();
            setProfilerStatus(ps);
          }
          if (ribbonTab === "monitor" || ribbonTab === "archive" || running) {
            const series = await getCadenceSeries(120);
            setCadenceSeries(series);
          }
        } catch {
          // ignore transient poll failures
        }
      })();
    }, running ? 650 : 2500);
    return () => window.clearInterval(poll);
  }, [running, ribbonTab]);

  // Silent background keyboard & mouse habit collector (default ON, auto-pauses on convergence,
  // never collects while synthetic runner is active).
  const nativeHookConnected = adapters.some((a) => a.id === "sensor_hook" && a.connected);

  useEffect(() => {
    // On Windows with Win32 LL Hook active, global hardware-only collection runs in Rust
    // (including while minimized to system tray), so skip DOM collection to avoid double-counting.
    const canCollect =
      !nativeWin32Host &&
      !nativeHookConnected &&
      !running &&
      (profilerStatus?.enabled ?? true) &&
      (profilerStatus?.state ?? "collecting") === "collecting";
    if (!canCollect) return;

    const keyDownTimes = new Map<string, number>();
    let lastKeyUpTime: number | null = null;
    let lastKeyName: string | null = null;

    let moveStartTime: number | null = null;
    let moveStartX = 0;
    let moveStartY = 0;
    let lastMoveX = 0;
    let lastMoveY = 0;
    let pathLength = 0;
    let maxDistFromStart = 0;
    let pointerDownTime: number | null = null;

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.repeat) return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (!keyDownTimes.has(e.code)) {
        keyDownTimes.set(e.code, performance.now());
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      const downAt = keyDownTimes.get(e.code);
      if (downAt === undefined) return;
      keyDownTimes.delete(e.code);
      const now = performance.now();
      const dwell = Math.max(15, Math.min(1200, now - downAt));
      const flight =
        lastKeyUpTime !== null ? Math.max(40, Math.min(4000, downAt - lastKeyUpTime)) : 260;
      const keyLabel = toCanonicalKeyName(e);
      if (!keyLabel) return;
      const prevKey = lastKeyName;
      lastKeyUpTime = now;
      lastKeyName = keyLabel;

      void ingestHabitKeySample({
        key: keyLabel,
        prev_key: prevKey,
        dwell_ms: dwell,
        flight_ms: flight,
      })
        .then(setProfilerStatus)
        .catch(() => {});
    };

    const onPointerMove = (e: PointerEvent) => {
      const now = performance.now();
      if (moveStartTime === null) {
        moveStartTime = now;
        moveStartX = e.clientX;
        moveStartY = e.clientY;
        lastMoveX = e.clientX;
        lastMoveY = e.clientY;
        pathLength = 0;
        maxDistFromStart = 0;
        return;
      }
      const step = Math.hypot(e.clientX - lastMoveX, e.clientY - lastMoveY);
      pathLength += step;
      lastMoveX = e.clientX;
      lastMoveY = e.clientY;
      const dist = Math.hypot(e.clientX - moveStartX, e.clientY - moveStartY);
      if (dist > maxDistFromStart) maxDistFromStart = dist;
    };

    const onPointerDown = (e: PointerEvent) => {
      pointerDownTime = performance.now();
      if (moveStartTime === null) {
        moveStartTime = pointerDownTime;
        moveStartX = e.clientX;
        moveStartY = e.clientY;
        lastMoveX = e.clientX;
        lastMoveY = e.clientY;
      }
    };

    const onPointerUp = (e: PointerEvent) => {
      const now = performance.now();
      const clickDwell =
        pointerDownTime !== null ? Math.max(15, Math.min(600, now - pointerDownTime)) : 65;
      pointerDownTime = null;
      if (moveStartTime !== null) {
        const directDist = Math.hypot(e.clientX - moveStartX, e.clientY - moveStartY);
        const duration = Math.max(25, Math.min(3500, now - moveStartTime));
        if (directDist >= 16) {
          const curvature = pathLength > directDist ? pathLength / directDist : 1.0;
          const overshoot =
            maxDistFromStart > directDist ? (maxDistFromStart - directDist) / directDist : 0.0;
          void ingestHabitMouseSample({
            distance_px: directDist,
            target_width_px: 36,
            duration_ms: duration,
            curvature_ratio: Math.min(2.5, curvature),
            overshoot_ratio: Math.min(0.5, overshoot),
            click_dwell_ms: clickDwell,
          })
            .then(setProfilerStatus)
            .catch(() => {});
        }
      }
      moveStartTime = null;
      pathLength = 0;
      maxDistFromStart = 0;
    };

    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("pointermove", onPointerMove, { passive: true });
    window.addEventListener("pointerdown", onPointerDown, { passive: true });
    window.addEventListener("pointerup", onPointerUp, { passive: true });

    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, [nativeWin32Host, nativeHookConnected, running, profilerStatus?.enabled, profilerStatus?.state]);

  async function handleToggleProfiler(enabled: boolean) {
    try {
      const nextCollector = enabled ? await collectorStart() : await collectorPause();
      syncFromCollectorResponse(nextCollector);
      setProfilerStatus(await getProfilerStatus());
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleToggleLogging(enabled: boolean) {
    try {
      setProfilerStatus(await setTelemetryLoggingEnabled(enabled));
      if (ribbonTab === "monitor") {
        setCadenceSeries(await getCadenceSeries(120));
      }
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleResetProfiler() {
    try {
      setProfilerStatus(await resetHabitProfiler());
      syncFromCollectorResponse(await collectorStatus());
      flashSaved("✓ 습관 수집 재시작됨");
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function refreshHidPorts() {
    try {
      const ports = await getHidSerialPorts();
      setHidPorts(ports);
      if (!ports.some((port) => port.port_name === selectedHidPort)) {
        setSelectedHidPort(ports[0]?.port_name ?? "");
      }
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handleConnectHid() {
    if (!selectedHidPort || hidConnecting) return;
    setHidConnecting(true);
    try {
      await connectHidAdapter(selectedHidPort);
      setAdapters(await getAdapterStatus());
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    } finally {
      setHidConnecting(false);
    }
  }

  async function handleDisconnectHid() {
    if (hidConnecting || running) return;
    setHidConnecting(true);
    try {
      await disconnectHidAdapter();
      setAdapters(await getAdapterStatus());
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    } finally {
      setHidConnecting(false);
    }
  }

  async function persistMessages(projectId: string, nextMessages: ChatItem[]) {
    setMessages(nextMessages);
    try {
      const updated = await saveProjectChat(projectId, nextMessages);
      setProjects((prev) =>
        prev.map((p) => (p.meta.project_id === updated.meta.project_id ? updated : p))
      );
    } catch {
      // non-fatal during transient offline fallback
    }
  }

  async function handleSelectProject(projectId: string) {
    if (running) {
      setErrorText("실행 중에는 프로젝트를 전환할 수 없습니다. 먼저 Pause해 주세요.");
      return;
    }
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
    if (running) {
      setErrorText("실행 중에는 새 프로젝트를 생성할 수 없습니다. 먼저 Pause해 주세요.");
      return;
    }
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
        keymapData: activeProject.keymap_data,
        rules: activeProject.keymap_data.input_rules ?? [],
        graphData: activeProject.graph_data,
        chatHistory: messages,
        settings: {
          target_mode: isWindowsTarget ? "windows" : "virtual",
          target_window: selectedTitle,
          assistant_model: assistantStatus.selected_model,
        },
      });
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
    if (running) {
      setErrorText("실행 중에는 프로젝트를 불러올 수 없습니다. 먼저 Pause해 주세요.");
      return;
    }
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
    if (running) {
      setErrorText("실행 중에는 프로젝트를 삭제할 수 없습니다. 먼저 Pause해 주세요.");
      return;
    }
    if (projects.length <= 1) {
      setErrorText("마지막 프로젝트는 삭제할 수 없습니다.");
      return;
    }
    try {
      const remaining = await deleteProject(projectId);
      setProjects(remaining);
      const backendActive = await getActiveProject();
      const nextActive =
        remaining.find((p) => p.meta.project_id === backendActive.meta.project_id) ??
        remaining[0];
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
      applySnapshotFenced(snap);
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
      applySnapshotFenced(snap);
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
      applySnapshotFenced(snap);
      setAdapters(await getAdapterStatus());
      setErrorText(null);
    } catch (err) {
      setErrorText(String(err));
    }
  }

  async function handlePauseRunner() {
    try {
      const snap = await pauseRunner();
      applySnapshotFenced(snap);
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
      const nextRules = (activeProject.keymap_data.input_rules ?? []).filter((_, i) => i !== index);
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
          ...(activeProject.keymap_data.input_rules ?? []),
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
        setQueue(await previewInputQueue(updated.meta.project_id));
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
      const updated = await applyAssistantProposal(activeProject.meta.project_id, {
        explanation: targetMsg.proposal.explanation || targetMsg.text,
        proposed_rules: targetMsg.proposal.proposed_rules ?? [],
        proposed_state_vars: targetMsg.proposal.proposed_state_vars ?? [],
        proposed_timer_pools: targetMsg.proposal.proposed_timer_pools ?? [],
        proposed_reaction_windows: targetMsg.proposal.proposed_reaction_windows ?? [],
        proposed_behavior_rules: targetMsg.proposal.proposed_behavior_rules ?? [],
        remove_rule_keys: targetMsg.proposal.remove_rule_keys ?? [],
        remove_state_vars: targetMsg.proposal.remove_state_vars ?? [],
        remove_timer_pools: targetMsg.proposal.remove_timer_pools ?? [],
        remove_reaction_windows: targetMsg.proposal.remove_reaction_windows ?? [],
        remove_behavior_rules: targetMsg.proposal.remove_behavior_rules ?? [],
        used_remote_llm: targetMsg.proposal.used_remote_llm,
        model_used: targetMsg.proposal.model_used,
      });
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
            (res.proposed_rules?.length ?? 0) > 0 ||
            (res.proposed_behavior_rules?.length ?? 0) > 0 ||
            (res.proposed_state_vars?.length ?? 0) > 0 ||
            (res.proposed_timer_pools?.length ?? 0) > 0 ||
            (res.proposed_reaction_windows?.length ?? 0) > 0 ||
            (res.remove_rule_keys?.length ?? 0) > 0 ||
            (res.remove_state_vars?.length ?? 0) > 0 ||
            (res.remove_timer_pools?.length ?? 0) > 0 ||
            (res.remove_reaction_windows?.length ?? 0) > 0 ||
            (res.remove_behavior_rules?.length ?? 0) > 0
              ? {
                  ...res,
                  proposed_rules: res.proposed_rules ?? [],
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
      const nextStatus = await setAssistantApiKey(apiKeyDraft);
      setApiKeyDraft("");
      setAssistantStatus(nextStatus);
      setShowAiSettings(false);
      flashSaved(nextStatus.has_api_key ? "✓ API 키 연결됨" : "✓ API 키 삭제됨");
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
              title={selectedTitle}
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

      <div className="px-5 pt-2 shrink-0">
        <HubControlStrip
          runnerArmed={running}
          externalCollector={collectorSnapshot}
          onCollectorUpdated={syncFromCollectorResponse}
        />
      </div>

      <RibbonMenu
        activeTab={ribbonTab}
        onSelectTab={(tab) => {
          setRibbonTab(tab);
          if (tab === "monitor" || tab === "archive") {
            void getCadenceSeries(120).then(setCadenceSeries).catch(() => {});
          }
        }}
        profilerStatus={profilerStatus}
        cadenceSeries={cadenceSeries}
        rotatedArchiveCount={collectorSnapshot?.rotated_archive_count}
        onToggleProfiler={(enabled) => void handleToggleProfiler(enabled)}
        onToggleLogging={(enabled) => void handleToggleLogging(enabled)}
        onResetProfiler={() => void handleResetProfiler()}
        onMinimizeToTray={() => void minimizeToTray()}
        autoPauseOnHumanInput={Boolean(snapshot?.auto_pause_on_human_input)}
        onToggleAutoPause={(enabled) => {
          void setAutoPauseOnHumanInput(enabled).then(applySnapshotFenced).catch((err) => setErrorText(String(err)));
        }}
      />

      {/* Main Split */}
      <div className="flex-1 flex min-h-0">
        {/* Left Primary Canvas */}
        <main className="flex-1 flex flex-col justify-between p-6 border-r border-zinc-800/90 min-w-0 overflow-y-auto gap-5">
          <AdapterStrip
            adapters={adapters}
            snapshot={snapshot}
            hidPorts={hidPorts}
            selectedHidPort={selectedHidPort}
            hidConnecting={hidConnecting || running}
            onSelectHidPort={setSelectedHidPort}
            onRefreshHidPorts={() => void refreshHidPorts()}
            onConnectHid={() => void handleConnectHid()}
            onDisconnectHid={() => void handleDisconnectHid()}
          />
          <KeyboardReactor
            activeKey={activeKey}
            isWindowsTarget={isWindowsTarget}
            selectedTitle={selectedTitle}
            snapshot={snapshot}
            running={running}
          />
          <RuleEditorModal
            activeProject={activeProject}
            errorText={errorText}
            manualKey={manualKey}
            manualParamA={manualParamA}
            manualParamB={manualParamB}
            manualPoolPolicy={manualPoolPolicy}
            manualRefresh={manualRefresh}
            manualRuleKind={manualRuleKind}
            onAddManualRule={handleAddManualRule}
            onRemovePrimitive={(kind, index) => void handleRemovePrimitive(kind, index)}
            onRemoveRule={(index) => void handleRemoveRule(index)}
            setManualKey={setManualKey}
            setManualParamA={setManualParamA}
            setManualParamB={setManualParamB}
            setManualPoolPolicy={setManualPoolPolicy}
            setManualRefresh={setManualRefresh}
            setManualRuleKind={setManualRuleKind}
            setShowAddRule={setShowAddRule}
            showAddRule={showAddRule}
          />
          <InputQueueBar queue={queue} recentEvents={recentEvents} />
        </main>
        <AssistantDrawer
          apiKeyDraft={apiKeyDraft}
          assistantStatus={assistantStatus}
          chatBusy={chatBusy}
          chatInput={chatInput}
          chatEndRef={chatEndRef}
          messages={messages}
          onApiKeyDraftChange={setApiKeyDraft}
          onApplyProposal={(messageId) => void handleApplyProposal(messageId)}
          onCancelProposal={(messageId) => void handleCancelProposal(messageId)}
          onChatInputChange={setChatInput}
          onModelChange={(model) => void handleModelChange(model)}
          onSaveApiKey={(event) => void handleSaveApiKey(event)}
          onSendChat={(event) => void handleSendChat(event)}
          onToggleSettings={() => setShowAiSettings((value) => !value)}
          showAiSettings={showAiSettings}
        />
      </div>
    </div>
  );
}
