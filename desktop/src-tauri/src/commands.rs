//! Typed Tauri v2 IPC commands exposed to the Modern Black React frontend.

use crate::authority::AuthorityState;
use crate::integrity::{IntegrityReport, IntegrityTelemetry};
use crate::llm::{
    load_api_key_with_workspace, propose_rules_with_options, save_api_key, AssistantProposal,
    AssistantStatus, DEFAULT_MODEL, SUPPORTED_MODELS,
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
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::State;

pub struct AppState {
    pub workspace: PathBuf,
    pub runtime: Arc<RunnerRuntime>,
    pub selected_model: Mutex<String>,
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
}

fn store(state: &State<'_, AppState>) -> ProjectStore {
    ProjectStore::new(&state.workspace)
}

fn now_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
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
    if !project.settings.assistant_model.trim().is_empty() {
        *state
            .selected_model
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = project.settings.assistant_model.clone();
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
    if let Some(new_chat) = chat_history {
        project.chat_history = new_chat;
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
    ps.save_project(&project).map_err(|e| e.to_string())?;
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
pub fn pause_runner(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    state.runtime.pause();
    Ok(build_snapshot(&state.runtime))
}

#[tauri::command]
pub fn trigger_human_override(state: State<'_, AppState>) -> RuntimeSnapshot {
    state.runtime.authority.human_input(now_seconds());
    build_snapshot(&state.runtime)
}

#[tauri::command]
pub fn evaluate_cadence_guard(
    state: State<'_, AppState>,
    telemetry: IntegrityTelemetry,
) -> IntegrityReport {
    let report = state.runtime.critic.analyze(&telemetry);
    if report.trip {
        state.runtime.breaker.trip(report.reasons.join(", "));
        state.runtime.authority.fail_closed();
    }
    report
}

#[tauri::command]
pub fn get_runtime_snapshot(state: State<'_, AppState>) -> RuntimeSnapshot {
    state.runtime.authority.advance(now_seconds());
    build_snapshot(&state.runtime)
}

#[tauri::command]
pub fn get_adapter_status(state: State<'_, AppState>) -> Vec<AdapterStatusItem> {
    let snap = build_snapshot(&state.runtime);
    let target = state.runtime.target_snapshot();
    let hooks_ok = state.runtime.hooks_installed();
    let vision_online = crate::vision_adapter::HttpWatcherGateAdapter::probe_localhost_online(
        std::time::Duration::from_millis(200),
    );
    let cadence_detail = if snap.breaker_tripped {
        format!("Tripped · {}", snap.breaker_reason)
    } else if snap.waiting_for_focus {
        format!("Focus Wait · {}", target.title)
    } else if snap.active {
        "Active · Fail-Closed".into()
    } else {
        "Standby · Fail-Closed".into()
    };
    let controller_detail = if target.mode == TargetMode::Windows {
        if target.confirmed {
            format!("Armed · {}", target.title)
        } else {
            format!("Unconfirmed · {}", target.title)
        }
    } else {
        format!(
            "Sandbox · {}",
            crate::platform_io::detect_platform_capabilities().recommended_backend
        )
    };
    let hid_status = state.runtime.hid_link_status();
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
    let keys: Vec<String> = project
        .keymap_data
        .input_rules
        .iter()
        .flat_map(|r| r.keys.iter().cloned())
        .collect();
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
pub fn propose_rules_from_chat(
    state: State<'_, AppState>,
    project_id: String,
    prompt: String,
    model: Option<String>,
) -> Result<AssistantProposal, String> {
    let project = store(&state)
        .load_project(&project_id)
        .map_err(|e| e.to_string())?;
    let selected_model = model.unwrap_or_else(|| {
        state
            .selected_model
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    });
    let history: Vec<(String, String)> = project
        .chat_history
        .iter()
        .filter_map(|item| {
            let role = item.get("role")?.as_str()?.to_string();
            let text = item
                .get("text")
                .or_else(|| item.get("content"))?
                .as_str()?
                .to_string();
            Some((role, text))
        })
        .collect();
    propose_rules_with_options(
        &prompt,
        &project.keymap_data,
        Some(&selected_model),
        Some(&state.workspace),
        &history,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_assistant_api_key(api_key: String) -> Result<(), String> {
    save_api_key(&api_key).map_err(|e| e.to_string())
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

#[allow(dead_code)]
fn _default_model_check() -> &'static str {
    DEFAULT_MODEL
}
