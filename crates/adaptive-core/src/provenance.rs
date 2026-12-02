//! Phase 17 (T1): Deterministic Input Provenance & 4-State Anti-Contamination Barrier.
//!
//! Structurally prevents synthetic outputs (Win32 `SendInput` and USB HID hardware adapter)
//! from ever contaminating `HabitProfilerService` human training data:
//! - Compile-time isolation via `VerifiedHumanInput` newtype (private inner constructor).
//! - 4-state lifecycle barrier: `Armed -> Draining -> DisarmedClean -> HumanCollectable`
//!   enforcing residual `KeyUp` drain + `>= 500 ms` post-synthetic cooldown.

use serde::{Deserialize, Serialize};

pub const POST_SYNTHETIC_COOLDOWN_MS: u64 = 500;
pub const DRAINING_WATCHDOG_MS: u64 = 1500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventProvenance {
    /// Verified physical hardware device (`hDevice != 0`, not in HID adapter handle set, `LLKHF_INJECTED == 0`).
    HumanPhysical { device_handle: isize },
    /// Software-injected event (`SendInput`, `LLKHF_INJECTED != 0`, or `RUNNER_MAGIC_EXTRA_INFO`).
    SyntheticSoftware,
    /// Hardware USB HID adapter output matched by `RawInputGuard` adapter handle set.
    SyntheticHidAdapter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectorGateState {
    /// Runner is actively armed; all collector ingestion is blocked.
    Armed,
    /// Runner disarmed, draining residual in-flight synthetic KeyUp events.
    Draining,
    /// All synthetic keys released; waiting for `>= 500 ms` cooldown barrier.
    DisarmedClean,
    /// Clean idle state; `HumanPhysical` events may be admitted as `VerifiedHumanInput`.
    HumanCollectable,
}

/// Compile-time isolated newtype that can ONLY be constructed by `ProvenanceBarrier::admit_key_event`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedHumanInput {
    key: String,
    pressed: bool,
    time_ms: u64,
    after_gap: bool,
}

impl VerifiedHumanInput {
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn pressed(&self) -> bool {
        self.pressed
    }

    pub fn time_ms(&self) -> u64 {
        self.time_ms
    }

