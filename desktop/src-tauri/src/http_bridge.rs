//! Loopback HTTP + SSE Control Plane bridge (`127.0.0.1:18420`) implementing `API_SPEC.md`.
//!
//! Exposes identical command names, `camelCase` request parameter envelopes, `snake_case` DTO
//! responses, `/v1/*` OpenAPI 3.1 aliases, RFC 9457 `ProblemDetails` error envelopes, and
//! `/api/events` Server-Sent Events so browser/Vite previews and CLI tools share the live
//! `AppState` with zero mock fallback.

use crate::commands::{self, AppState};
use crate::hub_contract::ProblemDetails;
use crate::integrity::IntegrityTelemetry;
use crate::llm::AssistantProposal;
use crate::motor::KeystrokeSample;
use crate::habit_profiler::MouseTrajectorySample;
use crate::project_store::ProjectSettings;
use crate::rules::{InputRule, KeymapConfig};
use crate::runner::TargetMode;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Manager};

pub const DEFAULT_HTTP_BIND_ADDR: &str = "127.0.0.1:18420";
const MAX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;
const SSE_CHANNEL_CAPACITY: usize = 64;

#[derive(Clone, Default)]
pub struct SseBroadcaster {
    clients: Arc<Mutex<Vec<SyncSender<String>>>>,
}

impl SseBroadcaster {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self) -> mpsc::Receiver<String> {
        let (tx, rx) = mpsc::sync_channel(SSE_CHANNEL_CAPACITY);
        if let Ok(mut guard) = self.clients.lock() {
            guard.push(tx);
        }
        rx
    }

    pub fn emit_json<T: Serialize>(&self, topic: &str, payload: &T) {
        let Ok(serialized) = serde_json::to_string(payload) else {
            return;
        };
        let frame = format!("event: {topic}\ndata: {serialized}\n\n");
        if let Ok(mut guard) = self.clients.lock() {
            guard.retain(|tx| match tx.try_send(frame.clone()) {
                Ok(()) => true,
                Err(mpsc::TrySendError::Full(_)) => true,
                Err(mpsc::TrySendError::Disconnected(_)) => false,
            });
        }
    }
}

