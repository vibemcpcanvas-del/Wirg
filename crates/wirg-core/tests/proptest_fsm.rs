//! Reference-Model Stateful Property Tests for `wirg-core` (Sprint 1).

use proptest::prelude::*;
use wirg_abi::testing::{
    InMemorySecureStore, MockIoPort, RecordingAuditGate, StubLlmPort, VirtualClock,
};
use wirg_abi::{
    AuthorityState, KeyCode, LlmMappingProposal, RuleMapping, StorageKey, TargetKind,
    TargetWindowId, TargetWindowInfo,
};
use wirg_core::CoreEngine;

#[derive(Debug, Clone)]
enum Event {
    SelectSandbox,
    SelectNative,
    ConfirmNative(bool),
    FocusNative(bool),
    ToggleCapsLock,
    Tick,
    AdvanceMs(u64),
    HumanInput,
    EmergencyKill,
    ApplyValidRule,
    SwitchProject,
}

fn event_strategy() -> impl Strategy<Value = Event> {
    prop_oneof![
        Just(Event::SelectSandbox),
        Just(Event::SelectNative),
        any::<bool>().prop_map(Event::ConfirmNative),
        any::<bool>().prop_map(Event::FocusNative),
        Just(Event::ToggleCapsLock),
        Just(Event::Tick),
        (50u64..2_500u64).prop_map(Event::AdvanceMs),
        Just(Event::HumanInput),
        Just(Event::EmergencyKill),
        Just(Event::ApplyValidRule),
        Just(Event::SwitchProject),
    ]
}

fn build_test_engine() -> (
    CoreEngine<VirtualClock, MockIoPort, StubLlmPort, InMemorySecureStore, RecordingAuditGate>,
    TargetWindowId,
    StorageKey,
) {
    let win_id = TargetWindowId::new("hwnd-101").unwrap_or_else(|e| panic!("{e}"));
    let mut io = MockIoPort::default();
    io.add_window(TargetWindowInfo {
        id: win_id.clone(),
        title: "Target App".to_string(),
        process_name: "app.exe".to_string(),
    });

    let key = StorageKey::new("proj_alpha").unwrap_or_else(|e| panic!("{e}"));
    let mut store = InMemorySecureStore::default();
    let _ = wirg_abi::SecureStoragePort::write_bytes_atomic(&mut store, &key, b"{}");

    let engine = CoreEngine::new(
        VirtualClock::new(100),
        io,
        StubLlmPort::new(Ok(LlmMappingProposal {
            summary: "ok".to_string(),
            rules: Vec::new(),
        })),
        store,
        RecordingAuditGate::allow_all(),
    );
    (engine, win_id, key)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn fsm_enforces_fail_closed_invariants_across_random_event_sequences(
        events in proptest::collection::vec(event_strategy(), 1..60)
    ) {
        let (mut engine, win_id, proj_key) = build_test_engine();
        let valid_rule = RuleMapping {
            id: "r1".to_string(),
            trigger: KeyCode::new("q").unwrap_or_else(|e| panic!("{e}")),
            output: KeyCode::new("w").unwrap_or_else(|e| panic!("{e}")),
            min_interval_ms: 80,
            max_interval_ms: 140,
        };
        let proposal = LlmMappingProposal {
            summary: "1 rule".to_string(),
            rules: vec![valid_rule],
        };

        let mut native_focused = false;

        for ev in events {
            match ev {
                Event::SelectSandbox => {
                    let res = engine.select_target(TargetKind::VirtualSandbox);
                    if engine.state() != AuthorityState::Disarmed {
                        prop_assert!(res.is_err());
                    } else {
                        prop_assert!(res.is_ok());
                        prop_assert!(!engine.is_native_confirmed());
                    }
                }
                Event::SelectNative => {
                    let res = engine.select_target(TargetKind::NativeWindow {
                        id: win_id.clone(),
                        title: "Target App".to_string(),
                    });
                    if engine.state() != AuthorityState::Disarmed {
                        prop_assert!(res.is_err());
                    } else {
                        prop_assert!(res.is_ok());
                        prop_assert!(!engine.is_native_confirmed());
                    }
                }
                Event::ConfirmNative(flag) => {
                    engine.set_native_confirmed(flag);
                }
                Event::FocusNative(flag) => {
                    native_focused = flag;
                    engine
                        .io_mut()
                        .set_focused_window(if flag { Some(win_id.clone()) } else { None });
                }
                Event::ToggleCapsLock => {
                    let was_disarmed = engine.state() == AuthorityState::Disarmed;
                    let is_native = matches!(engine.target(), TargetKind::NativeWindow { .. });
                    let confirmed = engine.is_native_confirmed();
                    let res = engine.toggle_caps_lock();

                    if was_disarmed && is_native && !confirmed {
                        prop_assert!(res.is_err());
                        prop_assert_eq!(engine.state(), AuthorityState::Disarmed);
                    }
                }
                Event::Tick => {
                    let before_dispatches = engine.io().dispatched().len();
                    let _ = engine.tick();
                    let after_dispatches = engine.io().dispatched().len();

                    // Fail-Closed invariant: unfocused native window must NEVER receive input.
                    if matches!(engine.target(), TargetKind::NativeWindow { .. }) && !native_focused {
                        prop_assert_eq!(before_dispatches, after_dispatches);
                    }
                }
                Event::AdvanceMs(delta) => {
                    wirg_abi::ClockPort::sleep_ms(engine.clock_mut(), delta);
                }
                Event::HumanInput => {
                    let _ = engine.on_human_input();
                    prop_assert!(engine.io().held_keys().is_empty());
                }
                Event::EmergencyKill => {
                    prop_assert!(engine.emergency_kill().is_ok());
                    prop_assert_eq!(engine.state(), AuthorityState::Disarmed);
                    prop_assert!(engine.io().held_keys().is_empty());
                }
                Event::ApplyValidRule => {
                    let res = engine.apply_mapping_proposal(&proposal);
                    if engine.state() == AuthorityState::Disarmed {
                        prop_assert!(res.is_ok());
                    } else {
                        prop_assert!(res.is_err());
                    }
                }
                Event::SwitchProject => {
                    let res = engine.switch_project(&proj_key);
                    if engine.state() == AuthorityState::Disarmed {
                        prop_assert!(res.is_ok());
                        prop_assert!(!engine.is_native_confirmed());
                    } else {
                        prop_assert!(res.is_err());
                    }
                }
            }
        }
    }
}
