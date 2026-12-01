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


#[test]
fn v3_failsafe_neural_mtpp_cold_to_warm_and_circuit_breaker_e2e() {
    use adaptive_runner_desktop_lib::habit_profiler::sha256_hex_public;
    use adaptive_runner_desktop_lib::motor_onnx::{GruMixLogNormWeights, NeuralPolicyManifest};
    use adaptive_runner_desktop_lib::motor_v3::BackendKind;

    let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 2026);
    let weights = GruMixLogNormWeights::initialized_prior(77);
    let bytes = weights.to_bytes();
    let mut manifest = NeuralPolicyManifest::default();
    manifest.artifact_sha256 = sha256_hex_public(&bytes);

    // Tampered artifact must be rejected fail-closed.
    let mut bad_bytes = bytes.clone();
    bad_bytes[16] ^= 0xFF;
    assert!(engine.load_neural_artifact(&bad_bytes, manifest.clone()).is_err());

    // Valid SHA-256 artifact loads cleanly.
    engine.load_neural_artifact(&bytes, manifest).unwrap();
    let choices = vec!["a".to_string(), "s".to_string(), "d".to_string()];

    // Cold-start (n = 10 < 50) routes to PureRustEmpiricalBayes.
    engine.set_human_sample_count(10);
    let p_cold = engine.propose_joint_key(&choices).unwrap();
    assert_eq!(p_cold.backend, BackendKind::PureRustEmpiricalBayes);

    // Warm-start (n = 100 >= 50) activates neural MTPP backend.
    engine.set_human_sample_count(100);
    let p_warm = engine.propose_joint_key(&choices).unwrap();
    assert_eq!(p_warm.backend, BackendKind::OnnxTract);

    // 3 consecutive slow steps (> 450 us) trip circuit breaker and fall back seamlessly.
    engine.record_neural_latency_sample_us(520);
    engine.record_neural_latency_sample_us(530);
    engine.record_neural_latency_sample_us(540);
    let p_fb = engine.propose_joint_key(&choices).unwrap();
    assert_eq!(p_fb.backend, BackendKind::PureRustEmpiricalBayes);
    assert!(engine.policy_stats().circuit_open);
}

#[test]
fn v3_arprof_v2_migration_sha256_tamper_and_atomic_promote_e2e() {
    use adaptive_runner_desktop_lib::habit_profiler::{ArProfV2, CombinedHabitProfile};

    let dir = TempDir::new().unwrap();
    let target = dir.path().join("habit-profile.arprof2.json");

    let mut v1 = CombinedHabitProfile::default();
    v1.keyboard.sample_count = 40;
    v1.keyboard.mean_dwell_ms = 64.0;
    v1.keyboard.mean_flight_ms = 145.0;

    let v2 = ArProfV2::migrate_from_v1(&v1);
    assert!(v2.migrated_from_v1);
    assert!(v2.verify_integrity());

    // First atomic promotion succeeds.
    ArProfV2::atomic_promote(&target, &v2).unwrap();
    assert!(target.is_file());

    // Second promotion archives `.prev` rollback backup.
    let v2_next = ArProfV2::default();
    ArProfV2::atomic_promote(&target, &v2_next).unwrap();
    assert!(target.with_extension("arprof2.prev").is_file());

    // Tampered profile must be blocked fail-closed.
    let mut tampered = v2_next.clone();
    tampered.pointer_closed_loop_params.arm_damping_d = 99.0;
    assert!(!tampered.verify_integrity());
    assert!(ArProfV2::atomic_promote(&target, &tampered).is_err());
}

#[test]
fn v3_async_true_rollover_ledger_and_authority_preemption_e2e() {
    use adaptive_runner_desktop_lib::motor_v3::{
        EventTimelineScheduler, PressedKeyLedger, ScheduledAction,
    };

    let auth = ControlAuthority::new();
    let ledger = PressedKeyLedger::new();
    auth.arm().unwrap();
    let epoch = auth.generation();

    let mut sched = EventTimelineScheduler::new();
    // Cross-hand true rollover: K1 down=0ms..115ms, K2 down=80ms..190ms (UD = -35ms)
    sched.schedule_keystroke("a".into(), 0x04, 0, 0, 115_000_000, epoch);
    sched.schedule_keystroke("j".into(), 0x0D, 6, 80_000_000, 110_000_000, epoch);

    let e1 = sched.pop_authorized(&auth, &ledger).unwrap();
    let e2 = sched.pop_authorized(&auth, &ledger).unwrap();
    assert!(matches!(e1.action, ScheduledAction::KeyDown { hid: 0x04, .. }));
    assert!(matches!(e2.action, ScheduledAction::KeyDown { hid: 0x0D, .. }));
    ledger.mark_key_down(0x04);
    ledger.mark_key_down(0x0D);
    assert_eq!(ledger.active_key_count(), 2);

    // Physical human input preempts immediately and atomic_drain_all leaves 0 stuck keys.
    assert!(auth.human_input(50.0));
    ledger.trigger_abort();
    assert!(sched.pop_authorized(&auth, &ledger).is_none());
    let (released, _) = ledger.atomic_drain_all();
    assert_eq!(released.len(), 2);
    assert_eq!(ledger.active_key_count(), 0);
}


