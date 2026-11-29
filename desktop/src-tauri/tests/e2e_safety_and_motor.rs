//! End-to-end Rust integration tests covering Phase 08–12 contracts:
//! Python schema compatibility, authority + circuit-breaker fail-closed pipeline,
//! human motor calibration/trajectories, and assistant validation.

use adaptive_runner_desktop_lib::authority::{AuthorityError, AuthorityState, ControlAuthority};
use adaptive_runner_desktop_lib::integrity::{CircuitBreaker, IntegrityCritic, IntegrityTelemetry};
use adaptive_runner_desktop_lib::llm::{parse_and_validate_response, propose_rules_offline};
use adaptive_runner_desktop_lib::motor::{HabitCalibration, HumanMotorEngine, KeystrokeSample};
use adaptive_runner_desktop_lib::project_store::ProjectStore;
use adaptive_runner_desktop_lib::rules::{InputCondition, InputRule, KeymapConfig};
use adaptive_runner_desktop_lib::win32_io::{
    ActionKind, AuthorizedWindowController, ControllerAdapter, IoError, KinematicAction,
    VirtualSandboxAdapter,
};
use tempfile::TempDir;

#[test]
fn python_keymap_json_compatibility_round_trip() {
    let dir = TempDir::new().unwrap();
    let store = ProjectStore::new(dir.path());
    let mut project = store.ensure_default().unwrap();

    // Matches Python `adaptive_runner/config.py` JSON output format.
    let python_json = r#"{
      "action_keys": {
        "TELEPORT": "UP",
        "BATTERY": "d",
        "SNACK": "x",
        "REST": "w",
        "SHOWBOAT": "q",
        "TURN_BACK": "s",
        "TURN_LEFT": "LEFT",
        "TURN_RIGHT": "RIGHT"
      },
      "noise_keys": ["4", "2", "e", "w", "a", "t", "PAGE_DOWN", "f", "g"],
      "arm_toggle_key": "CAPS_LOCK",
      "shutdown_key": "PAUSE",
      "tracked_keys": ["w", "a", "s", "d", "q", "e", "r", "f", "SHIFT", "SPACE", "ENTER"],
      "input_rules": [{
        "keys": ["d"],
        "conditions": [
          {"state_index": 0, "operator": "gte", "value": 0.5},
          {"state_index": 1, "operator": "lt", "value": 4.0}
        ],
        "minimum_interval_seconds": 0.5,
        "refresh_interval_seconds": 19.0
      }]
    }"#;

    let mut km: KeymapConfig = serde_json::from_str(python_json).unwrap();
    km.normalize_and_validate().unwrap();
    project.keymap_data = km.clone();
    store.save_project(&project).unwrap();

    let reloaded = store.load_project(&project.meta.project_id).unwrap();
    assert_eq!(reloaded.keymap_data, km);
    assert_eq!(reloaded.keymap_data.input_rules.len(), 1);
    assert_eq!(reloaded.keymap_data.input_rules[0].conditions.len(), 2);
}

#[test]
fn end_to_end_human_takeover_and_fail_closed_breaker_pipeline() {
    let auth = ControlAuthority::new();
    let breaker = CircuitBreaker::new();
    let critic = IntegrityCritic::default();
    let sandbox = VirtualSandboxAdapter::new();
    let mut motor = HumanMotorEngine::new(HabitCalibration::default(), 99);

    auth.arm().unwrap();
    let step = auth.begin_authorized_step().unwrap().unwrap();
    let (dwell_ms, flight_ms, _rollover) = motor.sample_key_timing("d", None);
    let action = KinematicAction {
        action_id: "BATTERY".into(),
        kind: ActionKind::Key,
        key: Some("d".into()),
        dwell_duration: dwell_ms as f64 / 1000.0,
        inter_action_delay: flight_ms as f64 / 1000.0,
        pointer_delta: (0, 0),
        pointer_target: None,
        mouse_button: None,
    };
    sandbox.dispatch(&action, &step).unwrap();
    assert_eq!(sandbox.dispatched_actions().len(), 1);

    // Human takeover immediately revokes the active step token.
    assert!(auth.human_input(100.0));
    assert_eq!(auth.state(), AuthorityState::HumanTakeoverDebounce);
    assert!(matches!(
        sandbox.dispatch(&action, &step),
        Err(IoError::Authority(AuthorityError::StepRevoked))
    ));
    drop(step);

    // Mechanical 0.35s cadence triggers fail-closed breaker.
    let report = critic.analyze(&IntegrityTelemetry {
        intervals: vec![0.35; 10],
        actions: vec!["BATTERY".into(), "REST".into(), "WAIT".into()],
        ..Default::default()
    });
    assert!(report.trip);
    breaker.trip(report.reasons.join(", "));
    auth.fail_closed();
    assert!(breaker.is_tripped());
    assert_eq!(auth.state(), AuthorityState::Disarmed);
}