pub fn spawn_loopback_http_server(app_handle: AppHandle, sse: SseBroadcaster) {
    let bind_addr = std::env::var("ADAPTIVE_RUNNER_HTTP_ADDR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_HTTP_BIND_ADDR.to_string());

    let _ = thread::Builder::new()
        .name("adaptive-http-bridge".into())
        .spawn(move || {
            let Ok(listener) = TcpListener::bind(&bind_addr) else {
                return;
            };
            for incoming in listener.incoming() {
                let Ok(stream) = incoming else {
                    continue;
                };
                let handle_clone = app_handle.clone();
                let sse_clone = sse.clone();
                let _ = thread::Builder::new()
                    .name("adaptive-http-conn".into())
                    .spawn(move || {
                        handle_connection(stream, &handle_clone, &sse_clone);
                    });
            }
        });
}

fn allowed_cors_origin(origin: Option<&str>) -> Option<&str> {
    let raw = origin?.trim();
    if raw.starts_with("http://localhost:")
        || raw == "http://localhost"
        || raw.starts_with("http://127.0.0.1:")
        || raw == "http://127.0.0.1"
        || raw.starts_with("https://localhost:")
        || raw == "tauri://localhost"
        || raw == "http://tauri.localhost"
    {
        Some(raw)
    } else {
        None
    }
}

fn write_http_response(
    stream: &mut TcpStream,
    status_code: u16,
    status_text: &str,
    content_type: &str,
    body: &[u8],
    cors_origin: Option<&str>,
) {
    let mut header = format!(
        "HTTP/1.1 {status_code} {status_text}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(origin) = allowed_cors_origin(cors_origin) {
        header.push_str(&format!(
            "Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Authorization\r\nVary: Origin\r\n"
        ));
    }
    header.push_str("\r\n");
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn write_problem(
    stream: &mut TcpStream,
    status: u16,
    title: &str,
    detail: impl Into<String>,
    instance: &str,
    cors_origin: Option<&str>,
) {
    let problem = ProblemDetails {
        problem_type: format!("https://adaptive-runner.local/problems/http-{status}"),
        title: title.to_string(),
        status,
        detail: Some(detail.into()),
        instance: Some(instance.to_string()),
    };
    let body = serde_json::to_vec(&problem).unwrap_or_else(|_| b"{}".to_vec());
    let status_text = match status {
        404 => "Not Found",
        413 => "Payload Too Large",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "Bad Request",
    };
    write_http_response(
        stream,
        status,
        status_text,
        "application/problem+json; charset=utf-8",
        &body,
        cors_origin,
    );
}

fn handle_sse_stream(mut stream: TcpStream, sse: &SseBroadcaster, cors_origin: Option<&str>) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut header = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nX-Accel-Buffering: no\r\n",
    );
    if let Some(origin) = allowed_cors_origin(cors_origin) {
        header.push_str(&format!(
            "Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\n"
        ));
    }
    header.push_str("\r\n: connected\n\n");
    if stream.write_all(header.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    let rx = sse.subscribe();
    loop {
        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(frame) => {
                if stream.write_all(frame.as_bytes()).is_err() || stream.flush().is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if stream.write_all(b": keepalive\n\n").is_err() || stream.flush().is_err() {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn handle_connection(mut stream: TcpStream, app: &AppHandle, sse: &SseBroadcaster) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let Ok(cloned) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(cloned);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let Some(method) = parts.next() else {
        return;
    };
    let Some(raw_target) = parts.next() else {
        return;
    };
    let path = raw_target.split('?').next().unwrap_or("/");

    let mut content_length: usize = 0;
    let mut origin_header: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, val)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = val.trim().parse::<usize>().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("origin") {
                origin_header = Some(val.trim().to_string());
            }
        }
    }
    let cors = origin_header.as_deref();

    if method.eq_ignore_ascii_case("OPTIONS") {
        write_http_response(&mut stream, 204, "No Content", "text/plain", b"", cors);
        return;
    }

    if method.eq_ignore_ascii_case("GET") && path == "/api/events" {
        handle_sse_stream(stream, sse, cors);
        return;
    }

    if content_length > MAX_HTTP_BODY_BYTES {
        write_problem(
            &mut stream,
            413,
            "Payload Too Large",
            "Request body exceeds 4 MiB limit.",
            path,
            cors,
        );
        return;
    }

    let mut raw_body = vec![0u8; content_length];
    if content_length > 0 && reader.read_exact(&mut raw_body).is_err() {
        write_problem(
            &mut stream,
            400,
            "Bad Request",
            "Incomplete HTTP request body.",
            path,
            cors,
        );
        return;
    }

    let args_map: Map<String, Value> = if raw_body.iter().all(|b| b.is_ascii_whitespace()) {
        Map::new()
    } else {
        match serde_json::from_slice::<Value>(&raw_body) {
            Ok(Value::Object(map)) => map,
            Ok(Value::Null) => Map::new(),
            Ok(_) => {
                write_problem(
                    &mut stream,
                    400,
                    "Invalid JSON Envelope",
                    "Request JSON root must be an object.",
                    path,
                    cors,
                );
                return;
            }
            Err(err) => {
                write_problem(
                    &mut stream,
                    400,
                    "Malformed JSON",
                    format!("Failed to parse JSON body: {err}"),
                    path,
                    cors,
                );
                return;
            }
        }
    };

    let resolved_cmd = match (method.to_ascii_uppercase().as_str(), path) {
        ("POST", p) if p.starts_with("/api/ipc/") => &p["/api/ipc/".len()..],
        ("GET", "/v1/hub/health") => "hub_health",
        ("POST", "/v1/collector/start") => "collector_start",
        ("POST", "/v1/collector/pause") => "collector_pause",
        ("GET", "/v1/collector/status") => "collector_status",
        ("POST", "/v1/runner/arm") => "start_runner",
        ("POST", "/v1/runner/disarm") => "pause_runner",
        ("GET", "/v1/motor/policy") => "get_motor_policy_stats",
        ("POST", "/v1/calibration/promote") => "promote_calibration_artifact",
        ("POST", "/v1/calibration/run") => "run_native_calibration",
        ("POST", "/v1/calibration/rollback") => "rollback_calibration_artifact",
        ("GET", "/v1/calibration/drift") => "check_calibration_drift",
        _ => {
            write_problem(
                &mut stream,
                404,
                "Unknown Endpoint",
                format!("No RPC or OpenAPI route matches {method} {path}"),
                path,
                cors,
            );
            return;
        }
    };

    match dispatch_command(app, sse, resolved_cmd, &args_map) {
        Ok(val) => {
            let body = serde_json::to_vec(&val).unwrap_or_else(|_| b"null".to_vec());
            write_http_response(
                &mut stream,
                200,
                "OK",
                "application/json; charset=utf-8",
                &body,
                cors,
            );
        }
        Err((status, detail)) => {
            let title = if status == 404 {
                "Unknown Command"
            } else {
                "Command Execution Failed"
            };
            write_problem(&mut stream, status, title, detail, path, cors);
        }
    }
}

fn req_arg<T: DeserializeOwned>(
    args: &Map<String, Value>,
    camel: &str,
    snake: &str,
) -> Result<T, (u16, String)> {
    let val = args
        .get(camel)
        .or_else(|| args.get(snake))
        .ok_or_else(|| (400, format!("Missing required parameter `{camel}`")))?;
    serde_json::from_value::<T>(val.clone())
        .map_err(|e| (400, format!("Invalid parameter `{camel}`: {e}")))
}

fn opt_arg<T: DeserializeOwned>(
    args: &Map<String, Value>,
    camel: &str,
    snake: &str,
) -> Result<Option<T>, (u16, String)> {
    let Some(val) = args.get(camel).or_else(|| args.get(snake)) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    serde_json::from_value::<T>(val.clone())
        .map(Some)
        .map_err(|e| (400, format!("Invalid optional parameter `{camel}`: {e}")))
}

fn to_val<T: Serialize>(res: Result<T, String>) -> Result<Value, (u16, String)> {
    res.map_err(|e| (400, e))
        .and_then(|v| serde_json::to_value(v).map_err(|e| (500, e.to_string())))
}

fn ok_val<T: Serialize>(v: T) -> Result<Value, (u16, String)> {
    serde_json::to_value(v).map_err(|e| (500, e.to_string()))
}

fn dispatch_command(
    app: &AppHandle,
    sse: &SseBroadcaster,
    cmd: &str,
    args: &Map<String, Value>,
) -> Result<Value, (u16, String)> {
    let state = app.state::<AppState>();
    match cmd {
        "list_projects" => to_val(commands::list_projects(state)),
        "get_active_project" => to_val(commands::get_active_project(state)),
        "create_project" => {
            let title: String = req_arg(args, "title", "title")?;
            to_val(commands::create_project(state, title))
        }
        "set_active_project" => {
            let project_id: String = req_arg(args, "projectId", "project_id")?;
            to_val(commands::set_active_project(state, project_id))
        }
        "rename_project" => {
            let project_id: String = req_arg(args, "projectId", "project_id")?;
            let title: String = req_arg(args, "title", "title")?;
            to_val(commands::rename_project(state, project_id, title))
        }
        "delete_project" => {
            let project_id: String = req_arg(args, "projectId", "project_id")?;
            to_val(commands::delete_project(state, project_id))
        }
        "save_project" => {
            let project_id: String = req_arg(args, "projectId", "project_id")?;
            let title: Option<String> = opt_arg(args, "title", "title")?;
            let rules: Option<Vec<InputRule>> = opt_arg(args, "rules", "rules")?;
            let keymap_data: Option<KeymapConfig> = opt_arg(args, "keymapData", "keymap_data")?;
            let graph_data: Option<Value> = opt_arg(args, "graphData", "graph_data")?;
            let chat_history: Option<Vec<Value>> = opt_arg(args, "chatHistory", "chat_history")?;
            let settings: Option<ProjectSettings> = opt_arg(args, "settings", "settings")?;
            to_val(commands::save_project(
                state,
                project_id,
                title,
                rules,
                keymap_data,
                graph_data,
                chat_history,
                settings,
            ))
        }
        "export_project_json" => {
            let project_id: String = req_arg(args, "projectId", "project_id")?;
            to_val(commands::export_project_json(state, project_id))
        }
        "import_project_json" => {
            let raw_json: String = req_arg(args, "rawJson", "raw_json")?;
            to_val(commands::import_project_json(state, raw_json))
        }
        "save_project_rules" => {
            let project_id: String = req_arg(args, "projectId", "project_id")?;
            let rules: Vec<InputRule> = req_arg(args, "rules", "rules")?;
            to_val(commands::save_project_rules(state, project_id, rules))
        }
        "save_project_chat" => {
            let project_id: String = req_arg(args, "projectId", "project_id")?;
            let chat_history: Vec<Value> = req_arg(args, "chatHistory", "chat_history")?;
            to_val(commands::save_project_chat(state, project_id, chat_history))
        }
        "apply_assistant_proposal" => {
            let project_id: String = req_arg(args, "projectId", "project_id")?;
            let proposal: AssistantProposal = req_arg(args, "proposal", "proposal")?;
            to_val(commands::apply_assistant_proposal(state, project_id, proposal))
        }
        "enumerate_windows" => ok_val(commands::enumerate_windows()),
        "configure_target" => {
            let mode: TargetMode = req_arg(args, "mode", "mode")?;
            let title: String = req_arg(args, "title", "title")?;
            let confirmed: bool = req_arg(args, "confirmed", "confirmed")?;
            to_val(commands::configure_target(state, mode, title, confirmed))
        }
        "get_adapter_status" => {
            to_val(tauri::async_runtime::block_on(commands::get_adapter_status(state)))
        }
        "get_hid_serial_ports" => ok_val(commands::get_hid_serial_ports()),
        "connect_hid_adapter" => {
            let port_name: String = req_arg(args, "portName", "port_name")?;
            to_val(commands::connect_hid_adapter(state, port_name))
        }
        "disconnect_hid_adapter" => {
            commands::disconnect_hid_adapter(state).map_err(|e| (400, e))?;
            Ok(json!(null))
        }
        "get_platform_capabilities" => ok_val(commands::get_platform_capabilities()),
        "preview_input_queue" => {
            let project_id: String = req_arg(args, "projectId", "project_id")?;
            to_val(commands::preview_input_queue(state, project_id))
        }
        "record_habit_calibration" => {
            let samples: Vec<KeystrokeSample> = req_arg(args, "samples", "samples")?;
            to_val(commands::record_habit_calibration(state, samples))
        }
        "preview_mouse_trajectory" => {
            let target_dx: i32 = req_arg(args, "targetDx", "target_dx")?;
            let target_dy: i32 = req_arg(args, "targetDy", "target_dy")?;
            let duration_ms: u32 = req_arg(args, "durationMs", "duration_ms")?;
            ok_val(commands::preview_mouse_trajectory(
                state,
                target_dx,
                target_dy,
                duration_ms,
            ))
        }
        "propose_rules_from_chat" => {
            let project_id: String = req_arg(args, "projectId", "project_id")?;
            let prompt: String = req_arg(args, "prompt", "prompt")?;
            let model: Option<String> = opt_arg(args, "model", "model")?;
            to_val(tauri::async_runtime::block_on(
                commands::propose_rules_from_chat(state, project_id, prompt, model),
            ))
        }
        "set_assistant_api_key" => {
            let api_key: String = req_arg(args, "apiKey", "api_key")?;
            to_val(commands::set_assistant_api_key(state, api_key))
        }
        "has_assistant_api_key" => ok_val(commands::has_assistant_api_key(state)),
        "get_assistant_status" => ok_val(commands::get_assistant_status(state)),
        "set_assistant_model" => {
            let model: String = req_arg(args, "model", "model")?;
            to_val(commands::set_assistant_model(state, model))
        }
        "start_runner" => to_val(commands::start_runner(state)),
        "pause_runner" => to_val(tauri::async_runtime::block_on(commands::pause_runner(state))),
        "trigger_human_override" => ok_val(commands::trigger_human_override(state)),
        "evaluate_cadence_guard" => {
            let telemetry: IntegrityTelemetry = req_arg(args, "telemetry", "telemetry")?;
            to_val(tauri::async_runtime::block_on(
                commands::evaluate_cadence_guard(state, telemetry),
            ))
        }
        "get_runtime_snapshot" => ok_val(commands::get_runtime_snapshot(state)),
        "get_profiler_status" => ok_val(commands::get_profiler_status(state)),
        "set_profiler_enabled" => {
            let enabled: bool = req_arg(args, "enabled", "enabled")?;
            let c_state = app.state::<AppState>();
            let res = commands::set_profiler_enabled(app.clone(), state, enabled);
            sse.emit_json("collector://state", &c_state.profiler.collector_status_response());
            ok_val(res)
        }
        "set_telemetry_logging_enabled" => {
            let enabled: bool = req_arg(args, "enabled", "enabled")?;
            ok_val(commands::set_telemetry_logging_enabled(state, enabled))
        }
        "ingest_habit_key_sample" => {
            let sample: KeystrokeSample = req_arg(args, "sample", "sample")?;
            ok_val(commands::ingest_habit_key_sample(state, sample))
        }
        "ingest_habit_mouse_sample" => {
            let sample: MouseTrajectorySample = req_arg(args, "sample", "sample")?;
            ok_val(commands::ingest_habit_mouse_sample(state, sample))
        }
        "reset_habit_profiler" => {
            let c_state = app.state::<AppState>();
            let res = commands::reset_habit_profiler(app.clone(), state);
            sse.emit_json("collector://state", &c_state.profiler.collector_status_response());
            ok_val(res)
        }
        "get_cadence_series" => {
            let limit: Option<usize> = opt_arg(args, "limit", "limit")?;
            ok_val(commands::get_cadence_series(state, limit))
        }
        "set_auto_pause_on_human_input" => {
            let enabled: bool = req_arg(args, "enabled", "enabled")?;
            ok_val(commands::set_auto_pause_on_human_input(state, enabled))
        }
        "minimize_to_tray" => {
            commands::minimize_to_tray(app.clone()).map_err(|e| (400, e))?;
            Ok(json!(null))
        }
        "collector_start" => {
            let st = commands::collector_start(app.clone(), state);
            sse.emit_json("collector://state", &st);
            ok_val(st)
        }
        "collector_pause" => {
            let st = commands::collector_pause(app.clone(), state);
            sse.emit_json("collector://state", &st);
            ok_val(st)
        }
        "collector_status" => ok_val(commands::collector_status(state)),
        "hub_health" => ok_val(commands::hub_health(state)),
        "get_motor_policy_stats" => ok_val(commands::get_motor_policy_stats(state)),
        "promote_calibration_artifact" => {
            let artifact_path: String = req_arg(args, "artifactPath", "artifact_path")?;
            let manifest_json: String = req_arg(args, "manifestJson", "manifest_json")?;
            to_val(tauri::async_runtime::block_on(
                commands::promote_calibration_artifact(state, artifact_path, manifest_json),
            ))
        }
        "run_native_calibration" => to_val(tauri::async_runtime::block_on(
            commands::run_native_calibration(state),
        )),
        "rollback_calibration_artifact" => to_val(tauri::async_runtime::block_on(
            commands::rollback_calibration_artifact(state),
        )),
        "check_calibration_drift" => to_val(tauri::async_runtime::block_on(
            commands::check_calibration_drift(state),
        )),
        other => Err((404, format!("Unknown IPC command `{other}`"))),
    }
}
