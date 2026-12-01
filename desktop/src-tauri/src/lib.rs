pub use adaptive_core::arlog_store;
pub use adaptive_core::authority;
pub mod commands;
pub mod habit_profiler;
pub mod hid_bridge;
pub mod hid_usage;
pub mod http_bridge;
pub use adaptive_core::integrity;
pub mod llm;
pub mod motor;
pub mod motor_v3;
pub mod hub_contract;
pub mod motor_onnx;
pub use adaptive_core::provenance;
pub mod rt_affinity;
pub mod security_io;
pub mod platform_io;
pub mod project_store;
pub mod raw_input_guard;
pub use adaptive_core::rules;
pub mod runner;
pub use adaptive_core::drift;
pub use adaptive_core::self_calibrate;
pub use adaptive_core::telemetry_adapter;
pub mod vision_adapter;
pub mod win32_io;

use commands::{build_snapshot, AppState};
use habit_profiler::HabitProfilerService;
use llm::DEFAULT_MODEL;
use motor::HumanMotorEngine;
use runner::RunnerRuntime;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WindowEvent};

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

fn restore_main_window(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = rt_affinity::disable_process_timer_throttling();
    let workspace = resolve_workspace_root();
    let profiler = Arc::new(HabitProfilerService::initialize(&workspace));
    let boot_seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15)
        ^ u64::from(std::process::id()).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let mut boot_motor = HumanMotorEngine::new(profiler.initial_calibration(), boot_seed.max(1));
    {
        let model_dir = workspace.join(".adaptive-runner").join("models");
        let model_bin = model_dir.join("mtpp_v3_fp32.armtpp");
        let model_manifest = model_dir.join("manifest.json");
        if let (Ok(bytes), Ok(m_str)) = (std::fs::read(&model_bin), std::fs::read_to_string(&model_manifest)) {
            if let Ok(manifest) = serde_json::from_str::<motor_onnx::NeuralPolicyManifest>(&m_str) {
                let expected = manifest.artifact_sha256.trim().to_ascii_lowercase();
                if !expected.is_empty() && self_calibrate::sha256_hex(&bytes) == expected {
                    let _ = boot_motor.load_neural_artifact(&bytes, manifest);
                }
            }
        }
    }
    let runtime = RunnerRuntime::new(boot_motor);
    // Default to manual CAPS_LOCK arm/pause control so clicking or moving to target windows does not auto-pause.
    runtime.set_auto_pause_on_human_input(false);
    let state = AppState {
        workspace,
        runtime: Arc::clone(&runtime),
        selected_model: Mutex::new(DEFAULT_MODEL.to_string()),
        profiler: Arc::clone(&profiler),
    };

    tauri::Builder::default()
        .manage(state)
        .setup(|app| {
            let state = app.state::<AppState>();
            let rt = Arc::clone(&state.runtime);
            let profiler_tick = Arc::clone(&state.profiler);
            let profiler_state = Arc::clone(&state.profiler);
            let profiler_push = Arc::clone(&state.profiler);
            let app_handle_tick = app.handle().clone();
            let app_handle_state = app.handle().clone();
            let app_handle_collector = app.handle().clone();
            let rt_state_ref = Arc::clone(&rt);
            let sse_broadcaster = http_bridge::SseBroadcaster::new();
            let sse_tick = sse_broadcaster.clone();
            let sse_state = sse_broadcaster.clone();
            let sse_collector = sse_broadcaster.clone();

            rt.set_habit_profiler(Arc::clone(&state.profiler));
            rt.set_observers(
                Arc::new(move |event| {
                    // Passive read-only cadence observation — zero interference with motor loop.
                    profiler_tick.record_cadence_observation(event.dwell_ms, event.interval_ms);
                    let _ = app_handle_tick.emit("runner://tick", event);
                    sse_tick.emit_json("runner://tick", event);
                }),
                Arc::new(move || {
                    let snap = build_snapshot(&rt_state_ref);
                    let _ = app_handle_state.emit("runner://state", &snap);
                    sse_state.emit_json("runner://state", &snap);
                    let c_status = profiler_state.collector_status_response();
                    let _ = app_handle_state.emit("collector://state", &c_status);
                    sse_state.emit_json("collector://state", &c_status);
                }),
            );

            // Phase 22 (RT-01): Coalesced <= 4 Hz independent `collector://state` emitter
            // so background verified-human collection streams live even while Runner is idle.
            let _ = std::thread::Builder::new()
                .name("adaptive-collector-emitter".into())
                .spawn(move || {
                    let mut last_sig: Option<(bool, usize, usize, u64, String)> = None;
                    loop {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        let st = profiler_push.collector_status_response();
                        let sig = (
                            st.enabled,
                            st.keyboard_samples,
                            st.mouse_samples,
                            st.rotated_archive_count,
                            format!("{:?}", st.gate_state),
                        );
                        if last_sig.as_ref() != Some(&sig) {
                            last_sig = Some(sig);
                            let _ = app_handle_collector.emit("collector://state", &st);
                            sse_collector.emit_json("collector://state", &st);
                        }
                    }
                });
            http_bridge::spawn_loopback_http_server(app.handle().clone(), sse_broadcaster);
            rt.install_global_hotkeys();

            // System tray for silent background habit profiling when minimized/closed.
            let show_item = MenuItem::with_id(app, "tray_show", "Adaptive Runner 열기", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "tray_quit", "완전 종료", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&show_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::with_id("main-tray")
                .menu(&tray_menu)
                .tooltip("Adaptive Runner — 백그라운드 대기/수집 중")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "tray_show" => restore_main_window(app),
                    "tray_quit" => {
                        let st = app.state::<AppState>();
                        st.runtime.pause();
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        restore_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _ = tray_builder.build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Hide to system tray so background habit profiling continues silently;
                // real exit is available via the tray context menu ("완전 종료").
                let _ = window.hide();
                api.prevent_close();
            }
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
            commands::apply_assistant_proposal,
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
            commands::get_profiler_status,
            commands::set_profiler_enabled,
            commands::set_telemetry_logging_enabled,
            commands::ingest_habit_key_sample,
            commands::ingest_habit_mouse_sample,
            commands::reset_habit_profiler,
            commands::get_cadence_series,
            commands::set_auto_pause_on_human_input,
            commands::minimize_to_tray,
            commands::collector_start,
            commands::collector_pause,
            commands::collector_status,
            commands::hub_health,
            commands::get_motor_policy_stats,
            commands::promote_calibration_artifact,
            commands::run_native_calibration,
            commands::rollback_calibration_artifact,
            commands::check_calibration_drift,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Adaptive Runner desktop");
}
