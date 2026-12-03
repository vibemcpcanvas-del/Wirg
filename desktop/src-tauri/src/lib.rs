//! Thin Tauri v2 Desktop Shell for Wirg v4.0 (strictly 6-step User Flow IPC).

#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, State, WindowEvent};
use wirg_abi::{
    AuthorityState, InputOutputPort, KeyCode, LlmError, LlmMappingPort, LlmMappingProposal,
    LlmMappingRequest, RuleMapping, TargetKind, TargetWindowId,
};
use wirg_adapters::llm::{HttpLlmAdapter, LlmEndpointConfig};
use wirg_adapters::storage::AtomicFileSecureStore;
use wirg_adapters::win32_io::Win32IoAdapter;
use wirg_adapters::{LocalAuditGateAdapter, SystemClockAdapter};
use wirg_core::CoreEngine;

/// Runtime-configurable LLM adapter wrapper so users can set API credentials in the UI.
#[derive(Clone, Default)]
pub struct ConfigurableLlmPort {
    inner: Arc<Mutex<Option<HttpLlmAdapter>>>,
}

impl ConfigurableLlmPort {
    fn configure(&self, cfg: LlmEndpointConfig) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(HttpLlmAdapter::new(cfg));
        }
    }

    fn is_configured(&self) -> bool {
        self.inner.lock().map(|g| g.is_some()).unwrap_or(false)
    }
}

impl LlmMappingPort for ConfigurableLlmPort {
    fn propose_rules(&self, req: &LlmMappingRequest) -> Result<LlmMappingProposal, LlmError> {
        let adapter = self
            .inner
            .lock()
            .map_err(|_| LlmError::Transport("LLM config lock poisoned".to_string()))?
            .clone()
            .ok_or(LlmError::Unauthorized)?;
        adapter.propose_rules(req)
    }
}

type DesktopEngine = CoreEngine<
    SystemClockAdapter,
    Win32IoAdapter,
    ConfigurableLlmPort,
    AtomicFileSecureStore,
    LocalAuditGateAdapter,
>;

