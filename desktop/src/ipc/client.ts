import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface InputCondition {
  state_index: number;
  operator: "eq" | "ne" | "lt" | "lte" | "gt" | "gte";
  value: number;
}

export interface InputRule {
  keys: string[];
  conditions?: InputCondition[];
  minimum_interval_seconds?: number;
  refresh_interval_seconds?: number | null;
}

export interface StateVarDef {
  name: string;
  initial: number;
}

export interface TimerPoolDef {
  id: string;
  duration_seconds: number;
  max_slots: number;
  on_full?: "refresh_oldest" | "drop_oldest" | "reject";
  on_retrigger?: "add_or_full_policy" | "relocate_keep_expiry" | "reset_all";
}

export interface ReactionWindowDef {
  id: string;
  duration_seconds: number;
  cancel_keys: string[];
  suppress_target_on_cancel?: boolean;
}

export type RuleTrigger =
  | { kind: "on_key"; key: string }
  | { kind: "on_interval"; seconds: number }
  | { kind: "on_timer_expire"; pool_id: string }
  | { kind: "on_signal"; signal: string; operator: string; value: number };

export type BehaviorGuard =
  | { kind: "var_compare"; var: string; operator: string; value: number }
  | { kind: "window_open"; window_id: string }
  | { kind: "window_closed"; window_id: string }
  | { kind: "pool_active_count"; pool_id: string; operator: string; value: number };

export type BehaviorEffect =
  | { kind: "cycle_var"; var: string; min: number; max: number; step?: number }
  | { kind: "set_var"; var: string; value: number }
  | { kind: "add_var"; var: string; delta: number }
  | { kind: "trigger_pool"; pool_id: string; key_by_var?: string | null }
  | { kind: "open_window"; window_id: string }
  | { kind: "cancel_window"; window_id: string }
  | { kind: "dispatch_keys"; keys: string[] };

export interface BehaviorRule {
  id: string;
  priority?: number;
  trigger: RuleTrigger;
  guards?: BehaviorGuard[];
  effects?: BehaviorEffect[];
}

export interface KeymapConfig {
  action_keys: Record<string, string>;
  noise_keys: string[];
  arm_toggle_key: string;
  shutdown_key: string;
  tracked_keys: string[];
  input_rules: InputRule[];
  state_vars?: StateVarDef[];
  timer_pools?: TimerPoolDef[];
  reaction_windows?: ReactionWindowDef[];
  behavior_rules?: BehaviorRule[];
}

export interface ProjectMeta {
  project_id: string;
  title: string;
  order: number;
}

export interface ProjectSettings {
  target_mode: "virtual" | "windows";
  target_window: string;
  assistant_model: string;
}

export interface Project {
  meta: ProjectMeta;
  keymap_data: KeymapConfig;
  graph_data: Record<string, unknown>;
  chat_history: Record<string, unknown>[];
  settings?: ProjectSettings;
}

export interface AdapterStatusItem {
  id: string;
  label: string;
  detail: string;
  connected: boolean;
}

export interface HidSerialPortItem {
  port_name: string;
  vendor_id: number;
  product_id: number;
}

export interface QueuedInputItem {
  id: string;
  key: string;
  dwell_ms: number;
  offset_seconds: number;
}

export interface WindowTarget {
  title: string;
  is_virtual: boolean;
}

export interface ExecutedKeyEvent {
  id: string;
  key: string;
  dwell_ms: number;
  interval_ms: number;
  target: string;
  is_virtual: boolean;
  timestamp_ms: number;
  status: string;
}

export interface RuntimeSnapshot {
  authority_state: string;
  active: boolean;
  waiting_for_focus: boolean;
  status_detail: string;
  breaker_tripped: boolean;
  breaker_reason: string;
  dispatched_count: number;
  target_mode: "virtual" | "windows";
  target_window: string;
  target_confirmed: boolean;
  recent_events: ExecutedKeyEvent[];
}

export interface AssistantProposal {
  explanation: string;
  proposed_rules: InputRule[];
  proposed_state_vars?: StateVarDef[];
  proposed_timer_pools?: TimerPoolDef[];
  proposed_reaction_windows?: ReactionWindowDef[];
  proposed_behavior_rules?: BehaviorRule[];
  used_remote_llm: boolean;
  model_used: string;
}

export interface AssistantStatus {
  has_api_key: boolean;
  key_source: string;
  selected_model: string;
  available_models: string[];
}

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

