//! Official `proptest` Reference-Model Stateful Tests for Desktop Runner & Contract Invariants.

use adaptive_runner_desktop_lib::authority::AuthorityState;
use adaptive_runner_desktop_lib::habit_profiler::HabitProfilerService;
use adaptive_runner_desktop_lib::motor::{HabitCalibration, HumanMotorEngine};
use adaptive_runner_desktop_lib::runner::{RunnerRuntime, TargetMode};
use proptest::prelude::*;
use std::sync::Arc;
use tempfile::TempDir;

#[derive(Debug, Clone)]
enum DesktopTransition {
    SelectVirtual,
    SelectWindowsUnconfirmed,
    SelectWindowsConfirmed,
    Start,
    Pause,
    ToggleAutoPause(bool),
    CadenceTick { dwell_ms: u16, interval_ms: u16 },
}

fn desktop_transition_strategy() -> impl Strategy<Value = DesktopTransition> {
    prop_oneof![
        3 => Just(DesktopTransition::SelectVirtual),
        3 => Just(DesktopTransition::SelectWindowsUnconfirmed),
        2 => Just(DesktopTransition::SelectWindowsConfirmed),
        3 => Just(DesktopTransition::Start),
        4 => Just(DesktopTransition::Pause),
        2 => any::<bool>().prop_map(DesktopTransition::ToggleAutoPause),
        4 => (20u16..300, 50u16..1500).prop_map(|(dwell_ms, interval_ms)| {
            DesktopTransition::CadenceTick { dwell_ms, interval_ms }
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn desktop_runner_and_profiler_uphold_state_transition_contract(
        transitions in prop::collection::vec(desktop_transition_strategy(), 1..30)
    ) {
        let dir = TempDir::new().unwrap();
        let profiler = Arc::new(HabitProfilerService::initialize(dir.path()));
        profiler.set_enabled(false);
        profiler.set_logging_enabled(false);

        let motor = HumanMotorEngine::new(HabitCalibration::default(), 2026);
        let runtime = RunnerRuntime::new(motor);
        runtime.set_habit_profiler(Arc::clone(&profiler));

        let mut ref_is_windows = false;
        let mut ref_confirmed = true;

        for tr in transitions {
            match tr {
                DesktopTransition::SelectVirtual => {
                    runtime.pause();
                    let _ = runtime.configure_target(
                        TargetMode::Virtual,
                        "Sandbox (Virtual)".into(),
                        true,
                    );
                    ref_is_windows = false;
                    ref_confirmed = true;
                }
                DesktopTransition::SelectWindowsUnconfirmed => {
                    runtime.pause();
                    let _ = runtime.configure_target(
                        TargetMode::Windows,
                        "Notepad".into(),
                        false,
                    );
                    ref_is_windows = true;
                    ref_confirmed = false;
                }
                DesktopTransition::SelectWindowsConfirmed => {
                    runtime.pause();
                    let _ = runtime.configure_target(
                        TargetMode::Windows,
                        "Notepad".into(),
                        true,
                    );
                    ref_is_windows = true;
                    ref_confirmed = true;
                }
                DesktopTransition::Start => {
                    let res = runtime.start();
                    if ref_is_windows && !ref_confirmed {
                        // Unconfirmed Windows target MUST fail closed and never arm.
                        prop_assert!(res.is_err());
                        prop_assert_ne!(runtime.authority.state(), AuthorityState::Armed);
                    }
                    runtime.pause();
                }
                DesktopTransition::Pause => {
                    runtime.pause();
                    prop_assert_eq!(runtime.authority.state(), AuthorityState::Disarmed);
                }
                DesktopTransition::ToggleAutoPause(flag) => {
                    runtime.set_auto_pause_on_human_input(flag);
                    prop_assert_eq!(runtime.auto_pause_on_human_input(), flag);
                }
                DesktopTransition::CadenceTick { dwell_ms, interval_ms } => {
                    profiler.record_cadence_observation(u32::from(dwell_ms), u32::from(interval_ms));
                }
            }

            // Contract Invariant: synthetic Runner cadence ticks NEVER pollute human `.arlog`.
            prop_assert_eq!(profiler.cadence_series(120).log_stats.record_count, 0);
        }

        runtime.pause();
    }
}
