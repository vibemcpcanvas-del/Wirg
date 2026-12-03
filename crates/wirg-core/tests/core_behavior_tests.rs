//! Behavioral unit & end-to-end 6-step user flow tests for `wirg-core` (Sprint 1).

use wirg_abi::testing::{
    InMemorySecureStore, MockIoPort, RecordingAuditGate, StubLlmPort, VirtualClock,
};
use wirg_abi::{
    AuthorityState, ClockPort, GlobalInputEvent, InputAction, KeyCode, LlmError,
    LlmMappingProposal, RuleMapping,
    TargetKind, TargetWindowId, TargetWindowInfo,
};
use wirg_core::authority::TAKEOVER_DEBOUNCE_MS;
use wirg_core::motor::{HumanisticMotor, IntegrityVerdict, MAX_MONITOR_SAMPLES};
use wirg_core::rules::{RuleValidationError, ValidatedRuleSet};
use wirg_core::CoreEngine;

fn sample_rule(id: &str, trigger: &str, output: &str, min_ms: u64, max_ms: u64) -> RuleMapping {
    RuleMapping {
        id: id.to_string(),
        trigger: KeyCode::new(trigger).unwrap_or_else(|e| panic!("{e}")),
        output: KeyCode::new(output).unwrap_or_else(|e| panic!("{e}")),
        min_interval_ms: min_ms,
        max_interval_ms: max_ms,
    }
}

#[test]
fn rule_validation_rejects_reserved_hotkeys_bad_intervals_and_duplicate_triggers() {
    let reserved = vec![sample_rule("r1", "caps_lock", "a", 50, 100)];
    assert!(matches!(
        ValidatedRuleSet::validate(&reserved),
        Err(RuleValidationError::ReservedControlKey(_))
    ));

    let bad_interval = vec![sample_rule("r1", "q", "w", 200, 100)];
    assert!(matches!(
        ValidatedRuleSet::validate(&bad_interval),
        Err(RuleValidationError::InvalidInterval { .. })
    ));

    let dup_trigger = vec![
        sample_rule("r1", "q", "w", 50, 100),
        sample_rule("r2", "q", "e", 50, 100),
    ];
    assert_eq!(
        ValidatedRuleSet::validate(&dup_trigger),
        Err(RuleValidationError::DuplicateTrigger("Q".to_string()))
    );
}

#[test]
fn humanistic_motor_produces_varying_cadence_and_caps_in_memory_samples() {
    let mut motor = HumanisticMotor::new(42);
    let rule = sample_rule("r1", "q", "w", 80, 180);

    let mut intervals = Vec::new();
    for i in 0..(MAX_MONITOR_SAMPLES + 16) {
        let (interval, hold, verdict) =
            motor.next_step(&rule, wirg_abi::MonotonicMs(i as u64 * 100));
        assert!((80..=180).contains(&interval));
        assert!((45..=115).contains(&hold));
        assert_eq!(verdict, IntegrityVerdict::Healthy);
        intervals.push(interval);
    }

    assert_eq!(motor.monitor_samples().len(), MAX_MONITOR_SAMPLES);
    let min_seen = intervals.iter().copied().min().unwrap_or(0);
    let max_seen = intervals.iter().copied().max().unwrap_or(0);
    assert!(max_seen > min_seen, "cadence must vary naturally");
}

