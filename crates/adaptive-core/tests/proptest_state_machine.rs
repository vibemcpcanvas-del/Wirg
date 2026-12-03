//! Official `proptest` Reference-Model Stateful Property Tests for `STATE_TRANSITION_CONTRACT.md`.

use adaptive_core::authority::{AuthorityState, ControlAuthority};
use adaptive_core::provenance::{
    CollectorGateState, EventProvenance, ProvenanceBarrier, DRAINING_WATCHDOG_MS,
    POST_SYNTHETIC_COOLDOWN_MS,
};
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum AuthTransition {
    Arm,
    Disarm,
    ToggleArm,
    HumanInput { dt_ms: u16 },
    Advance { dt_ms: u16 },
    FailClosed,
    Shutdown,
}

fn auth_transition_strategy() -> impl Strategy<Value = AuthTransition> {
    prop_oneof![
        4 => Just(AuthTransition::Arm),
        3 => Just(AuthTransition::Disarm),
        4 => Just(AuthTransition::ToggleArm),
        4 => (1u16..2000).prop_map(|dt_ms| AuthTransition::HumanInput { dt_ms }),
        5 => (1u16..5000).prop_map(|dt_ms| AuthTransition::Advance { dt_ms }),
        2 => Just(AuthTransition::FailClosed),
        1 => Just(AuthTransition::Shutdown),
    ]
}

#[derive(Debug, Clone)]
enum BarrierTransition {
    Arm { dt_ms: u16 },
    Disarm { dt_ms: u16 },
    SyntheticDown { dt_ms: u16 },
    SyntheticUp { dt_ms: u16 },
    EmergencyRelease { dt_ms: u16 },
    IncomingSyntheticSw { dt_ms: u16 },
    IncomingSyntheticHid { dt_ms: u16 },
    IncomingSpoofedHuman { dt_ms: u16 },
    IncomingRealHuman { dt_ms: u16 },
}