struct AppState {
    engine: Arc<Mutex<DesktopEngine>>,
    llm: ConfigurableLlmPort,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleDto {
    pub id: String,
    pub trigger: String,
    pub output: String,
    pub min_interval_ms: u64,
    pub max_interval_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposalDto {
    pub summary: String,
    pub rules: Vec<RuleDto>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowDto {
    pub id: String,
    pub title: String,
    pub process_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorSampleDto {
    pub timestamp_ms: u64,
    pub interval_ms: u64,
    pub hold_ms: u64,
    pub cv_milli: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineSnapshotDto {
    pub state: String,
    pub target_kind: String,
    pub target_id: Option<String>,
    pub target_title: String,
    pub native_confirmed: bool,
    pub waiting_for_focus: bool,
    pub llm_configured: bool,
    pub rules: Vec<RuleDto>,
    pub monitor_samples: Vec<MonitorSampleDto>,
}

fn state_label(state: AuthorityState) -> &'static str {
    match state {
        AuthorityState::Disarmed => "Disarmed",
        AuthorityState::Armed => "Armed",
        AuthorityState::HumanTakeoverDebounce => "HumanTakeoverDebounce",
        AuthorityState::CircuitBroken => "CircuitBroken",
    }
}

fn build_snapshot(engine: &DesktopEngine, llm_configured: bool) -> EngineSnapshotDto {
    let (target_kind, target_id, target_title) = match engine.target() {
        TargetKind::VirtualSandbox => (
            "sandbox".to_string(),
            None,
            "Sandbox (Virtual)".to_string(),
        ),
        TargetKind::NativeWindow { id, title } => (
            "native".to_string(),
            Some(id.as_str().to_string()),
            title.clone(),
        ),
    };

    let rules = engine
        .active_rules()
        .iter()
        .map(|r| RuleDto {
            id: r.id.clone(),
            trigger: r.trigger.as_str().to_string(),
            output: r.output.as_str().to_string(),
            min_interval_ms: r.min_interval_ms,
            max_interval_ms: r.max_interval_ms,
        })
        .collect();

    let monitor_samples = engine
        .monitor_samples()
        .iter()
        .map(|s| MonitorSampleDto {
            timestamp_ms: s.timestamp.0,
            interval_ms: s.interval_ms,
            hold_ms: s.hold_ms,
            cv_milli: s.cv_milli,
        })
        .collect();

    EngineSnapshotDto {
        state: state_label(engine.state()).to_string(),
        target_kind,
        target_id,
        target_title,
        native_confirmed: engine.is_native_confirmed(),
        waiting_for_focus: engine.is_waiting_for_focus(),
        llm_configured,
        rules,
        monitor_samples,
    }
}

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Result<EngineSnapshotDto, String> {
    let engine = state
        .engine
        .lock()
        .map_err(|_| "engine lock poisoned".to_string())?;
    Ok(build_snapshot(&engine, state.llm.is_configured()))
}

#[tauri::command]
fn list_windows(state: State<'_, AppState>) -> Result<Vec<WindowDto>, String> {
    let engine = state
        .engine
        .lock()
        .map_err(|_| "engine lock poisoned".to_string())?;
    let windows = engine.io().list_windows().map_err(|e| e.to_string())?;
    Ok(windows
        .into_iter()
        .map(|w| WindowDto {
            id: w.id.as_str().to_string(),
            title: w.title,
            process_name: w.process_name,
        })
        .collect())
}

#[tauri::command]
fn select_target(
    state: State<'_, AppState>,
    target_kind: String,
    window_id: Option<String>,
    window_title: Option<String>,
) -> Result<EngineSnapshotDto, String> {
    let target = if target_kind == "native" {
        let raw_id = window_id.ok_or_else(|| "window_id is required".to_string())?;
        let id = TargetWindowId::new(raw_id).map_err(|e| e.to_string())?;
        TargetKind::NativeWindow {
            id,
            title: window_title.unwrap_or_else(|| "Windows App".to_string()),
        }
    } else {
        TargetKind::VirtualSandbox
    };

    let mut engine = state
        .engine
        .lock()
        .map_err(|_| "engine lock poisoned".to_string())?;
    engine.select_target(target).map_err(|e| e.to_string())?;
    Ok(build_snapshot(&engine, state.llm.is_configured()))
}

#[tauri::command]
fn set_native_confirmed(
    state: State<'_, AppState>,
    confirmed: bool,
) -> Result<EngineSnapshotDto, String> {
    let mut engine = state
        .engine
        .lock()
        .map_err(|_| "engine lock poisoned".to_string())?;
    engine.set_native_confirmed(confirmed);
    Ok(build_snapshot(&engine, state.llm.is_configured()))
}

#[tauri::command]
fn set_auto_pause_on_human(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    let mut engine = state
        .engine
        .lock()
        .map_err(|_| "engine lock poisoned".to_string())?;
    engine.set_auto_pause_on_human(enabled);
    Ok(())
}

#[tauri::command]
fn configure_llm(
    state: State<'_, AppState>,
    endpoint_url: String,
    model: String,
    api_key: String,
) -> Result<EngineSnapshotDto, String> {
    state.llm.configure(LlmEndpointConfig {
        endpoint_url,
        model,
        api_key,
        timeout_secs: 60,
    });
    let engine = state
        .engine
        .lock()
        .map_err(|_| "engine lock poisoned".to_string())?;
    Ok(build_snapshot(&engine, state.llm.is_configured()))
}

#[tauri::command]
fn request_ai_mapping(
    state: State<'_, AppState>,
    prompt: String,
) -> Result<ProposalDto, String> {
    let engine = state
        .engine
        .lock()
        .map_err(|_| "engine lock poisoned".to_string())?;
    let proposal = engine
        .request_ai_mapping(&prompt)
        .map_err(|e| e.to_string())?;
    Ok(ProposalDto {
        summary: proposal.summary,
        rules: proposal
            .rules
            .into_iter()
            .map(|r| RuleDto {
                id: r.id,
                trigger: r.trigger.as_str().to_string(),
                output: r.output.as_str().to_string(),
                min_interval_ms: r.min_interval_ms,
                max_interval_ms: r.max_interval_ms,
            })
            .collect(),
    })
}

#[tauri::command]
fn apply_mapping_proposal(
    state: State<'_, AppState>,
    proposal: ProposalDto,
) -> Result<EngineSnapshotDto, String> {
    let mut rules = Vec::with_capacity(proposal.rules.len());
    for item in proposal.rules {
        rules.push(RuleMapping {
            id: item.id,
            trigger: KeyCode::new(&item.trigger).map_err(|e| e.to_string())?,
            output: KeyCode::new(&item.output).map_err(|e| e.to_string())?,
            min_interval_ms: item.min_interval_ms,
            max_interval_ms: item.max_interval_ms,
        });
    }
    let abi_proposal = LlmMappingProposal {
        summary: proposal.summary,
        rules,
    };

    let mut engine = state
        .engine
        .lock()
        .map_err(|_| "engine lock poisoned".to_string())?;
    engine
        .apply_mapping_proposal(&abi_proposal)
        .map_err(|e| e.to_string())?;
    Ok(build_snapshot(&engine, state.llm.is_configured()))
}

#[tauri::command]
fn toggle_caps_lock(state: State<'_, AppState>) -> Result<EngineSnapshotDto, String> {
    let mut engine = state
        .engine
        .lock()
        .map_err(|_| "engine lock poisoned".to_string())?;
    engine.toggle_caps_lock().map_err(|e| e.to_string())?;
    Ok(build_snapshot(&engine, state.llm.is_configured()))
}

#[tauri::command]
fn emergency_kill(state: State<'_, AppState>) -> Result<EngineSnapshotDto, String> {
    let mut engine = state
        .engine
        .lock()
        .map_err(|_| "engine lock poisoned".to_string())?;
    engine.emergency_kill().map_err(|e| e.to_string())?;
    Ok(build_snapshot(&engine, state.llm.is_configured()))
}

#[tauri::command]
fn minimize_to_tray(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        window.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Launches the Wirg v4.0 Tauri v2 desktop application.
pub fn run() {
    let storage_root = std::env::temp_dir().join("wirg-v4-store");
    let store = AtomicFileSecureStore::open(&storage_root).unwrap_or_else(|e| {
        panic!("failed to initialize secure storage: {e}");
    });

    let llm = ConfigurableLlmPort::default();
    let engine = Arc::new(Mutex::new(CoreEngine::new(
        SystemClockAdapter::new(),
        Win32IoAdapter::new(),
        llm.clone(),
        store,
        LocalAuditGateAdapter::default(),
    )));

    // Background scheduler loop ticking CoreEngine every 25ms.
    let bg_engine = Arc::clone(&engine);
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(25));
        if let Ok(mut guard) = bg_engine.lock() {
            let _ = guard.tick();
        }
    });

    let exit_engine = Arc::clone(&engine);
    let builder = tauri::Builder::default()
        .manage(AppState { engine, llm })
        .setup(move |app| {
            let open_item = MenuItem::with_id(app, "open", "열기", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "완전 종료", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &quit_item])?;

            let mut tray = TrayIconBuilder::new().menu(&menu).on_menu_event(move |app, event| {
                match event.id.as_ref() {
                    "open" => {
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                    "quit" => {
                        if let Ok(mut guard) = exit_engine.lock() {
                            let _ = guard.emergency_kill();
                        }
                        app.exit(0);
                    }
                    _ => {}
                }
            });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray = tray.icon(icon);
            }
            let _ = tray.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            list_windows,
            select_target,
            set_native_confirmed,
            set_auto_pause_on_human,
            configure_llm,
            request_ai_mapping,
            apply_mapping_proposal,
            toggle_caps_lock,
            emergency_kill,
            minimize_to_tray,
        ]);

    if let Err(err) = builder.run(tauri::generate_context!()) {
        panic!("error while running Wirg v4.0 desktop shell: {err}");
    }
}