#[test]
fn v33_provenance_barrier_blocks_synthetic_contamination_and_enforces_cooldown_e2e() {
    use adaptive_runner_desktop_lib::habit_profiler::HabitProfilerService;
    use adaptive_runner_desktop_lib::provenance::{CollectorGateState, EventProvenance};

    let dir = TempDir::new().unwrap();
    let profiler = HabitProfilerService::initialize(dir.path());
    profiler.set_enabled(true);

    // Simulate real Windows clock domains: Unix epoch ms (~1.79e12) for Runner arm/disarm
    // vs small Win32 GetTickCount uptime ms (~12_000) for kb.time.
    let epoch_base: u64 = 1_796_000_000_000;
    profiler.notify_runner_armed(epoch_base);
    let _ = profiler.admit_and_record_key_event_at(EventProvenance::SyntheticSoftware, "d", true, 12_020, epoch_base + 20);
    let _ = profiler.admit_and_record_key_event_at(EventProvenance::SyntheticSoftware, "d", false, 12_090, epoch_base + 90);
    let _ = profiler.admit_and_record_key_event_at(EventProvenance::SyntheticHidAdapter, "a", true, 12_150, epoch_base + 150);
    let _ = profiler.admit_and_record_key_event_at(EventProvenance::SyntheticHidAdapter, "a", false, 12_210, epoch_base + 210);
    assert_eq!(profiler.collector_status_response().keyboard_samples, 0);
    assert_eq!(profiler.collector_status_response().gate_state, CollectorGateState::Armed);

    // Disarm runner -> still blocked during < 500ms cooldown window.
    profiler.notify_runner_disarmed(epoch_base + 300);
    let _ = profiler.admit_and_record_key_event_at(
        EventProvenance::HumanPhysical { device_handle: 77 },
        "w",
        true,
        12_500,
        epoch_base + 500,
    );
    assert_eq!(profiler.collector_status_response().keyboard_samples, 0);

    // After >= 500ms cooldown -> verified physical human keystroke admitted cleanly even though kb.time << epoch_base!
    let _ = profiler.admit_and_record_key_event_at(
        EventProvenance::HumanPhysical { device_handle: 77 },
        "w",
        true,
        12_900,
        epoch_base + 900,
    );
    let _ = profiler.admit_and_record_key_event_at(
        EventProvenance::HumanPhysical { device_handle: 77 },
        "w",
        false,
        12_975,
        epoch_base + 975,
    );
    let st = profiler.collector_status_response();
    assert_eq!(st.gate_state, CollectorGateState::HumanCollectable);
    assert_eq!(st.keyboard_samples, 1);
    assert!(st.provenance_stats.rejected_synthetic_software >= 2);
    assert!(st.provenance_stats.rejected_synthetic_hid >= 2);
}