    /// True if a synthetic burst or dropped event occurred since the previous verified human key,
    /// instructing the profiler to reset digraph pairing so flight times are never polluted.
    pub fn after_gap(&self) -> bool {
        self.after_gap
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProvenanceStats {
    pub admitted_human_events: u64,
    pub rejected_synthetic_software: u64,
    pub rejected_synthetic_hid: u64,
    pub rejected_during_armed_or_cooldown: u64,
    pub digraph_gaps_marked: u64,
}

#[derive(Debug, Clone)]
pub struct ProvenanceBarrier {
    state: CollectorGateState,
    in_flight_synthetic_keys: u32,
    last_synthetic_ms: u64,
    cooldown_ms: u64,
    pending_gap: bool,
    pub stats: ProvenanceStats,
}

impl Default for ProvenanceBarrier {
    fn default() -> Self {
        Self::new(POST_SYNTHETIC_COOLDOWN_MS)
    }
}

impl ProvenanceBarrier {
    pub fn new(cooldown_ms: u64) -> Self {
        Self {
            state: CollectorGateState::HumanCollectable,
            in_flight_synthetic_keys: 0,
            last_synthetic_ms: 0,
            cooldown_ms,
            pending_gap: false,
            stats: ProvenanceStats::default(),
        }
    }

    pub fn state(&self) -> CollectorGateState {
        self.state
    }

    /// Computes effective gate state at `now_ms`, automatically advancing expired
    /// `DisarmedClean` cooldowns and recovering wedged `Draining` states past `DRAINING_WATCHDOG_MS`.
    pub fn effective_state(&self, now_ms: u64) -> CollectorGateState {
        match self.state {
            CollectorGateState::Armed => CollectorGateState::Armed,
            CollectorGateState::Draining => {
                if now_ms.saturating_sub(self.last_synthetic_ms) >= DRAINING_WATCHDOG_MS {
                    CollectorGateState::HumanCollectable
                } else {
                    CollectorGateState::Draining
                }
            }
            CollectorGateState::DisarmedClean => {
                if now_ms.saturating_sub(self.last_synthetic_ms) >= self.cooldown_ms {
                    CollectorGateState::HumanCollectable
                } else {
                    CollectorGateState::DisarmedClean
                }
            }
            CollectorGateState::HumanCollectable => CollectorGateState::HumanCollectable,
        }
    }

    pub fn on_runner_armed(&mut self, now_ms: u64) {
        self.state = CollectorGateState::Armed;
        self.last_synthetic_ms = self.last_synthetic_ms.max(now_ms);
        self.mark_gap();
    }

    pub fn on_synthetic_key_down(&mut self, now_ms: u64) {
        self.in_flight_synthetic_keys = self.in_flight_synthetic_keys.saturating_add(1);
        self.last_synthetic_ms = self.last_synthetic_ms.max(now_ms);
        self.mark_gap();
    }

    pub fn on_synthetic_key_up(&mut self, now_ms: u64) {
        self.in_flight_synthetic_keys = self.in_flight_synthetic_keys.saturating_sub(1);
        self.last_synthetic_ms = self.last_synthetic_ms.max(now_ms);
        if self.state == CollectorGateState::Draining && self.in_flight_synthetic_keys == 0 {
            self.state = CollectorGateState::DisarmedClean;
        }
        self.mark_gap();
    }

    pub fn on_runner_disarmed(&mut self, now_ms: u64) {
        self.last_synthetic_ms = self.last_synthetic_ms.max(now_ms);
        self.state = if self.in_flight_synthetic_keys > 0 {
            CollectorGateState::Draining
        } else {
            CollectorGateState::DisarmedClean
        };
        self.mark_gap();
    }

    pub fn on_emergency_release_all(&mut self, now_ms: u64) {
        self.in_flight_synthetic_keys = 0;
        self.last_synthetic_ms = self.last_synthetic_ms.max(now_ms);
        self.state = CollectorGateState::DisarmedClean;
        self.mark_gap();
    }

    pub fn mark_gap(&mut self) {
        if !self.pending_gap {
            self.pending_gap = true;
            self.stats.digraph_gaps_marked += 1;
        }
    }

    /// Evaluates an incoming key event and returns `Some(VerifiedHumanInput)` ONLY when:
    /// 1. Provenance is `EventProvenance::HumanPhysical { device_handle != 0 }`
    /// 2. Runner is neither `Armed` nor `Draining`
    /// 3. At least `cooldown_ms` (>= 500 ms) has elapsed since the last synthetic output
    pub fn admit_key_event(
        &mut self,
        provenance: EventProvenance,
        key: &str,
        pressed: bool,
        now_ms: u64,
    ) -> Option<VerifiedHumanInput> {
        match provenance {
            EventProvenance::SyntheticSoftware => {
                self.stats.rejected_synthetic_software += 1;
                self.last_synthetic_ms = self.last_synthetic_ms.max(now_ms);
                self.mark_gap();
                return None;
            }
            EventProvenance::SyntheticHidAdapter => {
                self.stats.rejected_synthetic_hid += 1;
                self.last_synthetic_ms = self.last_synthetic_ms.max(now_ms);
                self.mark_gap();
                return None;
            }
            EventProvenance::HumanPhysical { device_handle } => {
                if device_handle == 0 {
                    self.stats.rejected_synthetic_software += 1;
                    self.mark_gap();
                    return None;
                }
            }
        }

        if self.state == CollectorGateState::Draining
            && now_ms.saturating_sub(self.last_synthetic_ms) >= DRAINING_WATCHDOG_MS
        {
            self.in_flight_synthetic_keys = 0;
            self.state = CollectorGateState::DisarmedClean;
        }

        match self.state {
            CollectorGateState::Armed | CollectorGateState::Draining => {
                self.stats.rejected_during_armed_or_cooldown += 1;
                self.mark_gap();
                return None;
            }
            CollectorGateState::DisarmedClean => {
                if now_ms.saturating_sub(self.last_synthetic_ms) < self.cooldown_ms {
                    self.stats.rejected_during_armed_or_cooldown += 1;
                    self.mark_gap();
                    return None;
                }
                self.state = CollectorGateState::HumanCollectable;
            }
            CollectorGateState::HumanCollectable => {
                if self.last_synthetic_ms > 0
                    && now_ms.saturating_sub(self.last_synthetic_ms) < self.cooldown_ms
                {
                    self.stats.rejected_during_armed_or_cooldown += 1;
                    self.mark_gap();
                    return None;
                }
            }
        }

        let after_gap = self.pending_gap;
        self.pending_gap = false;
        self.stats.admitted_human_events += 1;
        Some(VerifiedHumanInput {
            key: key.to_string(),
            pressed,
            time_ms: now_ms,
            after_gap,
        })
    }

    /// Phase 21 (RT-03): Gates global mouse events through the exact same 4-state
    /// provenance barrier & 500 ms cooldown as keyboard events (0% mouse self-contamination).
    pub fn admit_mouse_event(&mut self, provenance: EventProvenance, now_ms: u64) -> bool {
        self.admit_key_event(provenance, "__mouse__", true, now_ms)
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn barrier_blocks_sendinput_hid_and_cooldown_window_with_zero_contamination() {
        let mut barrier = ProvenanceBarrier::default();
        let human = EventProvenance::HumanPhysical { device_handle: 42 };

        // Idle start -> human input admitted immediately.
        let ok0 = barrier.admit_key_event(human, "a", true, 1000);
        assert!(ok0.is_some());
        assert!(!ok0.unwrap().after_gap());

        // Arm runner and emit synthetic software + USB HID events.
        barrier.on_runner_armed(2000);
        barrier.on_synthetic_key_down(2010);
        assert!(barrier.admit_key_event(EventProvenance::SyntheticSoftware, "d", true, 2015).is_none());
        assert!(barrier.admit_key_event(EventProvenance::SyntheticHidAdapter, "d", true, 2020).is_none());
        assert!(barrier.admit_key_event(human, "w", true, 2030).is_none());

        // Disarm while synthetic key still held -> Draining blocks everything.
        barrier.on_runner_disarmed(2050);
        assert_eq!(barrier.state(), CollectorGateState::Draining);
        assert!(barrier.admit_key_event(human, "w", false, 2060).is_none());

        // Residual KeyUp drains -> DisarmedClean, still blocked for < 500ms.
        barrier.on_synthetic_key_up(2100);
        assert_eq!(barrier.state(), CollectorGateState::DisarmedClean);
        assert!(barrier.admit_key_event(human, "s", true, 2599).is_none());

        // At >= 500ms after last synthetic event -> HumanCollectable with after_gap=true.
        let ok1 = barrier.admit_key_event(human, "s", true, 2600).unwrap();
        assert_eq!(barrier.state(), CollectorGateState::HumanCollectable);
        assert!(ok1.after_gap());
        assert_eq!(barrier.stats.admitted_human_events, 2);
        assert_eq!(barrier.stats.rejected_synthetic_software, 1);
        assert_eq!(barrier.stats.rejected_synthetic_hid, 1);
    }

    #[test]
    fn draining_watchdog_recovers_when_synthetic_key_up_is_lost() {
        let mut barrier = ProvenanceBarrier::default();
        let human = EventProvenance::HumanPhysical { device_handle: 7 };

        barrier.on_runner_armed(1000);
        barrier.on_synthetic_key_down(1010);
        barrier.on_runner_disarmed(1050);
        assert_eq!(barrier.state(), CollectorGateState::Draining);

        // Before DRAINING_WATCHDOG_MS (1500ms) since last_synthetic_ms (1050), stays Draining & blocks.
        assert_eq!(barrier.effective_state(2549), CollectorGateState::Draining);
        assert!(barrier.admit_key_event(human, "a", true, 2549).is_none());

        // At >= DRAINING_WATCHDOG_MS (1050 + 1500 = 2550), watchdog recovers and admits human input with gap.
        assert_eq!(barrier.effective_state(2550), CollectorGateState::HumanCollectable);
        let ok = barrier.admit_key_event(human, "a", true, 2550).unwrap();
        assert!(ok.after_gap());
        assert_eq!(barrier.state(), CollectorGateState::HumanCollectable);
    }

    #[test]
    fn zero_device_handle_human_event_rejected_fail_closed() {
        let mut barrier = ProvenanceBarrier::default();
        let spoofed = EventProvenance::HumanPhysical { device_handle: 0 };
        assert!(barrier.admit_key_event(spoofed, "d", true, 1000).is_none());
        assert!(!barrier.admit_mouse_event(spoofed, 1010));
        assert_eq!(barrier.stats.admitted_human_events, 0);
        assert_eq!(barrier.stats.rejected_synthetic_software, 2);
    }

    #[test]
    fn mouse_events_blocked_during_armed_and_cooldown_then_admitted() {
        let mut barrier = ProvenanceBarrier::default();
        let human = EventProvenance::HumanPhysical { device_handle: 99 };

        assert!(barrier.admit_mouse_event(human, 1000));
        barrier.on_runner_armed(2000);
        assert!(!barrier.admit_mouse_event(human, 2010));
        assert!(!barrier.admit_mouse_event(EventProvenance::SyntheticSoftware, 2020));
        assert!(!barrier.admit_mouse_event(EventProvenance::SyntheticHidAdapter, 2030));

        barrier.on_runner_disarmed(2100);
        assert!(!barrier.admit_mouse_event(human, 2599));
        assert!(barrier.admit_mouse_event(human, 2600));
        assert_eq!(barrier.stats.admitted_human_events, 2);
        assert_eq!(barrier.stats.rejected_synthetic_software, 1);
        assert_eq!(barrier.stats.rejected_synthetic_hid, 1);
    }

    #[test]
    fn emergency_release_clears_in_flight_synthetic_keys_and_enforces_cooldown() {
        let mut barrier = ProvenanceBarrier::default();
        let human = EventProvenance::HumanPhysical { device_handle: 11 };

        barrier.on_runner_armed(1000);
        barrier.on_synthetic_key_down(1010);
        barrier.on_synthetic_key_down(1020);
        barrier.on_emergency_release_all(1050);
        assert_eq!(barrier.state(), CollectorGateState::DisarmedClean);

        assert!(barrier.admit_key_event(human, "q", true, 1549).is_none());
        let ok = barrier.admit_key_event(human, "q", true, 1550).unwrap();
        assert!(ok.after_gap());
        assert_eq!(barrier.state(), CollectorGateState::HumanCollectable);
    }
}
