pub mod authority;
pub mod commands;
pub mod integrity;
pub mod llm;
pub mod motor;
pub mod platform_io;
pub mod project_store;
pub mod rules;
pub mod win32_io;

use authority::ControlAuthority;
use commands::AppState;
use integrity::{CircuitBreaker, IntegrityCritic};
use motor::{HabitCalibration, HumanMotorEngine};
use std::path::PathBuf;
use std::sync::Mutex;
use win32_io::VirtualSandboxAdapter;

fn resolve_workspace_root() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let state = AppState {
        workspace: resolve_workspace_root(),
        authority: ControlAuthority::new(),
        breaker: CircuitBreaker::new(),
        critic: IntegrityCritic::default(),
        sandbox: VirtualSandboxAdapter::new(),
        motor: Mutex::new(HumanMotorEngine::new(HabitCalibration::default(), 17)),
    };

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::list_projects,
            commands::get_active_project,
            commands::create_project,
            commands::set_active_project,
            commands::save_project_rules,
            commands::get_adapter_status,
            commands::get_platform_capabilities,
            commands::preview_input_queue,
            commands::record_habit_calibration,
            commands::preview_mouse_trajectory,
            commands::propose_rules_from_chat,
            commands::set_assistant_api_key,
            commands::has_assistant_api_key,
            commands::start_runner,
            commands::pause_runner,
            commands::trigger_human_override,
            commands::evaluate_cadence_guard,
            commands::get_runtime_snapshot,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Adaptive Runner desktop");
}