#[test]
fn calibrated_motor_engine_passes_critic_and_generates_exact_curved_pointer() {
    let samples = vec![
        KeystrokeSample {
            key: "d".into(),
            prev_key: None,
            dwell_ms: 54.0,
            flight_ms: 290.0,
        },
        KeystrokeSample {
            key: "UP".into(),
            prev_key: Some("d".into()),
            dwell_ms: 72.0,
            flight_ms: 360.0,
        },
        KeystrokeSample {
            key: "w".into(),
            prev_key: Some("UP".into()),
            dwell_ms: 61.0,
            flight_ms: 315.0,
        },
        KeystrokeSample {
            key: "SPACE".into(),
            prev_key: Some("w".into()),
            dwell_ms: 59.0,
            flight_ms: 410.0,
        },
        KeystrokeSample {
            key: "d".into(),
            prev_key: Some("SPACE".into()),
            dwell_ms: 49.0,
            flight_ms: 265.0,
        },
    ];
    let cal = HabitCalibration::fit(&samples).unwrap();
    let mut engine = HumanMotorEngine::new(cal, 2026);

    let queue =
        engine.build_dispatch_queue(&["d".into(), "UP".into(), "w".into(), "SPACE".into()], 10);
    assert_eq!(queue.len(), 10);
    assert_eq!(queue[0].offset_seconds, 0.0);

    let report = IntegrityCritic::default().analyze(&IntegrityTelemetry {
        intervals: queue.iter().map(|q| q.flight_ms as f64 / 1000.0).collect(),
        actions: queue.iter().map(|q| q.key.clone()).collect(),
        ..Default::default()
    });
    assert!(!report.trip, "unexpected critic trip: {:?}", report.reasons);

    let steps = engine.generate_mouse_trajectory(-310, 185, 320);
    let total_x: i32 = steps.iter().map(|s| s.dx).sum();
    let total_y: i32 = steps.iter().map(|s| s.dy).sum();
    assert_eq!((total_x, total_y), (-310, 185));
}

#[test]
fn assistant_rejects_conflicting_rules_and_parses_tricky_json() {
    let mut km = KeymapConfig::default();
    km.input_rules.push(InputRule {
        keys: vec!["d".into()],
        conditions: vec![InputCondition {
            state_index: 0,
            operator: "gte".into(),
            value: 0.0,
        }],
        minimum_interval_seconds: 5.0,
        refresh_interval_seconds: None,
    });

    // Conflicting refresh (2.0s < existing min 5.0s) must fail validation before preview.
    let bad_raw = r#"{"explanation": "설명 } 포함", "proposed_rules": [{"keys": ["d"], "minimum_interval_seconds": 0.5, "refresh_interval_seconds": 2.0}]}"#;
    assert!(parse_and_validate_response(bad_raw, &km, true).is_err());

    // Valid non-conflicting offline proposal succeeds.
    let valid = propose_rules_offline("19초마다 D 키 눌러줘", &km).unwrap();
    assert_eq!(valid.proposed_rules[0].refresh_interval_seconds, Some(19.0));
}

#[test]
fn authorized_window_controller_enforces_explicit_confirmation_gate() {
    let auth = ControlAuthority::new();
    auth.arm().unwrap();
    let step = auth.begin_authorized_step().unwrap().unwrap();
    let gate = AuthorizedWindowController {
        authorized_title: "I/O Verification Sandbox".into(),
        explicitly_confirmed: true,
        sensor: VirtualSandboxAdapter::new(),
        inner: VirtualSandboxAdapter::new(),
    };
    let action = KinematicAction {
        action_id: "REST".into(),
        kind: ActionKind::Key,
        key: Some("w".into()),
        dwell_duration: 0.06,
        inter_action_delay: 0.35,
        pointer_delta: (0, 0),
        pointer_target: None,
        mouse_button: None,
    };
    assert!(gate.dispatch(&action, &step).is_ok());
}
