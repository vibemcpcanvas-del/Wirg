import { invoke } from "@tauri-apps/api/core";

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

export interface KeymapConfig {
  action_keys: Record<string, string>;
  noise_keys: string[];
  arm_toggle_key: string;
  shutdown_key: string;
  tracked_keys: string[];
  input_rules: InputRule[];
}

export interface ProjectMeta {
  project_id: string;
  title: string;
  order: number;
}

export interface Project {
  meta: ProjectMeta;
  keymap_data: KeymapConfig;
  graph_data: Record<string, unknown>;
  chat_history: Record<string, unknown>[];
}

export interface AdapterStatusItem {
  id: string;
  label: string;
  detail: string;
  connected: boolean;
}

export interface QueuedInputItem {
  id: string;
  key: string;
  dwell_ms: number;
  offset_seconds: number;
}

export interface RuntimeSnapshot {
  authority_state: string;
  active: boolean;
  breaker_tripped: boolean;
  breaker_reason: string;
  dispatched_count: number;
}

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

const FALLBACK_PROJECTS: Project[] = [
  {
    meta: { project_id: "default", title: "Default", order: 0 },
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
  },
];

let fallbackActive = false;

export async function listProjects(): Promise<Project[]> {
  if (!isTauriRuntime()) return FALLBACK_PROJECTS;
  return invoke<Project[]>("list_projects");
}

export async function createProject(title: string): Promise<Project> {
  if (!isTauriRuntime()) {
    const project: Project = {
      ...FALLBACK_PROJECTS[0],
      meta: { project_id: `local-${Date.now()}`, title, order: FALLBACK_PROJECTS.length },
      keymap_data: { ...FALLBACK_PROJECTS[0].keymap_data, input_rules: [] },
    };
    FALLBACK_PROJECTS.push(project);
    return project;
  }
  return invoke<Project>("create_project", { title });
}

export async function setActiveProject(projectId: string): Promise<Project> {
  if (!isTauriRuntime()) {
    return FALLBACK_PROJECTS.find((p) => p.meta.project_id === projectId) ?? FALLBACK_PROJECTS[0];
  }
  return invoke<Project>("set_active_project", { projectId });
}

export async function saveProjectRules(projectId: string, rules: InputRule[]): Promise<Project> {
  if (!isTauriRuntime()) {
    const target = FALLBACK_PROJECTS.find((p) => p.meta.project_id === projectId) ?? FALLBACK_PROJECTS[0];
    target.keymap_data.input_rules = rules;
    return { ...target };
  }
  return invoke<Project>("save_project_rules", { projectId, rules });
}

export async function startRunner(): Promise<RuntimeSnapshot> {
  if (!isTauriRuntime()) {
    fallbackActive = true;
    return {
      authority_state: "armed",
      active: true,
      breaker_tripped: false,
      breaker_reason: "",
      dispatched_count: 0,
    };
  }
  return invoke<RuntimeSnapshot>("start_runner");
}

export async function pauseRunner(): Promise<RuntimeSnapshot> {
  if (!isTauriRuntime()) {
    fallbackActive = false;
    return {
      authority_state: "disarmed",
      active: false,
      breaker_tripped: false,
      breaker_reason: "",
      dispatched_count: 0,
    };
  }
  return invoke<RuntimeSnapshot>("pause_runner");
}

export async function getAdapterStatus(): Promise<AdapterStatusItem[]> {
  if (!isTauriRuntime()) {
    return [
      { id: "visual_observer", label: "Visual Observer", detail: "Active · Focus & Bounds", connected: true },
      { id: "sensor_hook", label: "Sensor Hook", detail: "Connected · Input Watch", connected: true },
      { id: "controller_adapter", label: "Controller Adapter", detail: "Linked · Virtual / Win32", connected: true },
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

export async function previewInputQueue(projectId: string): Promise<QueuedInputItem[]> {
  if (!isTauriRuntime()) {
    return [
      { id: "q-0", key: "d", dwell_ms: 58, offset_seconds: 0.0 },
      { id: "q-1", key: "UP", dwell_ms: 64, offset_seconds: 0.42 },
      { id: "q-2", key: "w", dwell_ms: 52, offset_seconds: 0.89 },
      { id: "q-3", key: "SPACE", dwell_ms: 71, offset_seconds: 1.34 },
      { id: "q-4", key: "d", dwell_ms: 61, offset_seconds: 2.15 },
    ];
  }
  return invoke<QueuedInputItem[]>("preview_input_queue", { projectId });
}

export interface AssistantProposal {
  explanation: string;
  proposed_rules: InputRule[];
  used_remote_llm: boolean;
}

export async function proposeRulesFromChat(
  projectId: string,
  prompt: string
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
    };
  }
  return invoke<AssistantProposal>("propose_rules_from_chat", { projectId, prompt });
}