#[test]
fn v33_secure_atomic_io_and_rt_affinity_e2e() {
    use adaptive_runner_desktop_lib::rt_affinity::{
        disable_process_timer_throttling, pin_current_thread_to_p_cores,
    };
    use adaptive_runner_desktop_lib::security_io::write_secure_atomic;

    let dir = TempDir::new().unwrap();
    let target = dir.path().join("runtime.json");
    write_secure_atomic(&target, br#"{"token":"boot-ephemeral","version":"3.3.0"}"#).unwrap();
    let loaded = std::fs::read_to_string(&target).unwrap();
    assert!(loaded.contains("3.3.0"));

    assert!(disable_process_timer_throttling().is_ok());
    assert!(pin_current_thread_to_p_cores().is_ok());
}

#[test]
fn native_calibration_weights_sha256_and_hot_load_e2e() {
    use adaptive_runner_desktop_lib::motor::{HabitCalibration, HumanMotorEngine};
    use adaptive_runner_desktop_lib::motor_onnx::{GruMixLogNormWeights, NeuralPolicyManifest};
    use adaptive_runner_desktop_lib::self_calibrate::{
        atomic_write_with_rollback, rollback_from_prev, sha256_hex,
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let weights = GruMixLogNormWeights::initialized_prior(2026);
    let bytes = weights.to_bytes();
    let sha = sha256_hex(&bytes);
    assert_eq!(sha.len(), 64);
    assert!(bytes.len() < 2 * 1024 * 1024);

    let bin_path = dir.path().join("mtpp_v3_fp32.armtpp");
    atomic_write_with_rollback(&bin_path, &bytes).expect("write v1");
    let mut tampered = bytes.clone();
    tampered[20] ^= 0xFF;
    assert_ne!(sha256_hex(&tampered), sha);

    // Hot-load valid artifact into live HumanMotorEngine
    let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 42);
    let manifest = NeuralPolicyManifest {
        artifact_sha256: sha.clone(),
        ..NeuralPolicyManifest::default()
    };
    engine
        .load_neural_artifact(&bytes, manifest)
        .expect("hot-load valid .armtpp");

    // Atomic overwrite + rollback restores exact SHA-256
    atomic_write_with_rollback(&bin_path, &tampered).expect("write v2");
    assert!(rollback_from_prev(&bin_path).expect("rollback"));
    let restored = std::fs::read(&bin_path).expect("read restored");
    assert_eq!(sha256_hex(&restored), sha);
}

#[test]
fn production_soak_10k_neural_and_concurrent_authority_e2e() {
    use adaptive_runner_desktop_lib::authority::ControlAuthority;
    use adaptive_runner_desktop_lib::motor::{HabitCalibration, HumanMotorEngine};
    use adaptive_runner_desktop_lib::motor_onnx::{GruMixLogNormWeights, NeuralPolicyManifest};
    use adaptive_runner_desktop_lib::self_calibrate::{compute_keystroke_posterior, sha256_hex};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::thread;

    // 1. Verify posterior adaptation genuinely shifts weights & SHA-256
    let base_w = GruMixLogNormWeights::initialized_prior(2026);
    let mut adapted_w = base_w.clone();
    let log_holds: Vec<f64> = (0..120).map(|i| -2.45 + (i as f64 % 5.0) * 0.02).collect();
    let log_dds: Vec<f64> = (0..120).map(|i| -1.95 + (i as f64 % 7.0) * 0.03).collect();
    let post = compute_keystroke_posterior(&log_holds, &log_dds);
    adapted_w.adapt_timing_head_from_posterior(
        post.mu_h as f32,
        post.mu_dd as f32,
        post.sd_h as f32,
        post.sd_dd as f32,
    );
    let bytes = adapted_w.to_bytes();
    let sha = sha256_hex(&bytes);
    assert_ne!(sha256_hex(&base_w.to_bytes()), sha);

    // 2. 10,000-step live HumanMotorEngine + adapted neural MTPP soak (0 NaN, 0 panics, bounded timings)
    let mut engine = HumanMotorEngine::new(HabitCalibration::default(), 99991);
    let manifest = NeuralPolicyManifest {
        artifact_sha256: sha,
        ..NeuralPolicyManifest::default()
    };
    engine.load_neural_artifact(&bytes, manifest).expect("load adapted neural weights");
    engine.set_human_sample_count(500);
    let choices = vec!["a".to_string(), "s".to_string(), "d".to_string(), "w".to_string()];

    for _ in 0..10_000usize {
        let prop = engine.propose_joint_key(&choices).expect("valid neural proposal");
        assert!(prop.hold_ms.is_finite() && prop.hold_ms > 0.0 && prop.hold_ms < 2000.0);
        assert!(prop.dd_ms.is_finite() && prop.dd_ms > 0.0 && prop.dd_ms < 5000.0);
    }

    // 3. Multi-threaded ControlAuthority preemption stress (4 threads x 500 ops)
    let auth = Arc::new(ControlAuthority::new());
    auth.arm().expect("arm");
    let mut handles = Vec::new();
    for tid in 0..4u64 {
        let a = Arc::clone(&auth);
        handles.push(thread::spawn(move || {
            for i in 0..500u64 {
                let now = ((tid * 500 + i) as f64) * 0.01;
                if i % 5 == 0 {
                    let _ = a.human_input(now);
                } else {
                    let _ = a.advance(now);
                }
            }
        }));
    }
    for h in handles {
        h.join().expect("authority soak thread clean");
    }
    let saves = Arc::new(AtomicUsize::new(0));
    let s1 = Arc::clone(&saves);
    let s2 = Arc::clone(&saves);
    assert!(auth.shutdown(move || { s1.fetch_add(1, Ordering::SeqCst); }));
    assert!(!auth.shutdown(move || { s2.fetch_add(1, Ordering::SeqCst); }));
    assert_eq!(saves.load(Ordering::SeqCst), 1);
}
