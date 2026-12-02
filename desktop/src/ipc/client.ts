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
  | { kind: "dispatch_keys"; keys: string[] }
  | { kind: "dispatch_random_key"; keys: string[] };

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

export interface ProjectContextMemory {
  rolling_summary: string;
  summarized_turn_count: number;
  domain_notes: string[];
}

export interface Project {
  meta: ProjectMeta;
  keymap_data: KeymapConfig;
  graph_data: Record<string, unknown>;
  chat_history: ChatEntry[];
  settings?: ProjectSettings;
  context_memory?: ProjectContextMemory;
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
  flight_ms: number;
  rollover_ms: number;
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
  auto_pause_on_human_input?: boolean;
  state_seq?: number;
}

export interface AssistantProposal {
  explanation: string;
  proposed_rules: InputRule[];
  proposed_state_vars?: StateVarDef[];
  proposed_timer_pools?: TimerPoolDef[];
  proposed_reaction_windows?: ReactionWindowDef[];
  proposed_behavior_rules?: BehaviorRule[];
  remove_rule_keys?: string[];
  remove_state_vars?: string[];
  remove_timer_pools?: string[];
  remove_reaction_windows?: string[];
  remove_behavior_rules?: string[];
  used_remote_llm: boolean;
  model_used: string;
}

export type ProposalResolution = "applied" | "cancelled";

export interface StoredAssistantProposal extends AssistantProposal {
  resolved?: ProposalResolution;
}