const FALLBACK_PROJECTS: Project[] = [
  {
    meta: { project_id: "default", title: "기본 프로젝트", order: 0 },
    keymap_data: {
      action_keys: {
        TELEPORT: "UP",
        BATTERY: "d",
        SNACK: "x",
        REST: "w",
        SHOWBOAT: "q",
        TURN_BACK: "s",
        TURN_LEFT: "LEFT",
        TURN_RIGHT: "RIGHT",
      },
      noise_keys: ["4", "2", "e", "w", "a", "t", "PAGE_DOWN", "f", "g"],
      arm_toggle_key: "CAPS_LOCK",
      shutdown_key: "PAUSE",
      tracked_keys: ["w", "a", "s", "d", "q", "e", "r", "f", "SHIFT", "SPACE", "ENTER"],
      input_rules: [
        { keys: ["d"], minimum_interval_seconds: 0.5, refresh_interval_seconds: 19 },
        { keys: ["UP"], minimum_interval_seconds: 0.8 },
      ],
    },
    graph_data: {},
    chat_history: [],
    settings: {
      target_mode: "virtual",
      target_window: "Sandbox (Virtual)",
      assistant_model: "gpt-6-luna",
    },
  },
];

let fallbackActiveId = "default";
let fallbackActive = false;
let fallbackTargetMode: "virtual" | "windows" = "virtual";
let fallbackTargetTitle = "Sandbox (Virtual)";
let fallbackTargetConfirmed = false;
let fallbackApiKeySet = false;
let fallbackModel = "gpt-6-luna";

function buildFallbackSnapshot(): RuntimeSnapshot {
  return {
    authority_state: fallbackActive ? "armed" : "disarmed",
    active: fallbackActive,
    waiting_for_focus: false,
    status_detail: fallbackActive ? `Running · ${fallbackTargetTitle}` : "Standby",
    breaker_tripped: false,
    breaker_reason: "",
    dispatched_count: 0,
    target_mode: fallbackTargetMode,
    target_window: fallbackTargetTitle,
    target_confirmed: fallbackTargetConfirmed,
    recent_events: [],
  };
}

export async function listProjects(): Promise<Project[]> {
  if (!isTauriRuntime()) return [...FALLBACK_PROJECTS];
  return invoke<Project[]>("list_projects");
}

export async function getActiveProject(): Promise<Project> {
  if (!isTauriRuntime()) {
    return FALLBACK_PROJECTS.find((p) => p.meta.project_id === fallbackActiveId) ?? FALLBACK_PROJECTS[0];
  }
  return invoke<Project>("get_active_project");
}

export async function createProject(title: string): Promise<Project> {
  if (!isTauriRuntime()) {
    const project: Project = {
      meta: { project_id: `local-${Date.now()}`, title, order: FALLBACK_PROJECTS.length },
      keymap_data: { ...FALLBACK_PROJECTS[0].keymap_data, input_rules: [] },
      graph_data: {},
      chat_history: [],
      settings: {
        target_mode: "virtual",
        target_window: "Sandbox (Virtual)",
        assistant_model: fallbackModel,
      },
    };
    FALLBACK_PROJECTS.push(project);
    fallbackActiveId = project.meta.project_id;
    return project;
  }
  return invoke<Project>("create_project", { title });
}

export async function setActiveProject(projectId: string): Promise<Project> {
  if (!isTauriRuntime()) {
    fallbackActiveId = projectId;
    return FALLBACK_PROJECTS.find((p) => p.meta.project_id === projectId) ?? FALLBACK_PROJECTS[0];
  }
  return invoke<Project>("set_active_project", { projectId });
}

export async function renameProject(projectId: string, title: string): Promise<Project> {
  if (!isTauriRuntime()) {
    const target = FALLBACK_PROJECTS.find((p) => p.meta.project_id === projectId);
    if (!target || !title.trim()) throw new Error("유효하지 않은 프로젝트 이름입니다.");
    target.meta.title = title.trim();
    return { ...target };
  }
  return invoke<Project>("rename_project", { projectId, title });
}

export async function deleteProject(projectId: string): Promise<Project[]> {
  if (!isTauriRuntime()) {
    if (FALLBACK_PROJECTS.length <= 1) throw new Error("마지막 프로젝트는 삭제할 수 없습니다.");
    const idx = FALLBACK_PROJECTS.findIndex((p) => p.meta.project_id === projectId);
    if (idx !== -1) FALLBACK_PROJECTS.splice(idx, 1);
    fallbackActiveId = FALLBACK_PROJECTS[0].meta.project_id;
    return [...FALLBACK_PROJECTS];
  }
  return invoke<Project[]>("delete_project", { projectId });
}