#[test]
fn end_to_end_six_step_user_flow_with_focus_loss_and_human_takeover() {
    let win_id = TargetWindowId::new("hwnd-target").unwrap_or_else(|e| panic!("{e}"));
    let mut io = MockIoPort::default();
    io.add_window(TargetWindowInfo {
        id: win_id.clone(),
        title: "Editor".to_string(),
        process_name: "editor.exe".to_string(),
    });

    let proposal = LlmMappingProposal {
        summary: "Map Q -> W".to_string(),
        rules: vec![sample_rule("r1", "q", "w", 80, 140)],
    };

    let mut engine = CoreEngine::new(
        VirtualClock::new(1_000),
        io,
        StubLlmPort::new(Ok(proposal)),
        InMemorySecureStore::default(),
        RecordingAuditGate::allow_all(),
    );

    // Step 1: Boot defaults to Disarmed + VirtualSandbox.
    assert_eq!(engine.state(), AuthorityState::Disarmed);
    assert_eq!(engine.target(), &TargetKind::VirtualSandbox);

    // Step 2: Request AI mapping (>= 4096 tokens) and explicitly apply.
    let prop = engine
        .request_ai_mapping("Press W periodically")
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(engine.apply_mapping_proposal(&prop).is_ok());
    assert_eq!(engine.active_rules().len(), 1);

    // Step 3: Select NativeWindow -> blocked until confirmed.
    assert!(engine
        .select_target(TargetKind::NativeWindow {
            id: win_id.clone(),
            title: "Editor".to_string(),
        })
        .is_ok());
    assert!(engine.toggle_caps_lock().is_err());
    engine.set_native_confirmed(true);

    // Step 4-6: CAPS_LOCK arms; focus loss pauses dispatch; focus gain dispatches W.
    assert!(engine.toggle_caps_lock().is_ok());
    assert_eq!(engine.state(), AuthorityState::Armed);

    assert_eq!(engine.tick(), Ok(false));
    assert!(engine.is_waiting_for_focus());
    assert!(engine.io().dispatched().is_empty());

    engine.io_mut().set_focused_window(Some(win_id));
    assert_eq!(engine.tick(), Ok(true));
    assert!(!engine.is_waiting_for_focus());
    assert_eq!(engine.io().dispatched().len(), 2);
    assert!(matches!(
        &engine.io().dispatched()[0].1,
        InputAction::KeyDown(k) if k.as_str() == "W"
    ));
    assert!(matches!(
        &engine.io().dispatched()[1].1,
        InputAction::KeyUp(k) if k.as_str() == "W"
    ));

    // Human physical input yields to HumanTakeoverDebounce -> Disarmed after 4000ms.
    assert!(engine.on_human_input().is_ok());
    assert_eq!(engine.state(), AuthorityState::HumanTakeoverDebounce);
    engine.clock_mut().sleep_ms(TAKEOVER_DEBOUNCE_MS);
    assert_eq!(engine.tick(), Ok(false));
    assert_eq!(engine.state(), AuthorityState::Disarmed);
}

#[test]
fn llm_truncation_error_is_propagated_without_mutating_active_rules() {
    let engine = CoreEngine::new(
        VirtualClock::new(0),
        MockIoPort::default(),
        StubLlmPort::new(Err(LlmError::TruncatedOutput)),
        InMemorySecureStore::default(),
        RecordingAuditGate::allow_all(),
    );
    assert_eq!(
        engine.request_ai_mapping("complex rule"),
        Err(LlmError::TruncatedOutput)
    );
    assert!(engine.active_rules().is_empty());
}

#[test]
fn global_hook_events_drive_caps_lock_and_priority_pause_kill_switch() {
    let mut engine = CoreEngine::new(
        VirtualClock::new(0),
        MockIoPort::default(),
        StubLlmPort::new(Err(LlmError::Unauthorized)),
        InMemorySecureStore::default(),
        RecordingAuditGate::allow_all(),
    );

    // Global CAPS_LOCK arms Sandbox target inside tick().
    engine
        .io_mut()
        .push_global_event(GlobalInputEvent::CapsLockPressed);
    assert_eq!(engine.tick(), Ok(false));
    assert_eq!(engine.state(), AuthorityState::Armed);

    // Priority PAUSE kill-switch inside same drain immediately disarms.
    engine
        .io_mut()
        .push_global_event(GlobalInputEvent::CapsLockPressed);
    engine
        .io_mut()
        .push_global_event(GlobalInputEvent::PauseKillSwitchPressed);
    assert_eq!(engine.tick(), Ok(false));
    assert_eq!(engine.state(), AuthorityState::Disarmed);
}
