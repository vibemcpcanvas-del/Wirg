//! Typed Tauri v2 IPC commands exposed to the Modern Black React frontend.

use crate::authority::{AuthorityState, ControlAuthority};
use crate::integrity::{CircuitBreaker, IntegrityCritic, IntegrityReport, IntegrityTelemetry};
use crate::motor::{
    HabitCalibration, HumanMotorEngine, KeystrokeSample, PlannedKeyEvent, PointerStep,
};
use crate::project_store::{Project, ProjectStore};
use crate::rules::InputRule;
use crate::win32_io::VirtualSandboxAdapter;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::State;

pub struct AppState {
    pub workspace: PathBuf,
    pub authority: ControlAuthority,
    pub breaker: CircuitBreaker,
    pub critic: IntegrityCritic,
    pub sandbox: VirtualSandboxAdapter,
    pub motor: Mutex<HumanMotorEngine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterStatusItem {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub connected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeSnapshot {
    pub authority_state: String,
    pub active: bool,
    pub breaker_tripped: bool,
    pub breaker_reason: String,
    pub dispatched_count: usize,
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

fn snapshot(state: &State<'_, AppState>) -> RuntimeSnapshot {
    let auth_state = state.authority.state();
    let tripped = state.breaker.is_tripped();
    RuntimeSnapshot {
        authority_state: authority_label(auth_state).into(),
        active: auth_state == AuthorityState::Armed && !tripped,
        breaker_tripped: tripped,
        breaker_reason: state.breaker.reason(),
        dispatched_count: state.sandbox.dispatched_actions().len(),
    }
}

#[tauri::command]
pub fn list_projects(state: State<'_, AppState>) -> Result<Vec<Project>, String> {
    let ps = store(&state);
    let _ = ps.ensure_default().map_err(|e| e.to_string())?;
    ps.list_projects().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_active_project(state: State<'_, AppState>) -> Result<Project, String> {
    store(&state).ensure_default().map_err(|e| e.to_string())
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
        .normalize_and_validate()
        .map_err(|e| e.to_string())?;
    ps.save_project(&project).map_err(|e| e.to_string())?;
    Ok(project)
}

#[tauri::command]
pub fn start_runner(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    state.breaker.reset();
    if state.authority.state() != AuthorityState::Armed {
        state.authority.fail_closed();
        state.authority.arm().map_err(|e| e.to_string())?;
    }
    Ok(snapshot(&state))
}

#[tauri::command]
pub fn pause_runner(state: State<'_, AppState>) -> Result<RuntimeSnapshot, String> {
    state.authority.fail_closed();
    Ok(snapshot(&state))
}

#[tauri::command]
pub fn trigger_human_override(state: State<'_, AppState>) -> RuntimeSnapshot {
    state.authority.human_input(now_seconds());
    snapshot(&state)
}

#[tauri::command]
pub fn evaluate_cadence_guard(
    state: State<'_, AppState>,
    telemetry: IntegrityTelemetry,
) -> IntegrityReport {
    let report = state.critic.analyze(&telemetry);
    if report.trip {
        state.breaker.trip(report.reasons.join(", "));
        state.authority.fail_closed();
    }
    report
}

#[tauri::command]
pub fn get_runtime_snapshot(state: State<'_, AppState>) -> RuntimeSnapshot {
    state.authority.advance(now_seconds());
    snapshot(&state)
}

#[tauri::command]
pub fn get_adapter_status(state: State<'_, AppState>) -> Vec<AdapterStatusItem> {
    let snap = snapshot(&state);
    let cadence_detail = if snap.breaker_tripped {
        format!("Tripped · {}", snap.breaker_reason)
    } else if snap.active {
        "Active · Fail-Closed".into()
    } else {
        "Standby · Fail-Closed".into()
    };
    vec![
        AdapterStatusItem {
            id: "visual_observer".into(),
            label: "Visual Observer".into(),
            detail: "Active · Focus & Bounds".into(),
            connected: true,
        },
        AdapterStatusItem {
            id: "sensor_hook".into(),
            label: "Sensor Hook".into(),
            detail: if snap.authority_state == "human_takeover" {
                "Override · Human Active".into()
            } else {
                "Connected · Input Watch".into()
            },
            connected: true,
        },
        AdapterStatusItem {
            id: "controller_adapter".into(),
            label: "Controller Adapter".into(),
            detail: format!("Linked · {}", crate::platform_io::detect_platform_capabilities().recommended_backend),
            connected: true,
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
    let mut motor = state.motor.lock().unwrap_or_else(|e| e.into_inner());
    Ok(motor.build_dispatch_queue(&keys, 5))
}

#[tauri::command]
pub fn record_habit_calibration(
    state: State<'_, AppState>,
    samples: Vec<KeystrokeSample>,
) -> Result<HabitCalibration, String> {
    let calibration = HabitCalibration::fit(&samples)?;
    let mut motor = state.motor.lock().unwrap_or_else(|e| e.into_inner());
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
    let mut motor = state.motor.lock().unwrap_or_else(|e| e.into_inner());
    motor.generate_mouse_trajectory(target_dx, target_dy, duration_ms)
}

#[tauri::command]
pub fn propose_rules_from_chat(
    state: State<'_, AppState>,
    project_id: String,
    prompt: String,
) -> Result<crate::llm::AssistantProposal, String> {
    let project = store(&state)
        .load_project(&project_id)
        .map_err(|e| e.to_string())?;
    crate::llm::propose_rules(&prompt, &project.keymap_data).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_assistant_api_key(api_key: String) -> Result<(), String> {
    crate::llm::save_api_key(&api_key).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn has_assistant_api_key() -> bool {
    crate::llm::load_api_key().is_some()
}

#[tauri::command]
pub fn get_platform_capabilities() -> crate::platform_io::PlatformCapabilities {
    crate::platform_io::detect_platform_capabilities()
}