export async function saveProjectRules(projectId: string, rules: InputRule[]): Promise<Project> {
  if (!isTauriRuntime()) {
    const target = FALLBACK_PROJECTS.find((p) => p.meta.project_id === projectId) ?? FALLBACK_PROJECTS[0];
    target.keymap_data = { ...target.keymap_data, input_rules: rules };
    return { ...target };
  }
  return invoke<Project>("save_project_rules", { projectId, rules });
}

export async function saveProjectChat(
  projectId: string,
  chatHistory: Record<string, unknown>[]
): Promise<Project> {
  if (!isTauriRuntime()) {
    const target = FALLBACK_PROJECTS.find((p) => p.meta.project_id === projectId) ?? FALLBACK_PROJECTS[0];
    target.chat_history = [...chatHistory];
    return { ...target };
  }
  return invoke<Project>("save_project_chat", { projectId, chatHistory });
}

export async function saveProject(params: {
  projectId: string;
  title?: string;
  rules?: InputRule[];
  keymapData?: KeymapConfig;
  chatHistory?: Record<string, unknown>[];
  settings?: ProjectSettings;
}): Promise<Project> {
  if (!isTauriRuntime()) {
    const target =
      FALLBACK_PROJECTS.find((p) => p.meta.project_id === params.projectId) ?? FALLBACK_PROJECTS[0];
    if (params.title) target.meta.title = params.title;
    if (params.keymapData) target.keymap_data = { ...params.keymapData };
    if (params.rules) target.keymap_data = { ...target.keymap_data, input_rules: params.rules };
    if (params.chatHistory) target.chat_history = [...params.chatHistory];
    if (params.settings) target.settings = { ...params.settings };
    return { ...target };
  }
  return invoke<Project>("save_project", {
    projectId: params.projectId,
    title: params.title,
    rules: params.rules,
    keymapData: params.keymapData,
    chatHistory: params.chatHistory,
    settings: params.settings,
  });
}

export async function exportProjectJson(projectId: string): Promise<string> {
  if (!isTauriRuntime()) {
    const target = FALLBACK_PROJECTS.find((p) => p.meta.project_id === projectId) ?? FALLBACK_PROJECTS[0];
    return JSON.stringify(target, null, 2);
  }
  return invoke<string>("export_project_json", { projectId });
}

export async function importProjectJson(rawJson: string): Promise<Project> {
  if (!isTauriRuntime()) {
    const parsed = JSON.parse(rawJson) as Partial<Project>;
    const created = await createProject(parsed.meta?.title || "가져온 프로젝트");
    if (parsed.keymap_data) created.keymap_data = parsed.keymap_data;
    if (parsed.chat_history) created.chat_history = parsed.chat_history;
    if (parsed.settings) created.settings = parsed.settings;
    return created;
  }
  return invoke<Project>("import_project_json", { rawJson });
}

export async function enumerateWindows(): Promise<WindowTarget[]> {
  if (!isTauriRuntime()) {
    return [{ title: "Sandbox (Virtual)", is_virtual: true }];
  }
  return invoke<WindowTarget[]>("enumerate_windows");
}

export async function configureTarget(
  mode: "virtual" | "windows",
  title: string,
  confirmed: boolean
): Promise<RuntimeSnapshot> {
  if (!isTauriRuntime()) {
    fallbackTargetMode = mode;
    fallbackTargetTitle = title;
    fallbackTargetConfirmed = confirmed;
    return buildFallbackSnapshot();
  }
  return invoke<RuntimeSnapshot>("configure_target", { mode, title, confirmed });
}

export async function startRunner(): Promise<RuntimeSnapshot> {
  if (!isTauriRuntime()) {
    fallbackActive = true;
    return buildFallbackSnapshot();
  }
  return invoke<RuntimeSnapshot>("start_runner");
}

export async function pauseRunner(): Promise<RuntimeSnapshot> {
  if (!isTauriRuntime()) {
    fallbackActive = false;
    return buildFallbackSnapshot();
  }
  return invoke<RuntimeSnapshot>("pause_runner");
}

export async function getRuntimeSnapshot(): Promise<RuntimeSnapshot> {
  if (!isTauriRuntime()) {
    return buildFallbackSnapshot();
  }
  return invoke<RuntimeSnapshot>("get_runtime_snapshot");
}