export interface ChatEntry {
  id: string;
  role: "user" | "assistant";
  text: string;
  proposal?: StoredAssistantProposal;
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
  chatHistory: ChatEntry[]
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
  graphData?: Record<string, unknown>;
  chatHistory?: ChatEntry[];
  settings?: ProjectSettings;
}): Promise<Project> {
  if (!isTauriRuntime()) {
    const target =
      FALLBACK_PROJECTS.find((p) => p.meta.project_id === params.projectId) ?? FALLBACK_PROJECTS[0];
    if (params.title) target.meta.title = params.title;
    if (params.keymapData) target.keymap_data = { ...params.keymapData };
    if (params.rules) target.keymap_data = { ...target.keymap_data, input_rules: params.rules };
    if (params.graphData) target.graph_data = { ...params.graphData };
    if (params.chatHistory) target.chat_history = [...params.chatHistory];
    if (params.settings) target.settings = { ...params.settings };
    return { ...target };
  }
  return invoke<Project>("save_project", {
    projectId: params.projectId,
    title: params.title,
    rules: params.rules,
    keymapData: params.keymapData,
    graphData: params.graphData,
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
      flight_ms: 190,
      rollover_ms: 0,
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

export async function applyAssistantProposal(
  projectId: string,
  proposal: AssistantProposal
): Promise<Project> {
  if (!isTauriRuntime()) {
    const target =
      FALLBACK_PROJECTS.find((p) => p.meta.project_id === projectId) ?? FALLBACK_PROJECTS[0];
    const removeKeys = new Set((proposal.remove_rule_keys ?? []).map((k) => k.toUpperCase()));
    const nextRules = (target.keymap_data.input_rules ?? []).filter(
      (r) => !r.keys.some((k) => removeKeys.has(k.toUpperCase()))
    );
    for (const rule of proposal.proposed_rules ?? []) {
      const idx = nextRules.findIndex(
        (r) => JSON.stringify(r.keys) === JSON.stringify(rule.keys)
      );
      if (idx >= 0) nextRules[idx] = rule;
      else nextRules.push(rule);
    }
    target.keymap_data = {
      ...target.keymap_data,
      input_rules: nextRules,
      state_vars: [
        ...(target.keymap_data.state_vars ?? []).filter(
          (v) => !(proposal.remove_state_vars ?? []).includes(v.name) &&
            !(proposal.proposed_state_vars ?? []).some((n) => n.name === v.name)
        ),
        ...(proposal.proposed_state_vars ?? []),
      ],
      timer_pools: [
        ...(target.keymap_data.timer_pools ?? []).filter(
          (p) => !(proposal.remove_timer_pools ?? []).includes(p.id) &&
            !(proposal.proposed_timer_pools ?? []).some((n) => n.id === p.id)
        ),
        ...(proposal.proposed_timer_pools ?? []),
      ],
      reaction_windows: [
        ...(target.keymap_data.reaction_windows ?? []).filter(
          (w) => !(proposal.remove_reaction_windows ?? []).includes(w.id) &&
            !(proposal.proposed_reaction_windows ?? []).some((n) => n.id === w.id)
        ),
        ...(proposal.proposed_reaction_windows ?? []),
      ],
      behavior_rules: [
        ...(target.keymap_data.behavior_rules ?? []).filter(
          (r) => !(proposal.remove_behavior_rules ?? []).includes(r.id) &&
            !(proposal.proposed_behavior_rules ?? []).some((n) => n.id === r.id)
        ),
        ...(proposal.proposed_behavior_rules ?? []),
      ],
    };
    return { ...target };
  }
  return invoke<Project>("apply_assistant_proposal", { projectId, proposal });
}

export async function setAssistantApiKey(apiKey: string): Promise<AssistantStatus> {
  if (!isTauriRuntime()) {
    fallbackApiKeySet = apiKey.trim().length > 0;
    return getAssistantStatus();
  }
  return invoke<AssistantStatus>("set_assistant_api_key", { apiKey });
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

export interface KeystrokeSample {
  key: string;
  prev_key: string | null;
  dwell_ms: number;
  flight_ms: number;
}

export interface MouseTrajectorySample {
  distance_px: number;
  target_width_px: number;
  duration_ms: number;
  curvature_ratio: number;
  overshoot_ratio: number;
  click_dwell_ms: number;
}

export interface HabitCalibration {
  custom: boolean;
  sample_count: number;
  mean_dwell_ms: number;
  std_dwell_ms: number;
  mean_flight_ms: number;
  std_flight_ms: number;
  per_key_dwell_ms: Record<string, number>;
  digraph_flight_ms: Record<string, number>;
}

export interface MouseHabitProfile {
  custom: boolean;
  sample_count: number;
  fitts_a_ms: number;
  fitts_b_ms_per_bit: number;
  mean_curvature: number;
  mean_overshoot: number;
  mean_click_dwell_ms: number;
}

export type ProfilerCollectionState = "off" | "collecting" | "auto_paused_converged";

export interface HabitProfilerStatus {
  enabled: boolean;
  state: ProfilerCollectionState;
  logging_enabled: boolean;
  keyboard_samples: number;
  mouse_samples: number;
  convergence_progress: number;
  profile_path: string;
  log_path: string;
  log_record_count: number;
  keyboard_calibration: HabitCalibration;
  mouse_profile: MouseHabitProfile;
}

export interface CadenceMetricPoint {
  index: number;
  ts_ms: number;
  interval_cv: number;
  autocorr_lag1: number;
  dwell_entropy: number;
  robotic_risk_score: number;
}

export interface CadenceThresholds {
  robotic_risk_max: number;
  interval_cv_min: number;
  autocorr_max: number;
  dwell_entropy_min: number;
}

export interface ArlogStats {
  file_path: string;
  record_count: number;
  skipped_corrupt_lines: number;
  enabled: boolean;
  dropped_events?: number;
  rotated_archive_count?: number;
}

export interface CadenceSeriesSnapshot {
  thresholds: CadenceThresholds;
  points: CadenceMetricPoint[];
  log_stats: ArlogStats;
}

let fallbackProfilerEnabled = true;
let fallbackLoggingEnabled = true;
let fallbackKbSamples = 0;
let fallbackMouseSamples = 0;

function buildFallbackProfilerStatus(): HabitProfilerStatus {
  const converged = fallbackKbSamples >= 48;
  return {
    enabled: fallbackProfilerEnabled,
    state: !fallbackProfilerEnabled
      ? "off"
      : converged
      ? "auto_paused_converged"
      : "collecting",
    logging_enabled: fallbackLoggingEnabled,
    keyboard_samples: fallbackKbSamples,
    mouse_samples: fallbackMouseSamples,
    convergence_progress: converged ? 1 : Math.min(0.99, fallbackKbSamples / 48),
    profile_path: ".adaptive-runner/habit-profile.arprof",
    log_path: ".adaptive-runner/telemetry/session.arlog",
    log_record_count: fallbackKbSamples + fallbackMouseSamples,
    keyboard_calibration: {
      custom: fallbackKbSamples >= 4,
      sample_count: fallbackKbSamples,
      mean_dwell_ms: 58,
      std_dwell_ms: 11,
      mean_flight_ms: 340,
      std_flight_ms: 68,
      per_key_dwell_ms: {},
      digraph_flight_ms: {},
    },
    mouse_profile: {
      custom: fallbackMouseSamples >= 4,
      sample_count: fallbackMouseSamples,
      fitts_a_ms: 85,
      fitts_b_ms_per_bit: 135,
      mean_curvature: 1.07,
      mean_overshoot: 0.04,
      mean_click_dwell_ms: 72,
    },
  };
}

export async function getProfilerStatus(): Promise<HabitProfilerStatus> {
  if (!isTauriRuntime()) return buildFallbackProfilerStatus();
  return invoke<HabitProfilerStatus>("get_profiler_status");
}

export async function setProfilerEnabled(enabled: boolean): Promise<HabitProfilerStatus> {
  if (!isTauriRuntime()) {
    fallbackProfilerEnabled = enabled;
    return buildFallbackProfilerStatus();
  }
  return invoke<HabitProfilerStatus>("set_profiler_enabled", { enabled });
}

export async function setTelemetryLoggingEnabled(enabled: boolean): Promise<HabitProfilerStatus> {
  if (!isTauriRuntime()) {
    fallbackLoggingEnabled = enabled;
    return buildFallbackProfilerStatus();
  }
  return invoke<HabitProfilerStatus>("set_telemetry_logging_enabled", { enabled });
}

export async function ingestHabitKeySample(sample: KeystrokeSample): Promise<HabitProfilerStatus> {
  if (!isTauriRuntime()) {
    if (fallbackProfilerEnabled) fallbackKbSamples += 1;
    return buildFallbackProfilerStatus();
  }
  return invoke<HabitProfilerStatus>("ingest_habit_key_sample", { sample });
}

export async function ingestHabitMouseSample(
  sample: MouseTrajectorySample
): Promise<HabitProfilerStatus> {
  if (!isTauriRuntime()) {
    if (fallbackProfilerEnabled) fallbackMouseSamples += 1;
    return buildFallbackProfilerStatus();
  }
  return invoke<HabitProfilerStatus>("ingest_habit_mouse_sample", { sample });
}

export async function resetHabitProfiler(): Promise<HabitProfilerStatus> {
  if (!isTauriRuntime()) {
    fallbackKbSamples = 0;
    fallbackMouseSamples = 0;
    return buildFallbackProfilerStatus();
  }
  return invoke<HabitProfilerStatus>("reset_habit_profiler");
}

export async function getCadenceSeries(limit = 120): Promise<CadenceSeriesSnapshot> {
  if (!isTauriRuntime()) {
    return {
      thresholds: {
        robotic_risk_max: 0.7,
        interval_cv_min: 0.08,
        autocorr_max: 0.85,
        dwell_entropy_min: 1.1,
      },
      points: [],
      log_stats: {
        file_path: ".adaptive-runner/telemetry/session.arlog",
        record_count: fallbackKbSamples + fallbackMouseSamples,
        skipped_corrupt_lines: 0,
        enabled: fallbackLoggingEnabled,
      },
    };
  }
  return invoke<CadenceSeriesSnapshot>("get_cadence_series", { limit });
}

export async function minimizeToTray(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>("minimize_to_tray");
}

export async function setAutoPauseOnHumanInput(enabled: boolean): Promise<RuntimeSnapshot> {
  if (!isTauriRuntime()) {
    return { ...buildFallbackSnapshot(), auto_pause_on_human_input: enabled };
  }
  return invoke<RuntimeSnapshot>("set_auto_pause_on_human_input", { enabled });
}


export interface ProvenanceStats {
  admitted_human_events: number;
  rejected_synthetic_software: number;
  rejected_synthetic_hid: number;
  rejected_during_armed_or_cooldown: number;
  digraph_gaps_marked: number;
}

export interface PolicyObservabilityStats {
  neural_calls: number;
  fallback_calls: number;
  circuit_breaker_trips: number;
  last_latency_us: number;
  circuit_open: boolean;
}

export interface PlatformCapabilities {
  os: string;
  display_server: string;
  uinput_available: boolean;
  native_io_compiled: boolean;
  recommended_backend: string;
}

export interface CollectorStatusResponse {
  enabled: boolean;
  state: "off" | "collecting" | "auto_paused_converged";
  gate_state: "armed" | "draining" | "disarmed_clean" | "human_collectable";
  keyboard_samples: number;
  mouse_samples: number;
  convergence_progress: number;
  provenance_stats: ProvenanceStats;
  rotated_archive_count: number;
  state_seq: number;
}

export interface HubModuleSummary {
  name: string;
  status: string;
  independent_lifecycle: boolean;
}

export interface HubHealthResponse {
  version: string;
  runner_armed: boolean;
  collector_enabled: boolean;
  motor_stats: PolicyObservabilityStats;
  modules: HubModuleSummary[];
  state_seq: number;
}

export async function collectorStart(): Promise<CollectorStatusResponse> {
  if (!isTauriRuntime()) {
    fallbackProfilerEnabled = true;
    return collectorStatus();
  }
  return invoke<CollectorStatusResponse>("collector_start");
}

export async function collectorPause(): Promise<CollectorStatusResponse> {
  if (!isTauriRuntime()) {
    fallbackProfilerEnabled = false;
    return collectorStatus();
  }
  return invoke<CollectorStatusResponse>("collector_pause");
}

export async function collectorStatus(): Promise<CollectorStatusResponse> {
  if (!isTauriRuntime()) {
    return {
      enabled: fallbackProfilerEnabled,
      state: fallbackProfilerEnabled ? "collecting" : "off",
      gate_state: "human_collectable",
      keyboard_samples: fallbackKbSamples,
      mouse_samples: fallbackMouseSamples,
      convergence_progress: Math.min(0.99, fallbackKbSamples / 48),
      rotated_archive_count: 0,
      state_seq: Date.now(),
      provenance_stats: {
        admitted_human_events: fallbackKbSamples,
        rejected_synthetic_software: 0,
        rejected_synthetic_hid: 0,
        rejected_during_armed_or_cooldown: 0,
        digraph_gaps_marked: 0,
      },
    };
  }
  return invoke<CollectorStatusResponse>("collector_status");
}

export async function hubHealth(): Promise<HubHealthResponse> {
  if (!isTauriRuntime()) {
    return {
      version: "3.4.0",
      runner_armed: fallbackActive,
      collector_enabled: fallbackProfilerEnabled,
      motor_stats: {
        neural_calls: 0,
        fallback_calls: 0,
        circuit_breaker_trips: 0,
        last_latency_us: 0,
        circuit_open: false,
      },
      state_seq: Date.now(),
      modules: [
        { name: "hub", status: "healthy", independent_lifecycle: true },
        { name: "collector", status: fallbackProfilerEnabled ? "collecting" : "paused", independent_lifecycle: true },
        { name: "runner", status: fallbackActive ? "armed" : "disarmed", independent_lifecycle: true },
        { name: "motor", status: "ready", independent_lifecycle: true },
        { name: "calibration", status: "ready", independent_lifecycle: true },
      ],
    };
  }
  return invoke<HubHealthResponse>("hub_health");
}

export async function getPlatformCapabilities(): Promise<PlatformCapabilities> {
  if (!isTauriRuntime()) {
    return {
      os: "browser",
      display_server: "dom",
      uinput_available: false,
      native_io_compiled: false,
      recommended_backend: "Virtual Sandbox",
    };
  }
  return invoke<PlatformCapabilities>("get_platform_capabilities");
}

export async function getMotorPolicyStats(): Promise<PolicyObservabilityStats> {
  if (!isTauriRuntime()) {
    return {
      neural_calls: 0,
      fallback_calls: 0,
      circuit_breaker_trips: 0,
      last_latency_us: 0,
      circuit_open: false,
    };
  }
  return invoke<PolicyObservabilityStats>("get_motor_policy_stats");
}

export async function promoteCalibrationArtifact(
  artifactPath: string,
  manifestJson: string
): Promise<PolicyObservabilityStats> {
  if (!isTauriRuntime()) {
    return getMotorPolicyStats();
  }
  return invoke<PolicyObservabilityStats>("promote_calibration_artifact", {
    artifactPath,
    manifestJson,
  });
}

export async function subscribeCollectorState(
  onCollector: (status: CollectorStatusResponse) => void
): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  const unlisten: UnlistenFn = await listen<CollectorStatusResponse>(
    "collector://state",
    (event) => onCollector(event.payload)
  );
  return () => {
    unlisten();
  };
}

export interface NativeCalibrationReport {
  artifact_sha256: string;
  artifact_bytes: number;
  human_samples_used: number;
  rejected_synthetic: number;
  lora_merged: boolean;
  w2_fit_ms: number;
  policy_stats: PolicyObservabilityStats;
}

export async function runNativeCalibration(): Promise<NativeCalibrationReport> {
  if (!isTauriRuntime()) {
    return {
      artifact_sha256: "browser-preview",
      artifact_bytes: 0,
      human_samples_used: 0,
      rejected_synthetic: 0,
      lora_merged: false,
      w2_fit_ms: 0,
      policy_stats: await getMotorPolicyStats(),
    };
  }
  return invoke<NativeCalibrationReport>("run_native_calibration");
}

export async function rollbackCalibrationArtifact(): Promise<PolicyObservabilityStats> {
  if (!isTauriRuntime()) {
    return getMotorPolicyStats();
  }
  return invoke<PolicyObservabilityStats>("rollback_calibration_artifact");
}

export interface DriftReport {
  psi_ln: number;
  status: "insufficient_data" | "stable" | "warn" | "halt_drift";
  baseline_n: number;
  candidate_n: number;
  recommendation: string;
}

export async function checkCalibrationDrift(): Promise<DriftReport> {
  if (!isTauriRuntime()) {
    return {
      psi_ln: 0,
      status: "insufficient_data",
      baseline_n: 0,
      candidate_n: 0,
      recommendation: "Collect at least 20 verified human keystrokes to evaluate drift.",
    };
  }
  return invoke<DriftReport>("check_calibration_drift");
}

export interface IntegrityTelemetry {
  intervals: number[];
  actions: string[];
  feeder_statuses: string[];
  lock_jitter: number[];
  step_jitter: number[];
  model_values: number[];
  key_distances?: number[];
  dwells_ms?: number[];
}

export interface IntegrityReport {
  periodic_collapse: boolean;
  fixed_035_artifact: boolean;
  fixed_interval_fraction: number;
  action_entropy: number;
  entropy_collapse: boolean;
  missing_stale_rate: number;
  max_lock_step_jitter: number;
  model_divergence: boolean;
  trip: boolean;
  reasons: string[];
}

export interface PointerStep {
  dx: number;
  dy: number;
  dt_ms: number;
}

export interface KeystrokeSampleInput {
  key: string;
  prev_key?: string | null;
  dwell_ms: number;
  flight_ms: number;
}

export async function triggerHumanOverride(): Promise<RuntimeSnapshot> {
  if (!isTauriRuntime()) {
    return getRuntimeSnapshot();
  }
  return invoke<RuntimeSnapshot>("trigger_human_override");
}

export async function evaluateCadenceGuard(
  telemetry: IntegrityTelemetry
): Promise<IntegrityReport> {
  if (!isTauriRuntime()) {
    return {
      periodic_collapse: false,
      fixed_035_artifact: false,
      fixed_interval_fraction: 0,
      action_entropy: 0,
      entropy_collapse: false,
      missing_stale_rate: 0,
      max_lock_step_jitter: 0,
      model_divergence: false,
      trip: false,
      reasons: [],
    };
  }
  return invoke<IntegrityReport>("evaluate_cadence_guard", { telemetry });
}

export async function recordHabitCalibration(
  samples: KeystrokeSampleInput[]
): Promise<HabitCalibration> {
  if (!isTauriRuntime()) {
    const status = await getProfilerStatus();
    return status.keyboard_calibration;
  }
  return invoke<HabitCalibration>("record_habit_calibration", { samples });
}

export async function previewMouseTrajectory(
  targetDx: number,
  targetDy: number,
  durationMs: number
): Promise<PointerStep[]> {
  if (!isTauriRuntime()) {
    return [];
  }
  return invoke<PointerStep[]>("preview_mouse_trajectory", {
    targetDx,
    targetDy,
    durationMs,
  });
}

export interface ProblemDetails {
  type: string;
  title: string;
  status: number;
  detail?: string | null;
  instance?: string | null;
}

const DOM_CODE_TO_CANONICAL: Record<string, string> = {
  ArrowUp: "UP",
  ArrowDown: "DOWN",
  ArrowLeft: "LEFT",
  ArrowRight: "RIGHT",
  ShiftLeft: "LSHIFT",
  ShiftRight: "RSHIFT",
  ControlLeft: "LCTRL",
  ControlRight: "RCTRL",
  AltLeft: "LALT",
  AltRight: "RALT",
  MetaLeft: "LWIN",
  MetaRight: "RWIN",
  ContextMenu: "MENU",
  Space: "SPACE",
  Enter: "ENTER",
  Escape: "ESC",
  Tab: "TAB",
  Backspace: "BACKSPACE",
  Delete: "DELETE",
  Insert: "INSERT",
  Home: "HOME",
  End: "END",
  PageUp: "PAGE_UP",
  PageDown: "PAGE_DOWN",
  CapsLock: "CAPS_LOCK",
  Pause: "PAUSE",
  PrintScreen: "PRINT_SCREEN",
  ScrollLock: "SCROLL_LOCK",
  NumLock: "NUM_LOCK",
  KanaMode: "HANGUL",
  HangulMode: "HANGUL",
  Lang1: "HANGUL",
  HanjaMode: "HANJA",
  Lang2: "HANJA",
  Backquote: "GRAVE",
  Minus: "MINUS",
  Equal: "EQUAL",
  BracketLeft: "LBRACKET",
  BracketRight: "RBRACKET",
  Backslash: "BACKSLASH",
  Semicolon: "SEMICOLON",
  Quote: "APOSTROPHE",
  Comma: "COMMA",
  Period: "PERIOD",
  Slash: "SLASH",
  Numpad0: "NUMPAD0",
  Numpad1: "NUMPAD1",
  Numpad2: "NUMPAD2",
  Numpad3: "NUMPAD3",
  Numpad4: "NUMPAD4",
  Numpad5: "NUMPAD5",
  Numpad6: "NUMPAD6",
  Numpad7: "NUMPAD7",
  Numpad8: "NUMPAD8",
  Numpad9: "NUMPAD9",
  NumpadEnter: "NUMPAD_ENTER",
  NumpadAdd: "NUMPAD_ADD",
  NumpadSubtract: "NUMPAD_SUB",
  NumpadMultiply: "NUMPAD_MUL",
  NumpadDivide: "NUMPAD_DIV",
  NumpadDecimal: "NUMPAD_DEC",
};

export function toCanonicalKeyName(input: { code?: string; key?: string }): string | null {
  const code = (input.code ?? "").trim();
  if (code && code in DOM_CODE_TO_CANONICAL) {
    return DOM_CODE_TO_CANONICAL[code];
  }
  if (/^Key[A-Z]$/.test(code)) {
    return code.slice(3).toLowerCase();
  }
  if (/^Digit[0-9]$/.test(code)) {
    return code.slice(5);
  }
  if (/^F(?:[1-9]|1[0-9]|2[0-4])$/.test(code)) {
    return code;
  }
  const key = input.key ?? "";
  if (key === " ") return "SPACE";
  if (/^[a-zA-Z]$/.test(key)) return key.toLowerCase();
  if (/^[0-9]$/.test(key)) return key;
  return null;
}