fn barrier_transition_strategy() -> impl Strategy<Value = BarrierTransition> {
    prop_oneof![
        2 => (0u16..600).prop_map(|dt_ms| BarrierTransition::Arm { dt_ms }),
        2 => (0u16..600).prop_map(|dt_ms| BarrierTransition::Disarm { dt_ms }),
        2 => (0u16..300).prop_map(|dt_ms| BarrierTransition::SyntheticDown { dt_ms }),
        2 => (0u16..300).prop_map(|dt_ms| BarrierTransition::SyntheticUp { dt_ms }),
        1 => (0u16..300).prop_map(|dt_ms| BarrierTransition::EmergencyRelease { dt_ms }),
        2 => (0u16..300).prop_map(|dt_ms| BarrierTransition::IncomingSyntheticSw { dt_ms }),
        2 => (0u16..300).prop_map(|dt_ms| BarrierTransition::IncomingSyntheticHid { dt_ms }),
        1 => (0u16..300).prop_map(|dt_ms| BarrierTransition::IncomingSpoofedHuman { dt_ms }),
        4 => (0u16..2000).prop_map(|dt_ms| BarrierTransition::IncomingRealHuman { dt_ms }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn authority_fsm_invariants_hold_under_arbitrary_transition_sequences(
        transitions in prop::collection::vec(auth_transition_strategy(), 1..60)
    ) {
        let auth = ControlAuthority::new();
        let mut now_secs = 100.0_f64;
        let mut prev_gen = auth.generation();
        let mut shutdown_triggered = false;
        let mut checkpoint_saves = 0usize;

        for tr in transitions {
            match tr {
                AuthTransition::Arm => {
                    let prev = auth.state();
                    let res = auth.arm();
                    if shutdown_triggered {
                        prop_assert!(res.is_err());
                        prop_assert_eq!(auth.state(), AuthorityState::ShutdownCheckpoint);
                    } else if prev == AuthorityState::Disarmed {
                        prop_assert!(res.is_ok());
                        prop_assert_eq!(auth.state(), AuthorityState::Armed);
                    } else {
                        // Fail-Closed: invalid arm transition resets safely to Disarmed
                        prop_assert!(res.is_err());
                        prop_assert_eq!(auth.state(), AuthorityState::Disarmed);
                    }
                }
                AuthTransition::Disarm => {
                    let prev = auth.state();
                    let res = auth.disarm();
                    if shutdown_triggered {
                        prop_assert!(res.is_err());
                        prop_assert_eq!(auth.state(), AuthorityState::ShutdownCheckpoint);
                    } else if prev == AuthorityState::Armed {
                        prop_assert!(res.is_ok());
                        prop_assert_eq!(auth.state(), AuthorityState::Disarmed);
                        prop_assert!(!auth.is_active());
                    } else {
                        prop_assert!(res.is_err());
                        prop_assert_eq!(auth.state(), AuthorityState::Disarmed);
                        prop_assert!(!auth.is_active());
                    }
                }
                AuthTransition::ToggleArm => {
                    let st = auth.toggle_arm();
                    if shutdown_triggered {
                        prop_assert_eq!(st, AuthorityState::ShutdownCheckpoint);
                    }
                }
                AuthTransition::HumanInput { dt_ms } => {
                    now_secs += f64::from(dt_ms) / 1000.0;
                    let was_armed = auth.state() == AuthorityState::Armed;
                    let gen_before = auth.generation();
                    let preempted = auth.human_input(now_secs);
                    if shutdown_triggered {
                        prop_assert!(!preempted);
                        prop_assert_eq!(auth.state(), AuthorityState::ShutdownCheckpoint);
                    } else if was_armed {
                        prop_assert!(preempted);
                        prop_assert_eq!(auth.state(), AuthorityState::HumanTakeoverDebounce);
                        prop_assert!(auth.generation() > gen_before);
                        prop_assert!(auth.begin_authorized_step().unwrap().is_none());
                    }
                }
                AuthTransition::Advance { dt_ms } => {
                    now_secs += f64::from(dt_ms) / 1000.0;
                    let st = auth.advance(now_secs);
                    if shutdown_triggered {
                        prop_assert_eq!(st, AuthorityState::ShutdownCheckpoint);
                    }
                }
                AuthTransition::FailClosed => {
                    auth.fail_closed();
                    if shutdown_triggered {
                        prop_assert_eq!(auth.state(), AuthorityState::ShutdownCheckpoint);
                    } else {
                        prop_assert_eq!(auth.state(), AuthorityState::Disarmed);
                        prop_assert!(auth.begin_authorized_step().unwrap().is_none());
                    }
                }
                AuthTransition::Shutdown => {
                    let first = auth.shutdown(|| {
                        checkpoint_saves += 1;
                    });
                    if !shutdown_triggered {
                        prop_assert!(first);
                        shutdown_triggered = true;
                    } else {
                        prop_assert!(!first);
                    }
                    prop_assert_eq!(auth.state(), AuthorityState::ShutdownCheckpoint);
                    prop_assert_eq!(checkpoint_saves, 1);
                }
            }

            // Global invariants after every single transition
            let cur_gen = auth.generation();
            prop_assert!(cur_gen >= prev_gen);
            prev_gen = cur_gen;
            if auth.state() != AuthorityState::Armed {
                prop_assert!(!auth.is_active());
            }
            if shutdown_triggered {
                prop_assert_eq!(auth.state(), AuthorityState::ShutdownCheckpoint);
                prop_assert!(!matches!(auth.begin_authorized_step(), Ok(Some(_))));
            }
        }
    }

    #[test]
    fn provenance_barrier_guarantees_zero_synthetic_contamination_under_chaos(
        transitions in prop::collection::vec(barrier_transition_strategy(), 1..80)
    ) {
        let mut barrier = ProvenanceBarrier::default();
        let mut now_ms = 1_000_u64;
        let mut last_synthetic_ms = 0_u64;
        let mut ref_in_flight = 0_u32;
        let mut ref_armed = false;
        let mut ref_draining = false;

        for tr in transitions {
            match tr {
                BarrierTransition::Arm { dt_ms } => {
                    now_ms += u64::from(dt_ms);
                    barrier.on_runner_armed(now_ms);
                    last_synthetic_ms = last_synthetic_ms.max(now_ms);
                    ref_armed = true;
                    ref_draining = false;
                }
                BarrierTransition::Disarm { dt_ms } => {
                    now_ms += u64::from(dt_ms);
                    barrier.on_runner_disarmed(now_ms);
                    last_synthetic_ms = last_synthetic_ms.max(now_ms);
                    ref_armed = false;
                    ref_draining = ref_in_flight > 0;
                }
                BarrierTransition::SyntheticDown { dt_ms } => {
                    now_ms += u64::from(dt_ms);
                    barrier.on_synthetic_key_down(now_ms);
                    last_synthetic_ms = last_synthetic_ms.max(now_ms);
                    ref_in_flight = ref_in_flight.saturating_add(1);
                }
                BarrierTransition::SyntheticUp { dt_ms } => {
                    now_ms += u64::from(dt_ms);
                    barrier.on_synthetic_key_up(now_ms);
                    last_synthetic_ms = last_synthetic_ms.max(now_ms);
                    ref_in_flight = ref_in_flight.saturating_sub(1);
                    if ref_draining && ref_in_flight == 0 {
                        ref_draining = false;
                    }
                }
                BarrierTransition::EmergencyRelease { dt_ms } => {
                    now_ms += u64::from(dt_ms);
                    barrier.on_emergency_release_all(now_ms);
                    last_synthetic_ms = last_synthetic_ms.max(now_ms);
                    ref_in_flight = 0;
                    ref_armed = false;
                    ref_draining = false;
                }
                BarrierTransition::IncomingSyntheticSw { dt_ms } => {
                    now_ms += u64::from(dt_ms);
                    last_synthetic_ms = last_synthetic_ms.max(now_ms);
                    let admitted = barrier.admit_key_event(EventProvenance::SyntheticSoftware, "d", true, now_ms);
                    prop_assert!(admitted.is_none());
                }
                BarrierTransition::IncomingSyntheticHid { dt_ms } => {
                    now_ms += u64::from(dt_ms);
                    last_synthetic_ms = last_synthetic_ms.max(now_ms);
                    let admitted = barrier.admit_key_event(EventProvenance::SyntheticHidAdapter, "d", true, now_ms);
                    prop_assert!(admitted.is_none());
                }
                BarrierTransition::IncomingSpoofedHuman { dt_ms } => {
                    now_ms += u64::from(dt_ms);
                    let admitted = barrier.admit_key_event(EventProvenance::HumanPhysical { device_handle: 0 }, "a", true, now_ms);
                    prop_assert!(admitted.is_none());
                }
                BarrierTransition::IncomingRealHuman { dt_ms } => {
                    now_ms += u64::from(dt_ms);
                    if ref_draining && now_ms.saturating_sub(last_synthetic_ms) >= DRAINING_WATCHDOG_MS {
                        ref_draining = false;
                        ref_in_flight = 0;
                    }
                    let cooldown_blocked = last_synthetic_ms > 0
                        && now_ms.saturating_sub(last_synthetic_ms) < POST_SYNTHETIC_COOLDOWN_MS;
                    let should_admit = !ref_armed && !ref_draining && !cooldown_blocked;
                    let admitted = barrier.admit_key_event(EventProvenance::HumanPhysical { device_handle: 42 }, "w", true, now_ms);
                    prop_assert_eq!(admitted.is_some(), should_admit);
                    if should_admit {
                        prop_assert_eq!(barrier.state(), CollectorGateState::HumanCollectable);
                    }
                }
            }
        }
    }
}