export async function getAdapterStatus(): Promise<AdapterStatusItem[]> {
  if (!isTauriRuntime()) {
    return [
      { id: "visual_observer", label: "Visual Observer", detail: "Active · Focus & Bounds", connected: true },
      { id: "sensor_hook", label: "Sensor Hook", detail: "Connected · Global Hotkeys & Input", connected: true },
      { id: "controller_adapter", label: "Controller Adapter", detail: "Sandbox · Virtual", connected: true },
      { id: "hardware_hid", label: "USB HID Adapter", detail: "Not connected", connected: false },
      {
        id: "cadence_monitor",
        label: "Cadence Monitor",
        detail: fallbackActive ? "Active · Fail-Closed" : "Standby · Fail-Closed",
        connected: fallbackActive,
      },
    ];
  }
  return invoke<AdapterStatusItem[]>("get_adapter_status");
}

export async function getHidSerialPorts(): Promise<HidSerialPortItem[]> {
  if (!isTauriRuntime()) return [];
  return invoke<HidSerialPortItem[]>("get_hid_serial_ports");
}

export async function connectHidAdapter(portName: string): Promise<string> {
  if (!isTauriRuntime()) throw new Error("USB HID connection is available in the desktop runtime");
  return invoke<string>("connect_hid_adapter", { portName });
}

export async function disconnectHidAdapter(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>("disconnect_hid_adapter");
}

export async function previewInputQueue(projectId: string): Promise<QueuedInputItem[]> {
  if (!isTauriRuntime()) {
    const project = FALLBACK_PROJECTS.find((p) => p.meta.project_id === projectId) ?? FALLBACK_PROJECTS[0];
    return project.keymap_data.input_rules.slice(0, 5).map((r, i) => ({
      id: `q-${i}`,
      key: r.keys[0] ?? "d",
      dwell_ms: 58,
      offset_seconds: Number((i * 0.42).toFixed(2)),
    }));
  }
  return invoke<QueuedInputItem[]>("preview_input_queue", { projectId });
}

export async function proposeRulesFromChat(
  projectId: string,
  prompt: string,
  model?: string
): Promise<AssistantProposal> {
  if (!isTauriRuntime()) {
    const secMatch = prompt.match(/(\d+(?:\.\d+)?)\s*초/);
    const keyMatch = prompt.match(/\b([a-zA-Z]|UP|LEFT|RIGHT|SPACE)\b/i);
    const key = keyMatch ? keyMatch[1] : "d";
    const refresh = secMatch ? parseFloat(secMatch[1]) : 15;
    return {
      explanation: `${key.toUpperCase()} 키를 ${refresh}초 주기로 실행하는 규칙을 준비했습니다.`,
      proposed_rules: [{ keys: [key], minimum_interval_seconds: 0.5, refresh_interval_seconds: refresh }],
      used_remote_llm: false,
      model_used: "offline-parser",
    };
  }
  return invoke<AssistantProposal>("propose_rules_from_chat", { projectId, prompt, model });
}

export async function setAssistantApiKey(apiKey: string): Promise<void> {
  if (!isTauriRuntime()) {
    fallbackApiKeySet = apiKey.trim().length > 0;
    return;
  }
  return invoke<void>("set_assistant_api_key", { apiKey });
}

export async function hasAssistantApiKey(): Promise<boolean> {
  if (!isTauriRuntime()) {
    return fallbackApiKeySet;
  }
  return invoke<boolean>("has_assistant_api_key");
}

export async function getAssistantStatus(): Promise<AssistantStatus> {
  if (!isTauriRuntime()) {
    return {
      has_api_key: fallbackApiKeySet,
      key_source: fallbackApiKeySet ? "memory" : "none",
      selected_model: fallbackModel,
      available_models: ["gpt-6-luna", "gemini-3-8-flash", "deepseek-v4-1-flash-1017"],
    };
  }
  return invoke<AssistantStatus>("get_assistant_status");
}

export async function setAssistantModel(model: string): Promise<AssistantStatus> {
  if (!isTauriRuntime()) {
    fallbackModel = model;
    return getAssistantStatus();
  }
  return invoke<AssistantStatus>("set_assistant_model", { model });
}

export async function subscribeRunnerEvents(
  onTick: (ev: ExecutedKeyEvent) => void,
  onState: (snap: RuntimeSnapshot) => void
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  const unlisteners: UnlistenFn[] = [];
  unlisteners.push(
    await listen<ExecutedKeyEvent>("runner://tick", (event) => {
      onTick(event.payload);
    })
  );
  unlisteners.push(
    await listen<RuntimeSnapshot>("runner://state", (event) => {
      onState(event.payload);
    })
  );
  return () => {
    for (const unlisten of unlisteners) {
      unlisten();
    }
  };
}
