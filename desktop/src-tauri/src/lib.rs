pub mod authority;
pub mod commands;
pub mod hid_bridge;
pub mod hid_usage;
pub mod integrity;
pub mod llm;
pub mod motor;
pub mod platform_io;
pub mod project_store;
pub mod raw_input_guard;
pub mod rules;
pub mod runner;
pub mod telemetry_adapter;
pub mod vision_adapter;
pub mod win32_io;

use commands::{build_snapshot, AppState};
use llm::DEFAULT_MODEL;
use motor::{HabitCalibration, HumanMotorEngine};
use runner::RunnerRuntime;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager};

fn resolve_workspace_root() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join(".adaptive-runner").exists() || cwd.join("adaptive_runner").is_dir() {
            return cwd;
        }
        if let Some(parent) = cwd.parent() {
            if parent.join(".adaptive-runner").exists() || parent.join("adaptive_runner").is_dir() {
                return parent.to_path_buf();
            }
        }
    }
    // Fallback for standalone installed `.exe`/`.msi`: persist per-user under %USERPROFILE% / $HOME.
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        return PathBuf::from(home);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let runtime = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 17));
    let state = AppState {
        workspace: resolve_workspace_root(),
        runtime: Arc::clone(&runtime),
        selected_model: Mutex::new(DEFAULT_MODEL.to_string()),
    };

    tauri::Builder::default()
        .manage(state)
        .setup(|app| {
            let state = app.state::<AppState>();
            let rt = Arc::clone(&state.runtime);
            let app_handle_tick = app.handle().clone();
            let app_handle_state = app.handle().clone();
            let rt_state_ref = Arc::clone(&rt);

            rt.set_observers(
                Arc::new(move |event| {
                    let _ = app_handle_tick.emit("runner://tick", event);
                }),
                Arc::new(move || {
                    let snap = build_snapshot(&rt_state_ref);
                    let _ = app_handle_state.emit("runner://state", snap);
                }),
            );
            rt.install_global_hotkeys();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_projects,
            commands::get_active_project,
            commands::create_project,
            commands::set_active_project,
            commands::rename_project,
            commands::delete_project,
            commands::save_project,
            commands::export_project_json,
            commands::import_project_json,
            commands::save_project_rules,
            commands::save_project_chat,
            commands::enumerate_windows,
            commands::configure_target,
            commands::get_adapter_status,
            commands::get_hid_serial_ports,
            commands::connect_hid_adapter,
            commands::disconnect_hid_adapter,
            commands::get_platform_capabilities,
            commands::preview_input_queue,
            commands::record_habit_calibration,
            commands::preview_mouse_trajectory,
            commands::propose_rules_from_chat,
            commands::set_assistant_api_key,
            commands::has_assistant_api_key,
            commands::get_assistant_status,
            commands::set_assistant_model,
            commands::start_runner,
            commands::pause_runner,
            commands::trigger_human_override,
            commands::evaluate_cadence_guard,
            commands::get_runtime_snapshot,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Adaptive Runner desktop");
}
