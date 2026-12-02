//! Typed Tauri v2 IPC commands exposed to the Modern Black React frontend.

use crate::authority::AuthorityState;
use crate::habit_profiler::{
    CadenceSeriesSnapshot, HabitProfilerService, HabitProfilerStatus, MouseTrajectorySample,
};
use crate::integrity::{IntegrityReport, IntegrityTelemetry};
use crate::llm::{
    apply_proposal_to_keymap, load_api_key_with_workspace, propose_rules_with_context,
    save_api_key_with_workspace, AssistantProposal, AssistantStatus, DEFAULT_MODEL,
    SUPPORTED_MODELS,
};
use crate::motor::{HabitCalibration, KeystrokeSample, PlannedKeyEvent, PointerStep};
use crate::project_store::{Project, ProjectSettings, ProjectStore};
use crate::rules::InputRule;
use crate::runner::{ExecutedKeyEvent, RunnerRuntime, TargetMode};
use crate::win32_io::{enumerate_target_windows, WindowTarget};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tauri::State;

pub struct AppState {
    pub workspace: PathBuf,
    pub runtime: Arc<RunnerRuntime>,
    pub selected_model: Mutex<String>,
    pub profiler: Arc<HabitProfilerService>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterStatusItem {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub connected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HidSerialPortItem {
    pub port_name: String,
    pub vendor_id: u16,
    pub product_id: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeSnapshot {
    pub authority_state: String,
    pub active: bool,
    pub waiting_for_focus: bool,
    pub status_detail: String,
    pub breaker_tripped: bool,
    pub breaker_reason: String,
    pub dispatched_count: usize,
    pub target_mode: TargetMode,
    pub target_window: String,
    pub target_confirmed: bool,
    pub recent_events: Vec<ExecutedKeyEvent>,
    #[serde(default)]
    pub auto_pause_on_human_input: bool,
    #[serde(default)]
    pub state_seq: u64,
}

fn store(state: &State<'_, AppState>) -> ProjectStore {
    ProjectStore::new(&state.workspace)
}



fn authority_label(state: AuthorityState) -> &'static str {
    match state {
        AuthorityState::Disarmed => "disarmed",
        AuthorityState::Armed => "armed",
        AuthorityState::HumanTakeoverDebounce => "human_takeover",
        AuthorityState::HandoffCooldown => "handoff_cooldown",
        AuthorityState::ShutdownCheckpoint => "shutdown",
    }
}

fn apply_project_to_runtime(state: &State<'_, AppState>, project: &Project) {
    state.runtime.update_keymap(project.keymap_data.clone());
    let mode = if project.settings.target_mode == "windows" {
        TargetMode::Windows
    } else {
        TargetMode::Virtual
    };
    let title = if project.settings.target_window.trim().is_empty() {
        "Sandbox (Virtual)".to_string()
    } else {
        project.settings.target_window.clone()
    };
    // Always reset confirmation to false on project switch when targeting a real OS window.
    let confirmed = mode == TargetMode::Virtual;
    let _ = state.runtime.configure_target(mode, title, confirmed);
    let model_trimmed = project.settings.assistant_model.trim();
    if SUPPORTED_MODELS.contains(&model_trimmed) {
        *state
            .selected_model
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = model_trimmed.to_string();
    }
}

pub fn build_snapshot(runtime: &RunnerRuntime) -> RuntimeSnapshot {
    let auth_state = runtime.authority.state();
    let tripped = runtime.breaker.is_tripped();
    let target = runtime.target_snapshot();
    let recent_events = runtime.recent_event_list();
    let total_dispatched = runtime.total_dispatched.load(Ordering::Acquire);
    RuntimeSnapshot {
        authority_state: authority_label(auth_state).into(),
        active: auth_state == AuthorityState::Armed && !tripped,
        waiting_for_focus: runtime
            .waiting_for_focus
            .load(std::sync::atomic::Ordering::Acquire),
        status_detail: runtime.status_detail(),
        breaker_tripped: tripped,
        breaker_reason: runtime.breaker.reason(),
        dispatched_count: total_dispatched,
        target_mode: target.mode,
        target_window: target.title,
        target_confirmed: target.confirmed,
        recent_events,
        auto_pause_on_human_input: runtime.auto_pause_on_human_input(),
        state_seq: crate::hub_contract::next_hub_state_seq(),
    }
}

#[tauri::command]
pub fn list_projects(state: State<'_, AppState>) -> Result<Vec<Project>, String> {
    let ps = store(&state);
    let active = ps.ensure_default().map_err(|e| e.to_string())?;
    apply_project_to_runtime(&state, &active);
    ps.list_projects().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_active_project(state: State<'_, AppState>) -> Result<Project, String> {
    let active = store(&state).ensure_default().map_err(|e| e.to_string())?;
    apply_project_to_runtime(&state, &active);
    Ok(active)
}

#[tauri::command]
pub fn create_project(state: State<'_, AppState>, title: String) -> Result<Project, String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err("프로젝트 이름을 입력해 주세요.".into());
    }
    let ps = store(&state);
    let project = ps.create_project(trimmed).map_err(|e| e.to_string())?;
    ps.set_active(&project.meta.project_id)
        .map_err(|e| e.to_string())?;
    apply_project_to_runtime(&state, &project);
    Ok(project)
}

#[tauri::command]
pub fn set_active_project(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<Project, String> {
    let ps = store(&state);
    let project = ps.load_project(&project_id).map_err(|e| e.to_string())?;
    ps.set_active(&project_id).map_err(|e| e.to_string())?;
    apply_project_to_runtime(&state, &project);
    Ok(project)
}

#[tauri::command]
pub fn rename_project(
    state: State<'_, AppState>,
    project_id: String,
    title: String,
) -> Result<Project, String> {
    store(&state)
        .rename_project(&project_id, &title)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_project(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<Vec<Project>, String> {
    let ps = store(&state);
    let next_active = ps.delete_project(&project_id).map_err(|e| e.to_string())?;
    apply_project_to_runtime(&state, &next_active);
    ps.list_projects().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_project(
    state: State<'_, AppState>,
    project_id: String,
    title: Option<String>,
    rules: Option<Vec<InputRule>>,
    keymap_data: Option<crate::rules::KeymapConfig>,
    graph_data: Option<Value>,
    chat_history: Option<Vec<Value>>,
    settings: Option<ProjectSettings>,
) -> Result<Project, String> {
    let ps = store(&state);
    let mut project = ps.load_project(&project_id).map_err(|e| e.to_string())?;
    if let Some(new_title) = title {
        let trimmed = new_title.trim();
        if !trimmed.is_empty() {
            project.meta.title = trimmed.to_string();
        }
    }
    if let Some(new_keymap) = keymap_data {
        project.keymap_data = new_keymap;
    }
    if let Some(new_rules) = rules {
        project.keymap_data.input_rules = new_rules;
    }
    if let Some(new_graph) = graph_data {
        project.graph_data = new_graph;
    }
    if let Some(new_chat) = chat_history {
        project.chat_history = new_chat;
        project.compact_context_memory();
    }
    if let Some(new_settings) = settings {
        project.settings = new_settings;
    }
    ps.save_project(&project).map_err(|e| e.to_string())?;
    if ps.active_project_id().as_deref() == Some(project_id.as_str()) {
        state.runtime.update_keymap(project.keymap_data.clone());
    }
    Ok(project)
}

#[tauri::command]
pub fn export_project_json(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<String, String> {
    store(&state)
        .export_project_json(&project_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn import_project_json(
    state: State<'_, AppState>,
    raw_json: String,
) -> Result<Project, String> {
    let project = store(&state)
        .import_project_json(&raw_json)
        .map_err(|e| e.to_string())?;
    apply_project_to_runtime(&state, &project);
    Ok(project)
}

#[tauri::command]
pub fn save_project_rules(
    state: State<'_, AppState>,
    project_id: String,
    rules: Vec<InputRule>,
) -> Result<Project, String> {
    let ps = store(&state);
    let mut project = ps.load_project(&project_id).map_err(|e| e.to_string())?;
    project.keymap_data.input_rules = rules;
    project
        .keymap_data
        .normalize_and_validate_studio_lanes()
        .map_err(|e| e.to_string())?;
    ps.save_project(&project).map_err(|e| e.to_string())?;
    if ps.active_project_id().as_deref() == Some(project_id.as_str()) {
        state.runtime.update_keymap(project.keymap_data.clone());
    }
    Ok(project)
}

#[tauri::command]
pub fn save_project_chat(
    state: State<'_, AppState>,
    project_id: String,
    chat_history: Vec<Value>,
) -> Result<Project, String> {
    let ps = store(&state);
    let mut project = ps.load_project(&project_id).map_err(|e| e.to_string())?;
    project.chat_history = chat_history;
    project.compact_context_memory();
    ps.save_project(&project).map_err(|e| e.to_string())?;
    Ok(project)
}

#[tauri::command]
pub fn apply_assistant_proposal(
    state: State<'_, AppState>,
    project_id: String,
    proposal: AssistantProposal,
) -> Result<Project, String> {
    let ps = store(&state);
    let mut project = ps.load_project(&project_id).map_err(|e| e.to_string())?;
    project.keymap_data =
        apply_proposal_to_keymap(&project.keymap_data, &proposal).map_err(|e| e.to_string())?;
    ps.save_project(&project).map_err(|e| e.to_string())?;
    if ps.active_project_id().as_deref() == Some(project_id.as_str()) {
        state.runtime.update_keymap(project.keymap_data.clone());
    }
    Ok(project)
}

#[tauri::command]
pub fn enumerate_windows() -> Vec<WindowTarget> {
    enumerate_target_windows()
}

#[tauri::command]
pub fn configure_target(
    state: State<'_, AppState>,
    mode: TargetMode,
    title: String,
    confirmed: bool,
) -> Result<RuntimeSnapshot, String> {
    let sel = state
        .runtime
        .configure_target(mode.clone(), title.clone(), confirmed)?;
    // Persist target selection into active project's settings slot.
    let ps = store(&state);
    if let Ok(mut active) = ps.ensure_default() {
        active.settings.target_mode = if sel.mode == TargetMode::Windows {
            "windows".into()
        } else {
            "virtual".into()
        };
        active.settings.target_window = sel.title;
        let _ = ps.save_project(&active);
    }
    Ok(build_snapshot(&state.runtime))
}

#[tauri::command]
pub fn start_runner(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    let active = store(&state).ensure_default().map_err(|e| e.to_string())?;
    state.runtime.update_keymap(active.keymap_data);
    state.runtime.start()?;
    Ok(build_snapshot(&state.runtime))
}

#[tauri::command]
pub async fn pause_runner(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    let runtime = Arc::clone(&state.runtime);
    tauri::async_runtime::spawn_blocking(move || {
        runtime.pause();
        build_snapshot(&runtime)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn trigger_human_override(state: State<'_, AppState>) -> RuntimeSnapshot {
    state.runtime.authority.human_input(crate::runner::monotonic_secs());
    build_snapshot(&state.runtime)
}

#[tauri::command]
pub async fn evaluate_cadence_guard(
    state: State<'_, AppState>,
    telemetry: IntegrityTelemetry,
) -> Result<IntegrityReport, String> {
    let runtime = Arc::clone(&state.runtime);
    tauri::async_runtime::spawn_blocking(move || {
        let report = runtime.critic.analyze(&telemetry);
        if report.trip {
            runtime.breaker.trip(report.reasons.join(", "));
            runtime.authority.fail_closed();
        }
        report
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_runtime_snapshot(state: State<'_, AppState>) -> RuntimeSnapshot {
    state.runtime.authority.advance(crate::runner::monotonic_secs());
    build_snapshot(&state.runtime)
}

#[tauri::command]
pub async fn get_adapter_status(state: State<'_, AppState>) -> Result<Vec<AdapterStatusItem>, String> {
    let runtime = Arc::clone(&state.runtime);
    tauri::async_runtime::spawn_blocking(move || {
        let snap = build_snapshot(&runtime);
        let target = runtime.target_snapshot();
        let hooks_ok = runtime.hooks_installed();
        let vision_online = cached_vision_probe();
        let cadence_detail = if snap.breaker_tripped {
            format!("Tripped · {}", snap.breaker_reason)
        } else if snap.waiting_for_focus {
            format!("Focus Wait · {}", target.title)
        } else if snap.active {
            "Active · Fail-Closed".into()
        } else {
            "Automation Idle · Fail-Closed".into()
        };
    let controller_detail = if target.mode == TargetMode::Windows {
        if target.confirmed && snap.active {
            format!("Armed · {}", target.title)
        } else if target.confirmed {
            format!("Ready · {}", target.title)
        } else {
            format!("Unconfirmed · {}", target.title)
        }
    } else {
        format!(
            "Sandbox · {}",
            crate::platform_io::detect_platform_capabilities().recommended_backend
        )
    };
    let hid_status = runtime.hid_link_status();
    vec![
        AdapterStatusItem {
            id: "visual_observer".into(),
            label: "Visual Observer".into(),
            detail: if snap.waiting_for_focus {
                format!("Waiting focus: {}", target.title)
            } else if vision_online {
                "Connected · SCHALE Vision (8000)".into()
            } else {
                "Focus Only · Vision Offline".into()
            },
            connected: !snap.waiting_for_focus && vision_online,
        },
        AdapterStatusItem {
            id: "sensor_hook".into(),
            label: "Sensor Hook".into(),
            detail: if snap.authority_state == "human_takeover" {
                "Override · Human Active".into()
            } else if hooks_ok {
                "Connected · Win32 LL Hook".into()
            } else {
                "Inactive · Hook Not Installed".into()
            },
            connected: hooks_ok,
        },
        AdapterStatusItem {
            id: "controller_adapter".into(),
            label: "Controller Adapter".into(),
            detail: controller_detail,
            connected: target.mode == TargetMode::Virtual || target.confirmed,
        },
        AdapterStatusItem {
            id: "hardware_hid".into(),
            label: "USB HID Adapter".into(),
            detail: hid_status.detail,
            connected: hid_status.connected,
        },
        AdapterStatusItem {
            id: "cadence_monitor".into(),
            label: "Cadence Monitor".into(),
            detail: cadence_detail,
            connected: snap.active && !snap.breaker_tripped,
        },
    ]
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_hid_serial_ports() -> Vec<HidSerialPortItem> {
    #[cfg(feature = "hardware-hid")]
    {
        return crate::hid_bridge::available_usb_serial_ports()
            .into_iter()
            .map(|(port_name, vendor_id, product_id)| HidSerialPortItem {
                port_name,
                vendor_id,
                product_id,
            })
            .collect();
    }
    #[cfg(not(feature = "hardware-hid"))]
    Vec::new()
}

#[tauri::command]
pub fn connect_hid_adapter(
    state: State<'_, AppState>,
    port_name: String,
) -> Result<String, String> {
    #[cfg(all(target_os = "windows", feature = "hardware-hid"))]
    {
        let (selected_port, vendor_id, product_id) =
            crate::hid_bridge::available_usb_serial_ports()
                .into_iter()
                .find(|(name, _, _)| name == &port_name)
                .ok_or_else(|| format!("USB serial port is unavailable: {port_name}"))?;
        let transport = crate::hid_bridge::SerialPortTransport::open(&selected_port, 115_200)?;
        let adapter = Arc::new(crate::hid_bridge::SerialHidControllerAdapter::with_motor(
            transport,
            state.runtime.authority.clone(),
            state.runtime.breaker.clone(),
            Arc::clone(&state.runtime.motor),
        ));
        let devices = crate::raw_input_guard::enumerate_raw_input_devices()
            .map_err(|error| error.to_string())?;
        let guard = crate::raw_input_guard::RawInputGuard::for_usb_identity(
            &devices, vendor_id, product_id,
        )
        .map_err(|error| error.to_string())?;
        state.runtime.attach_hid_controller(adapter, guard)?;
        return Ok(format!(
            "Connected · {selected_port} · VID_{vendor_id:04X} PID_{product_id:04X}"
        ));
    }
    #[cfg(not(all(target_os = "windows", feature = "hardware-hid")))]
    {
        let _ = (state, port_name);
        Err("USB HID device attribution requires Windows Raw Input and hardware-hid support".into())
    }
}

#[tauri::command]
pub fn disconnect_hid_adapter(state: State<'_, AppState>) -> Result<(), String> {
    state.runtime.detach_hid_controller();
    Ok(())
}

#[tauri::command]
pub fn preview_input_queue(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<Vec<PlannedKeyEvent>, String> {
    let project = store(&state)
        .load_project(&project_id)
        .map_err(|e| e.to_string())?;
    let mut keys: Vec<String> = project
        .keymap_data
        .input_rules
        .iter()
        .flat_map(|r| r.keys.iter().cloned())
        .collect();
    for b_rule in &project.keymap_data.behavior_rules {
        for effect in &b_rule.effects {
            match effect {
                crate::rules::BehaviorEffect::DispatchKeys { keys: eff_keys }
                | crate::rules::BehaviorEffect::DispatchRandomKey { keys: eff_keys } => {
                    keys.extend(eff_keys.iter().cloned());
                }
                _ => {}
            }
        }
    }
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let mut motor = state
        .runtime
        .motor
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    Ok(motor.build_dispatch_queue(&keys, 5))
}

#[tauri::command]
pub fn record_habit_calibration(
    state: State<'_, AppState>,
    samples: Vec<KeystrokeSample>,
) -> Result<HabitCalibration, String> {
    let calibration = HabitCalibration::fit(&samples)?;
    let mut motor = state
        .runtime
        .motor
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    motor.update_calibration(calibration.clone());
    Ok(calibration)
}

#[tauri::command]
pub fn preview_mouse_trajectory(
    state: State<'_, AppState>,
    target_dx: i32,
    target_dy: i32,
    duration_ms: u32,
) -> Vec<PointerStep> {
    let mut motor = state
        .runtime
        .motor
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    motor.generate_mouse_trajectory(target_dx, target_dy, duration_ms)
}

#[tauri::command]
pub async fn propose_rules_from_chat(
    state: State<'_, AppState>,
    project_id: String,
    prompt: String,
    model: Option<String>,
) -> Result<AssistantProposal, String> {
    let workspace = state.workspace.clone();
    let selected_model = model.unwrap_or_else(|| {
        state
            .selected_model
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    });
    tauri::async_runtime::spawn_blocking(move || {
        let mut project = ProjectStore::new(&workspace)
            .load_project(&project_id)
            .map_err(|e| e.to_string())?;
        project.compact_context_memory();
        let history: Vec<(String, String)> = project
            .chat_history
            .iter()
            .filter_map(|item| {
                let role = item.get("role")?.as_str()?.to_string();
                let mut text = item
                    .get("text")
                    .or_else(|| item.get("content"))?
                    .as_str()?
                    .to_string();
                if let Some(resolved) = item
                    .get("proposal")
                    .and_then(|p| p.get("resolved"))
                    .and_then(Value::as_str)
                {
                    let tag = match resolved {
                        "applied" => " [제안 상태: 적용됨]",
                        "cancelled" => " [제안 상태: 취소됨]",
                        _ => "",
                    };
                    text.push_str(tag);
                }
                Some((role, text))
            })
            .collect();
        propose_rules_with_context(
            &prompt,
            &project.keymap_data,
            Some(&selected_model),
            Some(&workspace),
            &history,
            Some(&project.context_memory),
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn set_assistant_api_key(
    state: State<'_, AppState>,
    api_key: String,
) -> Result<AssistantStatus, String> {
    save_api_key_with_workspace(&api_key, Some(&state.workspace)).map_err(|e| e.to_string())?;
    Ok(get_assistant_status(state))
}

#[tauri::command]
pub fn has_assistant_api_key(state: State<'_, AppState>) -> bool {
    load_api_key_with_workspace(Some(&state.workspace)).is_some()
}

#[tauri::command]
pub fn get_assistant_status(state: State<'_, AppState>) -> AssistantStatus {
    let key_info = load_api_key_with_workspace(Some(&state.workspace));
    AssistantStatus {
        has_api_key: key_info.is_some(),
        key_source: key_info
            .map(|(_, s)| s.to_string())
            .unwrap_or_else(|| "none".into()),
        selected_model: state
            .selected_model
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone(),
        available_models: SUPPORTED_MODELS.iter().map(|s| (*s).to_string()).collect(),
    }
}

#[tauri::command]
pub fn set_assistant_model(
    state: State<'_, AppState>,
    model: String,
) -> Result<AssistantStatus, String> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return Err("모델 이름을 선택해 주세요.".into());
    }
    if !SUPPORTED_MODELS.contains(&trimmed) {
        return Err(format!("지원하지 않는 모델입니다: {trimmed}"));
    }
    *state
        .selected_model
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = trimmed.to_string();
    let ps = store(&state);
    if let Ok(mut active) = ps.ensure_default() {
        active.settings.assistant_model = trimmed.to_string();
        let _ = ps.save_project(&active);
    }
    Ok(get_assistant_status(state))
}

#[tauri::command]
pub fn get_platform_capabilities() -> crate::platform_io::PlatformCapabilities {
    crate::platform_io::detect_platform_capabilities()
}


#[tauri::command]
pub fn get_profiler_status(state: State<'_, AppState>) -> HabitProfilerStatus {
    state.profiler.status()
}

#[tauri::command]
pub fn set_profiler_enabled(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> HabitProfilerStatus {
    use tauri::Emitter;
    let res = state.profiler.set_enabled(enabled);
    let _ = app.emit("collector://state", state.profiler.collector_status_response());
    res
}

#[tauri::command]
pub fn set_telemetry_logging_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> HabitProfilerStatus {
    state.profiler.set_logging_enabled(enabled)
}

#[tauri::command]
pub fn ingest_habit_key_sample(
    state: State<'_, AppState>,
    mut sample: KeystrokeSample,
) -> HabitProfilerStatus {
    let Ok(canonical_key) = crate::rules::normalize_key_name(&sample.key) else {
        return state.profiler.status();
    };
    sample.key = canonical_key;
    sample.prev_key = sample
        .prev_key
        .as_deref()
        .and_then(|pk| crate::rules::normalize_key_name(pk).ok());
    if state.runtime.authority.state() != AuthorityState::Armed {
        if let Some(cal) = state.profiler.ingest_key_sample(sample) {
            let mut motor = state
                .runtime
                .motor
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            motor.update_calibration(cal);
        }
    }
    state.profiler.status()
}

#[tauri::command]
pub fn ingest_habit_mouse_sample(
    state: State<'_, AppState>,
    sample: MouseTrajectorySample,
) -> HabitProfilerStatus {
    if state.runtime.authority.state() != AuthorityState::Armed {
        if let Some(cal) = state.profiler.ingest_mouse_sample(sample) {
            let mut motor = state
                .runtime
                .motor
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            motor.update_calibration(cal);
        }
    }
    state.profiler.status()
}

#[tauri::command]
pub fn reset_habit_profiler(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> HabitProfilerStatus {
    use tauri::Emitter;
    let res = state.profiler.reset_collection();
    let _ = app.emit("collector://state", state.profiler.collector_status_response());
    res
}

#[tauri::command]
pub fn get_cadence_series(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> CadenceSeriesSnapshot {
    state.profiler.cadence_series(limit.unwrap_or(120))
}

#[tauri::command]
pub fn set_auto_pause_on_human_input(
    state: State<'_, AppState>,
    enabled: bool,
) -> RuntimeSnapshot {
    state.runtime.set_auto_pause_on_human_input(enabled);
    build_snapshot(&state.runtime)
}

#[tauri::command]
pub fn minimize_to_tray(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    if let Some(win) = app.get_webview_window("main") {
        win.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}


fn cached_vision_probe() -> bool {
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    static CACHE: OnceLock<Mutex<(Instant, bool)>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        Mutex::new((
            Instant::now()
                .checked_sub(Duration::from_secs(60))
                .unwrap_or_else(Instant::now),
            false,
        ))
    });
    if let Ok(mut guard) = cache.lock() {
        if guard.0.elapsed() < Duration::from_secs(5) {
            return guard.1;
        }
        let online = crate::vision_adapter::HttpWatcherGateAdapter::probe_localhost_online(
            Duration::from_millis(80),
        );
        *guard = (Instant::now(), online);
        return online;
    }
    false
}

#[allow(dead_code)]
fn _default_model_check() -> &'static str {
    DEFAULT_MODEL
}


#[tauri::command]
pub fn collector_start(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> crate::hub_contract::CollectorStatusResponse {
    use tauri::Emitter;
    state.profiler.set_enabled(true);
    let status = state.profiler.collector_status_response();
    let _ = app.emit("collector://state", &status);
    status
}

#[tauri::command]
pub fn collector_pause(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> crate::hub_contract::CollectorStatusResponse {
    use tauri::Emitter;
    state.profiler.set_enabled(false);
    let status = state.profiler.collector_status_response();
    let _ = app.emit("collector://state", &status);
    status
}

#[tauri::command]
pub fn collector_status(state: State<'_, AppState>) -> crate::hub_contract::CollectorStatusResponse {
    state.profiler.collector_status_response()
}

#[tauri::command]
pub fn hub_health(state: State<'_, AppState>) -> crate::hub_contract::HubHealthResponse {
    let snap = build_snapshot(&state.runtime);
    let collector = state.profiler.collector_status_response();
    let motor_stats = state.runtime.motor_policy_stats();
    crate::hub_contract::HubHealthResponse {
        version: "3.4.0".to_string(),
        runner_armed: snap.active,
        collector_enabled: collector.enabled,
        motor_stats,
        state_seq: crate::hub_contract::next_hub_state_seq(),
        modules: vec![
            crate::hub_contract::HubModuleSummary {
                name: "hub".into(),
                status: "healthy".into(),
                independent_lifecycle: true,
            },
            crate::hub_contract::HubModuleSummary {
                name: "collector".into(),
                status: if collector.enabled { "collecting".into() } else { "paused".into() },
                independent_lifecycle: true,
            },
            crate::hub_contract::HubModuleSummary {
                name: "runner".into(),
                status: if snap.active { "armed".into() } else { "disarmed".into() },
                independent_lifecycle: true,
            },
            crate::hub_contract::HubModuleSummary {
                name: "motor".into(),
                status: "ready".into(),
                independent_lifecycle: true,
            },
            crate::hub_contract::HubModuleSummary {
                name: "calibration".into(),
                status: "ready".into(),
                independent_lifecycle: true,
            },
        ],
    }
}

/// Phase 22 (RT-07): OpenAPI 3.1 parity command (`/v1/motor/policy`).
#[tauri::command]
pub fn get_motor_policy_stats(
    state: State<'_, AppState>,
) -> crate::motor_onnx::PolicyObservabilityStats {
    state.runtime.motor_policy_stats()
}

/// Phase 22 (RT-07): OpenAPI 3.1 parity command (`/v1/calibration/promote`).
#[tauri::command]
pub async fn promote_calibration_artifact(
    state: State<'_, AppState>,
    artifact_path: String,
    manifest_json: String,
) -> Result<crate::motor_onnx::PolicyObservabilityStats, String> {
    let runtime = Arc::clone(&state.runtime);
    let workspace = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (bytes, manifest) =
            validate_and_read_calibration_artifact(&artifact_path, &manifest_json)?;
        let target_dir = workspace.join(".adaptive-runner").join("models");
        let (had_bin, had_manifest) =
            persist_calibration_pair_atomic(&target_dir, &bytes, &manifest_json)?;
        let load_res = {
            let mut m = runtime.motor.lock().unwrap_or_else(|e| e.into_inner());
            m.load_neural_artifact(&bytes, manifest)
        };
        if let Err(e) = load_res {
            restore_or_cleanup_calibration_pair(&target_dir, had_bin, had_manifest);
            return Err(e);
        }
        Ok(runtime.motor_policy_stats())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Native zero-Python self-calibration result returned to the Hub UI.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct NativeCalibrationReport {
    pub artifact_sha256: String,
    pub artifact_bytes: usize,
    pub human_samples_used: usize,
    pub rejected_synthetic: usize,
    pub lora_merged: bool,
    pub w2_fit_ms: f64,
    pub policy_stats: crate::motor_onnx::PolicyObservabilityStats,
}

/// Zero-Python one-click native self-calibration & hot-promotion (`/v1/calibration/run`).
#[tauri::command]
pub async fn run_native_calibration(
    state: State<'_, AppState>,
) -> Result<NativeCalibrationReport, String> {
    let runtime = Arc::clone(&state.runtime);
    let workspace = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let telemetry_dir = workspace.join(".adaptive-runner").join("telemetry");
        let arlog_path = std::fs::read_dir(&telemetry_dir)
            .ok()
            .and_then(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("arlog"))
                    .max_by_key(|p| {
                        std::fs::metadata(p)
                            .and_then(|m| m.modified())
                            .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
                    })
            });

        let parsed_samples = arlog_path
            .as_ref()
            .and_then(|p| crate::self_calibrate::parse_arlog_human_samples(p).ok());
        let (human_samples_used, rejected_synthetic) = match &parsed_samples {
            Some(s) => (s.log_holds.len(), s.rejected_synthetic),
            None => (0, 0),
        };

        let target_dir = workspace.join(".adaptive-runner").join("models");
        let staging_dir = target_dir.join(".staging");
        let cfg = crate::self_calibrate::SelfCalibrationConfig {
            out_dir: staging_dir.clone(),
            arlog_path,
            seed: 2026,
            min_samples_override: None,
        };
        let core_manifest = crate::self_calibrate::run_native_self_calibration(&cfg)
            .map_err(|e| format!("native self-calibration failed: {e}"))?;
        let _ = std::fs::remove_dir_all(&staging_dir);

        // Produce exact GruMixLogNormWeights binary (ARMT magic, 74,616 fp32 params) adapted to human posterior
        let mut weights = crate::motor_onnx::GruMixLogNormWeights::initialized_prior(2026);
        if let Some(samples) = &parsed_samples {
            if !samples.log_holds.is_empty() {
                let post = crate::self_calibrate::compute_keystroke_posterior(
                    &samples.log_holds,
                    &samples.log_dds,
                );
                weights.adapt_timing_head_from_posterior(
                    post.mu_h as f32,
                    post.mu_dd as f32,
                    post.sd_h as f32,
                    post.sd_dd as f32,
                );
            }
        }
        let bytes = weights.to_bytes();
        let actual_sha = crate::self_calibrate::sha256_hex(&bytes);
        let mut film = [0.0_f32; crate::motor_onnx::MTPP_FILM_DIM];
        for (i, v) in core_manifest.user_film_embedding.iter().take(film.len()).enumerate() {
            film[i] = *v as f32;
        }
        let neural_manifest = crate::motor_onnx::NeuralPolicyManifest {
            architecture: core_manifest.architecture.clone(),
            param_count: weights.param_count(),
            precision: "fp32".into(),
            artifact_sha256: actual_sha.clone(),
            min_samples_required: core_manifest.min_samples_required as u64,
            user_film_embedding: film,
            lora_merged: core_manifest.lora_merged,
        };

        let manifest_json = serde_json::to_string_pretty(&neural_manifest)
            .map_err(|e| format!("failed to serialize neural manifest: {e}"))?;
        let (had_bin, had_manifest) =
            persist_calibration_pair_atomic(&target_dir, &bytes, &manifest_json)?;
        let load_res = {
            let mut m = runtime.motor.lock().unwrap_or_else(|e| e.into_inner());
            m.load_neural_artifact(&bytes, neural_manifest.clone())
        };
        if let Err(e) = load_res {
            restore_or_cleanup_calibration_pair(&target_dir, had_bin, had_manifest);
            return Err(e);
        }

        Ok(NativeCalibrationReport {
            artifact_sha256: actual_sha,
            artifact_bytes: bytes.len(),
            human_samples_used,
            rejected_synthetic,
            lora_merged: core_manifest.lora_merged,
            w2_fit_ms: core_manifest.pointer_closed_loop_params.w2_fit_ms,
            policy_stats: runtime.motor_policy_stats(),
        })
    })
    .await
    .map_err(|e| format!("native calibration worker panicked: {e}"))?
}

/// One-click atomic rollback to `.prev` verified calibration artifact (`/v1/calibration/rollback`).
#[tauri::command]
pub async fn rollback_calibration_artifact(
    state: State<'_, AppState>,
) -> Result<crate::motor_onnx::PolicyObservabilityStats, String> {
    let runtime = Arc::clone(&state.runtime);
    let workspace = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let model_dir = workspace.join(".adaptive-runner").join("models");
        let (bytes, manifest, prev_live_bin, prev_live_manifest) =
            rollback_calibration_pair_with_snapshot(&model_dir)?;

        let load_res = {
            let mut m = runtime.motor.lock().unwrap_or_else(|e| e.into_inner());
            m.load_neural_artifact(&bytes, manifest)
        };
        if let Err(e) = load_res {
            restore_live_snapshot(&model_dir, prev_live_bin.as_deref(), prev_live_manifest.as_deref());
            return Err(e);
        }
        Ok(runtime.motor_policy_stats())
    })
    .await
    .map_err(|e| format!("rollback worker panicked: {e}"))?
}

/// Evaluates natural-log (`ln`) PSI cadence drift across recorded `.arlog` human telemetry (`/v1/calibration/drift`).
#[tauri::command]
pub async fn check_calibration_drift(
    state: State<'_, AppState>,
) -> Result<crate::drift::DriftReport, String> {
    let workspace = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let telemetry_dir = workspace.join(".adaptive-runner").join("telemetry");
        let arlog_path = std::fs::read_dir(&telemetry_dir)
            .ok()
            .and_then(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("arlog"))
                    .max_by_key(|p| {
                        std::fs::metadata(p)
                            .and_then(|m| m.modified())
                            .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
                    })
            });
        let Some(path) = arlog_path else {
            return Ok(crate::drift::compute_timing_psi_ln(&[], &[]));
        };
        let samples = crate::self_calibrate::parse_arlog_human_samples(&path)
            .map_err(|e| format!("failed to parse .arlog for drift check: {e}"))?;
        let holds_ms: Vec<f64> = samples
            .log_holds
            .iter()
            .map(|lh| lh.exp() * 1000.0)
            .collect();
        let mid = holds_ms.len() / 2;
        Ok(crate::drift::compute_timing_psi_ln(&holds_ms[..mid], &holds_ms[mid..]))
    })
    .await
    .map_err(|e| format!("drift check worker panicked: {e}"))?
}

const MAX_CALIBRATION_ARTIFACT_BYTES: u64 = 16 * 1024 * 1024;

fn append_prev_path(path: &std::path::Path) -> std::path::PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".prev");
    std::path::PathBuf::from(os)
}

fn read_bounded_file(path: &std::path::Path, max_bytes: u64, label: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let file = std::fs::File::open(path)
        .map_err(|e| format!("failed to open {label}: {e}"))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("failed to stat {label}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{label} must reference a regular file (Fail-Closed)"));
    }
    if meta.len() > max_bytes {
        return Err(format!("{label} exceeds 16 MiB safety limit (Fail-Closed)"));
    }
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(max_bytes as usize));
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed to read {label}: {e}"))?;
    if (bytes.len() as u64) > max_bytes {
        return Err(format!("{label} exceeds 16 MiB safety limit (Fail-Closed)"));
    }
    Ok(bytes)
}

fn write_secure_with_prev(target: &std::path::Path, data: &[u8], label: &str) -> Result<(), String> {
    if target.exists() {
        let existing = read_bounded_file(target, MAX_CALIBRATION_ARTIFACT_BYTES, label)?;
        let prev = append_prev_path(target);
        crate::security_io::write_secure_atomic(&prev, &existing)
            .map_err(|e| format!("failed to back up {label} to .prev: {e}"))?;
    }
    crate::security_io::write_secure_atomic(target, data)
        .map_err(|e| format!("failed to persist {label}: {e}"))
}

pub(crate) fn restore_or_cleanup_calibration_pair(
    model_dir: &std::path::Path,
    had_existing_bin: bool,
    had_existing_manifest: bool,
) {
    let target_bin = model_dir.join("mtpp_v3_fp32.armtpp");
    let target_manifest = model_dir.join("manifest.json");
    if had_existing_bin {
        let prev_bin = append_prev_path(&target_bin);
        if let Ok(prev_bytes) = read_bounded_file(&prev_bin, MAX_CALIBRATION_ARTIFACT_BYTES, ".prev artifact") {
            let _ = crate::security_io::write_secure_atomic(&target_bin, &prev_bytes);
        }
    } else {
        let _ = std::fs::remove_file(&target_bin);
    }
    if had_existing_manifest {
        let prev_manifest = append_prev_path(&target_manifest);
        if let Ok(prev_bytes) = read_bounded_file(&prev_manifest, MAX_CALIBRATION_ARTIFACT_BYTES, ".prev manifest") {
            let _ = crate::security_io::write_secure_atomic(&target_manifest, &prev_bytes);
        }
    } else {
        let _ = std::fs::remove_file(&target_manifest);
    }
}

fn restore_live_snapshot(
    model_dir: &std::path::Path,
    live_bin: Option<&[u8]>,
    live_manifest: Option<&[u8]>,
) {
    let model_bin = model_dir.join("mtpp_v3_fp32.armtpp");
    let model_manifest = model_dir.join("manifest.json");
    match live_bin {
        Some(bytes) => {
            let _ = crate::security_io::write_secure_atomic(&model_bin, bytes);
        }
        None => {
            let _ = std::fs::remove_file(&model_bin);
        }
    }
    match live_manifest {
        Some(bytes) => {
            let _ = crate::security_io::write_secure_atomic(&model_manifest, bytes);
        }
        None => {
            let _ = std::fs::remove_file(&model_manifest);
        }
    }
}

pub(crate) fn validate_and_read_calibration_artifact(
    artifact_path: &str,
    manifest_json: &str,
) -> Result<(Vec<u8>, crate::motor_onnx::NeuralPolicyManifest), String> {
    let src = std::path::PathBuf::from(artifact_path.trim());
    if src.extension().and_then(|s| s.to_str()) != Some("armtpp") {
        return Err("artifact_path must have .armtpp extension (Fail-Closed)".into());
    }
    let canonical = std::fs::canonicalize(&src)
        .map_err(|e| format!("failed to resolve artifact path: {e}"))?;
    if canonical.extension().and_then(|s| s.to_str()) != Some("armtpp") {
        return Err("canonical artifact_path must have .armtpp extension (Fail-Closed)".into());
    }
    let bytes = read_bounded_file(&canonical, MAX_CALIBRATION_ARTIFACT_BYTES, "artifact")?;
    let manifest: crate::motor_onnx::NeuralPolicyManifest =
        serde_json::from_str(manifest_json)
            .map_err(|e| format!("invalid neural policy manifest JSON: {e}"))?;
    let declared_sha = manifest.artifact_sha256.trim().to_ascii_lowercase();
    if declared_sha.is_empty() {
        return Err("artifact_sha256 must be non-empty (Fail-Closed)".into());
    }
    let actual_sha = crate::self_calibrate::sha256_hex(&bytes);
    if actual_sha != declared_sha {
        return Err(format!(
            "artifact SHA-256 mismatch (Fail-Closed): expected {declared_sha}, got {actual_sha}"
        ));
    }
    crate::motor_onnx::GruMixLogNormWeights::from_bytes(&bytes)
        .map_err(|e| format!("artifact weights invalid (Fail-Closed): {e}"))?;
    Ok((bytes, manifest))
}

pub(crate) fn persist_calibration_pair_atomic(
    model_dir: &std::path::Path,
    bytes: &[u8],
    manifest_json: &str,
) -> Result<(bool, bool), String> {
    let target_bin = model_dir.join("mtpp_v3_fp32.armtpp");
    let target_manifest = model_dir.join("manifest.json");
    let had_existing_bin = target_bin.exists();
    let had_existing_manifest = target_manifest.exists();
    write_secure_with_prev(&target_bin, bytes, "artifact")?;
    if let Err(e) = write_secure_with_prev(&target_manifest, manifest_json.as_bytes(), "manifest") {
        if had_existing_bin {
            let prev_bin = append_prev_path(&target_bin);
            if let Ok(prev_bytes) = read_bounded_file(&prev_bin, MAX_CALIBRATION_ARTIFACT_BYTES, ".prev artifact") {
                let _ = crate::security_io::write_secure_atomic(&target_bin, &prev_bytes);
            }
        } else {
            let _ = std::fs::remove_file(&target_bin);
        }
        return Err(e);
    }
    Ok((had_existing_bin, had_existing_manifest))
}

pub(crate) fn rollback_calibration_pair_with_snapshot(
    model_dir: &std::path::Path,
) -> Result<
    (
        Vec<u8>,
        crate::motor_onnx::NeuralPolicyManifest,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
    ),
    String,
> {
    let model_bin = model_dir.join("mtpp_v3_fp32.armtpp");
    let model_manifest = model_dir.join("manifest.json");
    let prev_bin = append_prev_path(&model_bin);
    let prev_manifest = append_prev_path(&model_manifest);

    if !prev_bin.exists() || !prev_manifest.exists() {
        return Err("no previous calibration backup (.prev) available to restore".into());
    }

    let bytes = read_bounded_file(&prev_bin, MAX_CALIBRATION_ARTIFACT_BYTES, ".prev artifact")?;
    let m_bytes =
        read_bounded_file(&prev_manifest, MAX_CALIBRATION_ARTIFACT_BYTES, ".prev manifest")?;
    let m_str = String::from_utf8(m_bytes.clone())
        .map_err(|e| format!(".prev manifest UTF-8 invalid: {e}"))?;
    let manifest: crate::motor_onnx::NeuralPolicyManifest = serde_json::from_str(&m_str)
        .map_err(|e| format!(".prev manifest JSON invalid: {e}"))?;

    let expected = manifest.artifact_sha256.trim().to_ascii_lowercase();
    let actual = crate::self_calibrate::sha256_hex(&bytes);
    if expected.is_empty() || actual != expected {
        return Err(".prev artifact failed SHA-256 verification (Fail-Closed)".into());
    }
    crate::motor_onnx::GruMixLogNormWeights::from_bytes(&bytes)
        .map_err(|e| format!(".prev artifact weights invalid (Fail-Closed): {e}"))?;

    let live_bin = read_bounded_file(&model_bin, MAX_CALIBRATION_ARTIFACT_BYTES, "live artifact").ok();
    let live_manifest =
        read_bounded_file(&model_manifest, MAX_CALIBRATION_ARTIFACT_BYTES, "live manifest").ok();

    crate::security_io::write_secure_atomic(&model_bin, &bytes)
        .map_err(|e| format!("failed to roll back artifact binary: {e}"))?;
    if let Err(e) = crate::security_io::write_secure_atomic(&model_manifest, &m_bytes) {
        match live_bin.as_deref() {
            Some(prev_live) => {
                let _ = crate::security_io::write_secure_atomic(&model_bin, prev_live);
            }
            None => {
                let _ = std::fs::remove_file(&model_bin);
            }
        }
        return Err(format!("failed to roll back manifest: {e}"));
    }
    Ok((bytes, manifest, live_bin, live_manifest))
}

pub(crate) fn rollback_calibration_pair_fail_closed(
    model_dir: &std::path::Path,
) -> Result<(Vec<u8>, crate::motor_onnx::NeuralPolicyManifest), String> {
    let (bytes, manifest, _, _) = rollback_calibration_pair_with_snapshot(model_dir)?;
    Ok((bytes, manifest))
}

#[cfg(test)]
mod v34_hardening_tests {
    use super::*;

    fn make_valid_armt_blob(val: f32) -> Vec<u8> {
        let param_count: u32 = 74_616;
        let mut buf = Vec::with_capacity(12 + (param_count as usize) * 4);
        buf.extend_from_slice(b"ARMT");
        buf.extend_from_slice(&(1u32).to_le_bytes());
        buf.extend_from_slice(&param_count.to_le_bytes());
        for _ in 0..param_count {
            buf.extend_from_slice(&val.to_le_bytes());
        }
        buf
    }

    fn make_manifest_json(sha: &str) -> String {
        serde_json::json!({
            "architecture": "gru_mixlognorm_h64_l2_k8",
            "param_count": 74616,
            "precision": "fp32",
            "artifact_sha256": sha,
            "min_samples_required": 50,
            "user_film_embedding": vec![0.0_f32; 16],
            "lora_merged": false
        })
        .to_string()
    }

    #[test]
    fn reject_non_armtpp_extension_fail_closed() {
        let dir = std::env::temp_dir().join(format!("wirg_ext_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let bad = dir.join("model.bin");
        std::fs::write(&bad, b"ARMT").unwrap();
        let err = validate_and_read_calibration_artifact(bad.to_str().unwrap(), "{}").unwrap_err();
        assert!(err.contains(".armtpp"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reject_oversized_artifact_fail_closed() {
        let dir = std::env::temp_dir().join(format!("wirg_size_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let big = dir.join("oversized.armtpp");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(MAX_CALIBRATION_ARTIFACT_BYTES + 1).unwrap();
        let err = validate_and_read_calibration_artifact(big.to_str().unwrap(), "{}").unwrap_err();
        assert!(err.contains("16 MiB"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uppercase_sha256_accepted_by_validator_and_motor_engine() {
        let dir = std::env::temp_dir().join(format!("wirg_upper_sha_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let blob = make_valid_armt_blob(0.01);
        let upper_sha = crate::self_calibrate::sha256_hex(&blob).to_ascii_uppercase();
        let man_json = make_manifest_json(&upper_sha);
        let src = dir.join("upper.armtpp");
        std::fs::write(&src, &blob).unwrap();

        let (bytes, manifest) =
            validate_and_read_calibration_artifact(src.to_str().unwrap(), &man_json).unwrap();
        let mut engine = crate::motor::HumanMotorEngine::new(HabitCalibration::default(), 42);
        engine.load_neural_artifact(&bytes, manifest).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_time_promotion_cleanup_removes_files_without_prev() {
        let dir = std::env::temp_dir().join(format!("wirg_first_promo_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let blob = make_valid_armt_blob(0.01);
        let sha = crate::self_calibrate::sha256_hex(&blob);
        let man = make_manifest_json(&sha);
        let (had_bin, had_man) = persist_calibration_pair_atomic(&dir, &blob, &man).unwrap();
        assert!(!had_bin && !had_man);
        assert!(dir.join("mtpp_v3_fp32.armtpp").exists());
        assert!(dir.join("manifest.json").exists());

        restore_or_cleanup_calibration_pair(&dir, had_bin, had_man);
        assert!(!dir.join("mtpp_v3_fp32.armtpp").exists());
        assert!(!dir.join("manifest.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_partial_failure_compensates_binary_no_split_brain() {
        let dir = std::env::temp_dir().join(format!("wirg_rb_split_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let v1_blob = make_valid_armt_blob(0.01);
        let v1_sha = crate::self_calibrate::sha256_hex(&v1_blob);
        let v1_man = make_manifest_json(&v1_sha);
        persist_calibration_pair_atomic(&dir, &v1_blob, &v1_man).unwrap();

        let v2_blob = make_valid_armt_blob(0.02);
        let v2_sha = crate::self_calibrate::sha256_hex(&v2_blob);
        let v2_man = make_manifest_json(&v2_sha);
        persist_calibration_pair_atomic(&dir, &v2_blob, &v2_man).unwrap();

        // Force step 2 (manifest rollback) to fail by replacing manifest.json with a directory
        std::fs::remove_file(dir.join("manifest.json")).unwrap();
        std::fs::create_dir(dir.join("manifest.json")).unwrap();

        let err = rollback_calibration_pair_fail_closed(&dir).unwrap_err();
        assert!(err.contains("failed to roll back manifest"));

        // Verify model binary was compensated back to v2_blob (no split-brain)
        assert_eq!(std::fs::read(dir.join("mtpp_v3_fp32.armtpp")).unwrap(), v2_blob);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_corrupted_prev_preserves_live_files_fail_closed() {
        let dir = std::env::temp_dir().join(format!("wirg_rb_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let live_blob = make_valid_armt_blob(0.01);
        let live_sha = crate::self_calibrate::sha256_hex(&live_blob);
        let live_man = make_manifest_json(&live_sha);
        persist_calibration_pair_atomic(&dir, &live_blob, &live_man).unwrap();

        // Write a corrupted .prev pair (SHA mismatch)
        std::fs::write(dir.join("mtpp_v3_fp32.armtpp.prev"), b"corrupted").unwrap();
        std::fs::write(dir.join("manifest.json.prev"), &live_man).unwrap();

        let err = rollback_calibration_pair_fail_closed(&dir).unwrap_err();
        assert!(err.contains("SHA-256"));

        // Verify live files were NOT touched or overwritten
        assert_eq!(std::fs::read(dir.join("mtpp_v3_fp32.armtpp")).unwrap(), live_blob);
        assert_eq!(std::fs::read_to_string(dir.join("manifest.json")).unwrap(), live_man);

        // Now promote a second valid artifact and verify clean rollback to live_blob
        let next_blob = make_valid_armt_blob(0.02);
        let next_sha = crate::self_calibrate::sha256_hex(&next_blob);
        let next_man = make_manifest_json(&next_sha);
        let next_src = dir.join("candidate.armtpp");
        std::fs::write(&next_src, &next_blob).unwrap();
        let (validated, _) =
            validate_and_read_calibration_artifact(next_src.to_str().unwrap(), &next_man).unwrap();
        persist_calibration_pair_atomic(&dir, &validated, &next_man).unwrap();

        let (restored, restored_man) = rollback_calibration_pair_fail_closed(&dir).unwrap();
        assert_eq!(restored, live_blob);
        assert_eq!(restored_man.artifact_sha256, live_sha);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
