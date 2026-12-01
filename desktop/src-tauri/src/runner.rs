//! Live background runtime scheduler connecting behavior rules,
//! HumanMotorEngine timing, AuthorizedWindowController safety gate,
//! Win32/native-io physical key dispatch, and real-time UI event emission.

use crate::authority::{AuthorityState, ControlAuthority};
use crate::integrity::{BenchmarkReport, CircuitBreaker, IntegrityCritic, IntegrityTelemetry};
use crate::motor::{qwerty_distance, HumanMotorEngine};
#[cfg(target_os = "windows")]
use crate::rules::key_to_vk;
use crate::rules::{
    compare_operator, normalize_key_name, vk_to_key_name, BehaviorEffect, BehaviorGuard,
    BehaviorRule, InputRule, KeymapConfig, PoolFullPolicy, PoolRetriggerPolicy, RuleTrigger,
    STATE_DIM,
};
use crate::telemetry_adapter::HubTelemetryFrame;
use crate::vision_adapter::{GateDecision, SafetyGateAdapter};
#[cfg(target_os = "windows")]
use crate::win32_io::AuthorizedWindowController;
use crate::win32_io::{
    ActionKind, ControllerAdapter, IoError, KinematicAction, VirtualSandboxAdapter,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

static MONOTONIC_EPOCH: OnceLock<Instant> = OnceLock::new();

/// Phase 21 (RT-13): Process-monotonic clock in seconds (immune to Windows W32Time NTP/DST steps).
pub fn monotonic_secs() -> f64 {
    MONOTONIC_EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// Phase 21 (RT-13): Process-monotonic clock in milliseconds (starts at >= 1_000 ms).
pub fn monotonic_ms() -> u64 {
    1_000u64.saturating_add(MONOTONIC_EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64)
}
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_RECENT_EVENTS: usize = 24;
const MAX_TELEMETRY_WINDOW: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutedKeyEvent {
    pub id: String,
    pub key: String,
    pub dwell_ms: u32,
    pub interval_ms: u32,
    pub target: String,
    pub is_virtual: bool,
    pub timestamp_ms: u64,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetMode {
    Virtual,
    Windows,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetSelection {
    pub mode: TargetMode,
    pub title: String,
    pub confirmed: bool,
}

impl Default for TargetSelection {
    fn default() -> Self {
        Self {
            mode: TargetMode::Virtual,
            title: "Sandbox (Virtual)".to_string(),
            confirmed: false,
        }
    }
}

pub type DispatchObserver = Arc<dyn Fn(&ExecutedKeyEvent) + Send + Sync>;
pub type StateObserver = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchSource {
    BehaviorRule,
    InputRule(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimerSlot {
    pub slot_key: String,
    pub started_at: Duration,
    pub expires_at: Duration,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BehaviorStepOutput {
    pub fired_rule_ids: Vec<String>,
    pub dispatched_keys: Vec<String>,
    pub suppressed_by_window: bool,
}

#[derive(Debug, Default)]
pub struct BehaviorEngine {
    pub vars: BTreeMap<String, f64>,
    pub pools: BTreeMap<String, Vec<TimerSlot>>,
    pub open_windows: BTreeMap<String, Duration>,
    last_interval_fire: BTreeMap<String, Duration>,
    rng_state: u64,
}

impl BehaviorEngine {
    pub fn sync_keymap(&mut self, km: &KeymapConfig) {
        self.vars
            .retain(|k, _| km.state_vars.iter().any(|v| v.name == *k));
        for var in &km.state_vars {
            self.vars.entry(var.name.clone()).or_insert(var.initial);
        }
        self.pools
            .retain(|k, _| km.timer_pools.iter().any(|p| p.id == *k));
        for pool in &km.timer_pools {
            self.pools.entry(pool.id.clone()).or_default();
        }
        self.open_windows
            .retain(|k, _| km.reaction_windows.iter().any(|w| w.id == *k));
    }

    pub fn reset_run_timers(&mut self) {
        self.last_interval_fire.clear();
        for slots in self.pools.values_mut() {
            slots.clear();
        }
        self.open_windows.clear();
        if self.rng_state == 0 {
            self.rng_state = now_millis() ^ 0x9E37_79B9_7F4A_7C15;
        }
    }

    fn next_random_usize(&mut self, len: usize) -> usize {
        if len <= 1 {
            return 0;
        }
        if self.rng_state == 0 {
            self.rng_state = now_millis() ^ 0x9E37_79B9_7F4A_7C15;
        }
        self.rng_state = self.rng_state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng_state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z as usize) % len
    }

    pub fn step(
        &mut self,
        km: &KeymapConfig,
        now: Duration,
        incoming_key: Option<&str>,
        signals: Option<&BTreeMap<String, f64>>,
    ) -> BehaviorStepOutput {
        self.step_with_motor(km, now, incoming_key, signals, None)
    }

    pub fn step_with_motor(
        &mut self,
        km: &KeymapConfig,
        now: Duration,
        incoming_key: Option<&str>,
        signals: Option<&BTreeMap<String, f64>>,
        mut motor: Option<&mut HumanMotorEngine>,
    ) -> BehaviorStepOutput {
        self.sync_keymap(km);
        let mut out = BehaviorStepOutput::default();

        // 1. Prune expired reaction windows.
        self.open_windows.retain(|_, exp| *exp > now);

        // 2. Prune expired timer slots and track pools that expired this tick.
        let mut expired_pools = BTreeSet::new();
        for (pool_id, slots) in &mut self.pools {
            let before = slots.len();
            slots.retain(|s| s.expires_at > now);
            if slots.len() < before {
                expired_pools.insert(pool_id.clone());
            }
        }

        let normalized_in = incoming_key.and_then(|k| normalize_key_name(k).ok());
        let mut consumed_key = false;

        // 3. Evaluate behavior rules ordered by descending priority (stable).
        // Snapshot state variables before the tick so CycleVar/SetVar in one rule does not
        // cascade into sibling OnInterval rules within the exact same millisecond.
        let vars_snapshot = self.vars.clone();
        let mut ordered: Vec<&BehaviorRule> = km.behavior_rules.iter().collect();
        ordered.sort_by(|a, b| b.priority.cmp(&a.priority));

        for rule in ordered {
            if consumed_key && matches!(rule.trigger, RuleTrigger::OnKey { .. }) {
                continue;
            }
            if !self.trigger_matches(
                &rule.trigger,
                &rule.id,
                now,
                normalized_in.as_deref(),
                &expired_pools,
                signals,
            ) {
                continue;
            }
            if !self.guards_match(&rule.guards, &vars_snapshot, now) {
                continue;
            }

            out.fired_rule_ids.push(rule.id.clone());
            if let RuleTrigger::OnInterval { .. } = rule.trigger {
                self.last_interval_fire.insert(rule.id.clone(), now);
            }

            for effect in &rule.effects {
                match effect {
                    BehaviorEffect::CycleVar {
                        var,
                        min,
                        max,
                        step,
                    } => {
                        let cur = self.vars.get(var).copied().unwrap_or(*min as f64).round() as i128;
                        let min128 = i128::from(*min);
                        let max128 = i128::from(*max);
                        let step128 = i128::from(*step);
                        let span = max128 - min128 + 1;
                        let next = if span <= 0 {
                            min128
                        } else {
                            let offset = (cur - min128 + step128).rem_euclid(span);
                            min128 + offset
                        };
                        self.vars.insert(var.clone(), next as f64);
                    }
                    BehaviorEffect::SetVar { var, value } => {
                        if value.is_finite() {
                            self.vars.insert(var.clone(), *value);
                        }
                    }
                    BehaviorEffect::AddVar { var, delta } => {
                        let cur = self.vars.get(var).copied().unwrap_or(0.0);
                        let updated = cur + delta;
                        if updated.is_finite() {
                            self.vars.insert(var.clone(), updated);
                        }
                    }
                    BehaviorEffect::TriggerPool {
                        pool_id,
                        key_by_var,
                    } => {
                        self.apply_trigger_pool(km, pool_id, key_by_var.as_deref(), now);
                    }
                    BehaviorEffect::OpenWindow { window_id } => {
                        if let Some(def) = km.reaction_windows.iter().find(|w| w.id == *window_id) {
                            let dur = Duration::from_secs_f64(def.duration_seconds);
                            self.open_windows.insert(window_id.clone(), now + dur);
                        }
                    }
                    BehaviorEffect::CancelWindow { window_id } => {
                        if self.open_windows.remove(window_id).is_some() {
                            out.suppressed_by_window = true;
                            if let Some(def) =
                                km.reaction_windows.iter().find(|w| w.id == *window_id)
                            {
                                if def.suppress_target_on_cancel {
                                    consumed_key = true;
                                }
                            }
                        }
                    }
                    BehaviorEffect::DispatchKeys { keys } => {
                        out.dispatched_keys.extend(keys.iter().cloned());
                    }
                    BehaviorEffect::DispatchRandomKey { keys } => {
                        if !keys.is_empty() {
                            let chosen = if let Some(ref mut m) = motor {
                                m.choose_human_weighted_key(keys)
                            } else {
                                let idx = self.next_random_usize(keys.len());
                                Some(keys[idx].clone())
                            };
                            if let Some(k) = chosen {
                                out.dispatched_keys.push(k);
                            }
                        }
                    }
                }
            }
        }

        // 4. Fallback: if any open reaction window matches incoming_key directly via cancel_keys
        //    without an explicit cancel BehaviorRule, close it and mark suppressed.
        if !consumed_key {
            if let Some(ref key) = normalized_in {
                let mut to_close = Vec::new();
                for w in &km.reaction_windows {
                    if self.open_windows.contains_key(&w.id)
                        && w.cancel_keys.iter().any(|ck| ck == key)
                    {
                        to_close.push((w.id.clone(), w.suppress_target_on_cancel));
                    }
                }
                for (wid, suppress) in to_close {
                    self.open_windows.remove(&wid);
                    if suppress {
                        out.suppressed_by_window = true;
                    }
                }
            }
        }

        out
    }

    fn trigger_matches(
        &self,
        trigger: &RuleTrigger,
        rule_id: &str,
        now: Duration,
        incoming_key: Option<&str>,
        expired_pools: &BTreeSet<String>,
        signals: Option<&BTreeMap<String, f64>>,
    ) -> bool {
        match trigger {
            RuleTrigger::OnKey { key } => incoming_key == Some(key.as_str()),
            RuleTrigger::OnInterval { seconds } => {
                let elapsed = self
                    .last_interval_fire
                    .get(rule_id)
                    .map(|prev| now.saturating_sub(*prev).as_secs_f64())
                    .unwrap_or(f64::INFINITY);
                elapsed >= *seconds
            }
            RuleTrigger::OnTimerExpire { pool_id } => expired_pools.contains(pool_id),
            RuleTrigger::OnSignal {
                signal,
                operator,
                value,
            } => signals
                .and_then(|s| s.get(signal))
                .map(|v| compare_operator(operator, *v, *value))
                .unwrap_or(false),
        }
    }

    fn guards_match(
        &self,
        guards: &[BehaviorGuard],
        vars_snapshot: &BTreeMap<String, f64>,
        now: Duration,
    ) -> bool {
        for guard in guards {
            let ok = match guard {
                BehaviorGuard::VarCompare {
                    var,
                    operator,
                    value,
                } => {
                    let cur = vars_snapshot.get(var).copied().unwrap_or(0.0);
                    compare_operator(operator, cur, *value)
                }
                BehaviorGuard::WindowOpen { window_id } => self
                    .open_windows
                    .get(window_id)
                    .map(|exp| *exp > now)
                    .unwrap_or(false),
                BehaviorGuard::WindowClosed { window_id } => !self
                    .open_windows
                    .get(window_id)
                    .map(|exp| *exp > now)
                    .unwrap_or(false),
                BehaviorGuard::PoolActiveCount {
                    pool_id,
                    operator,
                    value,
                } => {
                    let count = self.pools.get(pool_id).map(|s| s.len()).unwrap_or(0) as f64;
                    compare_operator(operator, count, *value as f64)
                }
            };
            if !ok {
                return false;
            }
        }
        true
    }

    fn apply_trigger_pool(
        &mut self,
        km: &KeymapConfig,
        pool_id: &str,
        key_by_var: Option<&str>,
        now: Duration,
    ) {
        let Some(def) = km.timer_pools.iter().find(|p| p.id == pool_id) else {
            return;
        };
        let dur = Duration::from_secs_f64(def.duration_seconds);
        let slot_key = match key_by_var {
            Some(var) => {
                let v = self.vars.get(var).copied().unwrap_or(0.0);
                if (v - v.round()).abs() < 1e-9 {
                    format!("{}", v.round() as i64)
                } else {
                    format!("{v}")
                }
            }
            None => "default".to_string(),
        };

        let slots = self.pools.entry(pool_id.to_string()).or_default();
        match def.on_retrigger {
            PoolRetriggerPolicy::RelocateKeepExpiry => {
                if let Some(first) = slots.first_mut() {
                    // Keep original expiry timestamp while moving placement to current position.
                    first.slot_key = slot_key;
                } else {
                    slots.push(TimerSlot {
                        slot_key,
                        started_at: now,
                        expires_at: now + dur,
                    });
                }
            }
            PoolRetriggerPolicy::ResetAll => {
                slots.clear();
                slots.push(TimerSlot {
                    slot_key,
                    started_at: now,
                    expires_at: now + dur,
                });
            }
            PoolRetriggerPolicy::AddOrFullPolicy => {
                if slots.len() < def.max_slots {
                    slots.push(TimerSlot {
                        slot_key,
                        started_at: now,
                        expires_at: now + dur,
                    });
                } else {
                    match def.on_full {
                        PoolFullPolicy::RefreshOldest => {
                            if let Some((idx, _)) =
                                slots.iter().enumerate().min_by_key(|(_, s)| s.started_at)
                            {
                                slots[idx] = TimerSlot {
                                    slot_key,
                                    started_at: now,
                                    expires_at: now + dur,
                                };
                            }
                        }
                        PoolFullPolicy::DropOldest => {
                            if let Some((idx, _)) =
                                slots.iter().enumerate().min_by_key(|(_, s)| s.started_at)
                            {
                                slots.remove(idx);
                            }
                            slots.push(TimerSlot {
                                slot_key,
                                started_at: now,
                                expires_at: now + dur,
                            });
                        }
                        PoolFullPolicy::Reject => {}
                    }
                }
            }
        }
    }
}

pub struct RunnerRuntime {
    pub authority: ControlAuthority,
    pub pressed_ledger: Arc<crate::motor_v3::PressedKeyLedger>,
    pub event_timeline: Mutex<crate::motor_v3::EventTimelineScheduler>,
    pub breaker: CircuitBreaker,
    pub critic: IntegrityCritic,
    pub sandbox: VirtualSandboxAdapter,
    pub motor: Arc<Mutex<HumanMotorEngine>>,
    pub target: Mutex<TargetSelection>,
    pub active_keymap: Mutex<KeymapConfig>,
    pub behavior_engine: Mutex<BehaviorEngine>,
    pub state_vector: Mutex<[f64; STATE_DIM]>,
    pub last_status_detail: Mutex<String>,
    pub last_benchmark_report: Mutex<Option<BenchmarkReport>>,
    pub waiting_for_focus: AtomicBool,
    auto_pause_on_human_input: AtomicBool,
    pub recent_events: Mutex<VecDeque<ExecutedKeyEvent>>,
    pub total_dispatched: AtomicUsize,
    pub safety_gate: Mutex<Option<Arc<dyn SafetyGateAdapter>>>,
    pub latest_signals: Mutex<BTreeMap<String, f64>>,
    pub hid_controller: Mutex<Option<Arc<crate::hid_bridge::SerialHidControllerAdapter>>>,
    pending_hook_keys: Mutex<VecDeque<String>>,
    worker_active: Arc<AtomicBool>,
    worker_handle: Mutex<Option<thread::JoinHandle<()>>>,
    observers: Mutex<(Option<DispatchObserver>, Option<StateObserver>)>,
    habit_profiler: Mutex<Option<Arc<crate::habit_profiler::HabitProfilerService>>>,
    #[cfg(target_os = "windows")]
    hook_guard: Mutex<Option<crate::win32_io::win32_native::GlobalHookGuard>>,
    #[cfg(target_os = "windows")]
    raw_input_listener: Mutex<Option<crate::raw_input_guard::RawInputListenerGuard>>,
}

impl RunnerRuntime {
    pub fn new(motor: HumanMotorEngine) -> Arc<Self> {
        Arc::new(Self {
            authority: ControlAuthority::new(),
            pressed_ledger: Arc::new(crate::motor_v3::PressedKeyLedger::new()),
            event_timeline: Mutex::new(crate::motor_v3::EventTimelineScheduler::new()),
            breaker: CircuitBreaker::new(),
            critic: IntegrityCritic::default(),
            sandbox: VirtualSandboxAdapter::new(),
            motor: Arc::new(Mutex::new(motor)),
            target: Mutex::new(TargetSelection::default()),
            active_keymap: Mutex::new(KeymapConfig::default()),
            behavior_engine: Mutex::new(BehaviorEngine::default()),
            state_vector: Mutex::new([0.0; STATE_DIM]),
            last_status_detail: Mutex::new("Standby".to_string()),
            last_benchmark_report: Mutex::new(None),
            waiting_for_focus: AtomicBool::new(false),
            auto_pause_on_human_input: AtomicBool::new(true),
            recent_events: Mutex::new(VecDeque::with_capacity(MAX_RECENT_EVENTS)),
            total_dispatched: AtomicUsize::new(0),
            safety_gate: Mutex::new(None),
            latest_signals: Mutex::new(BTreeMap::new()),
            hid_controller: Mutex::new(None),
            pending_hook_keys: Mutex::new(VecDeque::with_capacity(16)),
            worker_active: Arc::new(AtomicBool::new(false)),
            worker_handle: Mutex::new(None),
            observers: Mutex::new((None, None)),
            habit_profiler: Mutex::new(None),
            #[cfg(target_os = "windows")]
            hook_guard: Mutex::new(None),
            #[cfg(target_os = "windows")]
            raw_input_listener: Mutex::new(None),
        })
    }

    pub fn set_safety_gate(&self, gate: Option<Arc<dyn SafetyGateAdapter>>) {
        *self.safety_gate.lock().unwrap_or_else(|e| e.into_inner()) = gate;
    }

    pub fn update_telemetry(&self, frame: HubTelemetryFrame) {
        *self
            .latest_signals
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = frame.signals;
    }

    pub fn latest_signals_snapshot(&self) -> BTreeMap<String, f64> {
        self.latest_signals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_observers(&self, on_dispatch: DispatchObserver, on_state: StateObserver) {
        let mut guard = self.observers.lock().unwrap_or_else(|e| e.into_inner());
        *guard = (Some(on_dispatch), Some(on_state));
    }

    pub fn motor_policy_stats(&self) -> crate::motor_onnx::PolicyObservabilityStats {
        self.motor
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .policy_stats()
    }

    pub fn set_habit_profiler(&self, profiler: Arc<crate::habit_profiler::HabitProfilerService>) {
        *self
            .habit_profiler
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(profiler);
    }

    pub fn set_auto_pause_on_human_input(&self, enabled: bool) {
        self.auto_pause_on_human_input
            .store(enabled, Ordering::Release);
    }

    pub fn auto_pause_on_human_input(&self) -> bool {
        self.auto_pause_on_human_input.load(Ordering::Acquire)
    }

    pub fn step_behavior_at(
        &self,
        now: Duration,
        incoming_key: Option<&str>,
        signals: Option<&BTreeMap<String, f64>>,
    ) -> BehaviorStepOutput {
        let km = self
            .active_keymap
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut engine = self
            .behavior_engine
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        engine.step(&km, now, incoming_key, signals)
    }

    pub fn update_keymap(&self, keymap: KeymapConfig) {
        {
            let mut engine = self
                .behavior_engine
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            engine.sync_keymap(&keymap);
        }
        #[cfg(target_os = "windows")]
        {
            let arm_vk = key_to_vk(&keymap.arm_toggle_key).unwrap_or(0x14);
            let shut_vk = key_to_vk(&keymap.shutdown_key).unwrap_or(0x13);
            if let Ok(guard) = self.hook_guard.lock() {
                if let Some(h) = guard.as_ref() {
                    h.set_hotkeys(arm_vk, shut_vk);
                }
            }
        }
        *self.active_keymap.lock().unwrap_or_else(|e| e.into_inner()) = keymap;
    }

    pub fn configure_target(
        &self,
        mode: TargetMode,
        title: String,
        confirmed: bool,
    ) -> Result<TargetSelection, String> {
        let clean_title = title.trim().to_string();
        if mode == TargetMode::Windows && clean_title.is_empty() {
            return Err("Windows 대상 창을 선택해 주세요.".into());
        }
        let sel = TargetSelection {
            mode,
            title: clean_title,
            confirmed,
        };
        *self.target.lock().unwrap_or_else(|e| e.into_inner()) = sel.clone();
        Ok(sel)
    }

    pub fn target_snapshot(&self) -> TargetSelection {
        self.target
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn status_detail(&self) -> String {
        self.last_status_detail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn benchmark_report(&self) -> Option<BenchmarkReport> {
        self.last_benchmark_report
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn recent_event_list(&self) -> Vec<ExecutedKeyEvent> {
        self.recent_events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    pub fn hooks_installed(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            return self
                .hook_guard
                .lock()
                .map(|g| g.as_ref().map(|h| h.is_installed()).unwrap_or(false))
                .unwrap_or(false);
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    }

    pub fn hid_link_status(&self) -> crate::hid_bridge::HidLinkStatus {
        let adapter = self
            .hid_controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(adapter) = adapter else {
            return crate::hid_bridge::HidLinkStatus {
                connected: false,
                detail: "Not connected".into(),
            };
        };
        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut status = adapter.status();
        #[cfg(target_os = "windows")]
        {
            let raw_ready = self
                .raw_input_listener
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|listener| listener.is_active())
                .unwrap_or(false);
            if status.connected && !raw_ready {
                status.connected = false;
                status.detail = "Serial connected · Raw Input unavailable".into();
            } else if raw_ready {
                status.detail = "USB HID · Raw Input isolated".into();
            }
        }
        status
    }

    #[cfg(target_os = "windows")]
    pub fn attach_hid_controller(
        self: &Arc<Self>,
        adapter: Arc<crate::hid_bridge::SerialHidControllerAdapter>,
        guard: crate::raw_input_guard::RawInputGuard,
    ) -> Result<(), String> {
        self.pause();
        if let Some(previous) = self
            .hid_controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = previous.emergency_release_all();
        }
        if let Some(listener) = self
            .raw_input_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            listener.stop();
        }
        crate::win32_io::win32_native::set_raw_input_attribution_active(false);
        adapter.ping().map_err(|error| error.to_string())?;
        let runtime = Arc::downgrade(self);
        let event_guard = guard.clone();
        let listener = crate::raw_input_guard::RawInputListenerGuard::start(move |event| {
            let Some(runtime) = runtime.upgrade() else {
                return;
            };
            runtime.handle_raw_input_event(event, &event_guard, monotonic_secs());
        })
        .map_err(|error| error.to_string())?;
        crate::win32_io::win32_native::set_raw_input_attribution_active(true);
        *self
            .hid_controller
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(adapter);
        *self
            .raw_input_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(listener);
        self.notify_state();
        Ok(())
    }

    #[cfg(target_os = "windows")]
    pub fn detach_hid_controller(&self) {
        self.pause();
        crate::win32_io::win32_native::set_raw_input_attribution_active(false);
        if let Some(listener) = self
            .raw_input_listener
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            listener.stop();
        }
        if let Some(adapter) = self
            .hid_controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = adapter.emergency_release_all();
        }
        self.notify_state();
    }

    #[cfg(not(target_os = "windows"))]
    pub fn attach_hid_controller(
        &self,
        _adapter: Arc<crate::hid_bridge::SerialHidControllerAdapter>,
        _guard: crate::raw_input_guard::RawInputGuard,
    ) -> Result<(), String> {
        Err("USB HID device attribution requires Windows Raw Input".into())
    }

    #[cfg(not(target_os = "windows"))]
    pub fn detach_hid_controller(&self) {
        self.hid_controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn handle_raw_input_event(
        &self,
        event: crate::raw_input_guard::RawInputEvent,
        guard: &crate::raw_input_guard::RawInputGuard,
        now_s: f64,
    ) {
        let crate::raw_input_guard::Attribution::HumanInput(virtual_key) = guard.classify(event)
        else {
            return;
        };
        let was_armed = self.authority.state() == AuthorityState::Armed;
        self.process_human_input(virtual_key, now_s);
        if was_armed && self.auto_pause_on_human_input.load(Ordering::Acquire) {
            let controller = self
                .hid_controller
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .cloned();
            if let Some(controller) = controller {
                let _ = controller.emergency_release_all();
            }
        }
    }

    pub fn install_global_hotkeys(self: &Arc<Self>) {
        #[cfg(target_os = "windows")]
        {
            let mut guard = self.hook_guard.lock().unwrap_or_else(|e| e.into_inner());
            if guard.is_some() {
                return;
            }
            let km = self
                .active_keymap
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let arm_vk = key_to_vk(&km.arm_toggle_key).unwrap_or(0x14);
            let shut_vk = key_to_vk(&km.shutdown_key).unwrap_or(0x13);
            let rt = Arc::clone(self);
            let hook = crate::win32_io::win32_native::spawn_global_input_monitor(
                arm_vk,
                shut_vk,
                move |signal| {
                    use crate::win32_io::win32_native::HookSignal;
                    match signal {
                        HookSignal::ArmToggle => {
                            if rt.authority.state() == AuthorityState::Armed {
                                rt.pause();
                            } else {
                                let _ = rt.start();
                            }
                        }
                        HookSignal::Shutdown => {
                            rt.pressed_ledger.trigger_abort();
                            let _ = rt.pressed_ledger.atomic_drain_all();
                            rt.event_timeline.lock().unwrap_or_else(|e| e.into_inner()).clear();
                            rt.pause();
                            *rt.last_status_detail
                                .lock()
                                .unwrap_or_else(|e| e.into_inner()) =
                                "Emergency stop (shutdown hotkey)".into();
                            rt.notify_state();
                        }
                        HookSignal::HumanInput(maybe_vk) => {
                            rt.process_human_input(maybe_vk, monotonic_secs());
                        }
                        HookSignal::HumanKeyHabit {
                            vk_code,
                            pressed,
                            time_ms,
                        } => {
                            if rt.authority.state() != AuthorityState::Armed {
                                let key_name = vk_to_key_name(vk_code as u16)
                                    .unwrap_or_else(|| format!("VK_{:02X}", vk_code & 0xFF));
                                {
                                    let prof = rt
                                        .habit_profiler
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .clone();
                                    if let Some(profiler) = prof {
                                        if let Some(cal) =
                                            profiler.admit_and_record_key_event(
                                                crate::provenance::EventProvenance::HumanPhysical { device_handle: 1 },
                                                &key_name,
                                                pressed,
                                                time_ms,
                                            )
                                        {
                                            let mut m = rt
                                                .motor
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner());
                                            m.update_calibration(cal);
                                        }
                                    }
                                }
                            }
                        }
                        HookSignal::HumanMouseHabit {
                            x,
                            y,
                            kind,
                            time_ms,
                        } => {
                            if rt.authority.state() != AuthorityState::Armed {
                                use crate::win32_io::win32_native::MouseHookKind;
                                let kind_code = match kind {
                                    MouseHookKind::Move => 0,
                                    MouseHookKind::LeftDown => 1,
                                    MouseHookKind::LeftUp => 2,
                                };
                                let prof = rt
                                    .habit_profiler
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .clone();
                                if let Some(profiler) = prof {
                                    if let Some(cal) = profiler.admit_and_record_mouse_event(
                                        crate::provenance::EventProvenance::HumanPhysical { device_handle: 1 },
                                        x,
                                        y,
                                        kind_code,
                                        time_ms,
                                    ) {
                                        let mut m = rt
                                            .motor
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner());
                                        m.update_calibration(cal);
                                    }
                                }
                            }
                        }
                    }
                },
            );
            *guard = Some(hook);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = self;
        }
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    fn process_human_input(&self, maybe_vk: Option<u32>, now: f64) {
        if let Some(vk) = maybe_vk {
            if let Some(kname) = vk_to_key_name(vk as u16) {
                let mut q = self
                    .pending_hook_keys
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if q.len() >= 16 {
                    q.pop_front();
                }
                q.push_back(kname);
            }
        }
        if !self.auto_pause_on_human_input.load(Ordering::Acquire) {
            return;
        }
        if self.authority.human_input(now) {
            *self
                .last_status_detail
                .lock()
                .unwrap_or_else(|e| e.into_inner()) =
                "Human override detected — paused 4.0s".into();
            self.notify_state();
        }
    }

    fn evaluate_safety_gate(&self) -> Option<GateDecision> {
        let gate = self
            .safety_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .cloned();
        gate.map(|adapter| adapter.evaluate_gate())
    }

    fn set_hook_armed(&self, armed: bool) {
        #[cfg(target_os = "windows")]
        if let Ok(guard) = self.hook_guard.lock() {
            if let Some(h) = guard.as_ref() {
                h.set_armed(armed);
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = armed;
    }

    pub fn start(self: &Arc<Self>) -> Result<(), String> {
        let target = self.target_snapshot();
        if target.mode == TargetMode::Windows
            && (!target.confirmed || target.title.trim().is_empty())
        {
            return Err(
                "Windows 창에 물리 키를 전송하려면 대상 창 선택 후 '실행 확인' 체크가 필요합니다."
                    .into(),
            );
        }
        let has_rules = {
            let km = self.active_keymap.lock().unwrap_or_else(|e| e.into_inner());
            !km.input_rules.is_empty() || !km.behavior_rules.is_empty()
        };
        if !has_rules {
            return Err("실행할 Behavior Rules가 없습니다. 먼저 우측 AI 채팅 또는 규칙 추가로 1개 이상 등록해 주세요.".into());
        }

        self.breaker.reset();
        *self
            .last_benchmark_report
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        self.waiting_for_focus.store(false, Ordering::Release);
        if self.authority.state() != AuthorityState::Armed {
            self.authority.fail_closed();
            self.authority.arm().map_err(|e| e.to_string())?;
        }
        // Only enable human-override mouse/key hook when targeting an external Windows app,
        // or keep hotkey watch always on while armed flag mirrors target safety.
        self.set_hook_armed(target.mode == TargetMode::Windows);
        if let Some(prof) = self.habit_profiler.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            prof.notify_runner_armed(monotonic_ms());
        }

        *self
            .last_status_detail
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = if target.mode == TargetMode::Windows {
            format!("Armed · {}", target.title)
        } else {
            "Running · Sandbox (Virtual)".into()
        };

        if !self.worker_active.swap(true, Ordering::AcqRel) {
            self.total_dispatched.store(0, Ordering::Release);
            let rt = Arc::clone(self);
            let handle = thread::Builder::new()
                .name("adaptive-runner-worker".into())
                .spawn(move || {
                    let _ = crate::rt_affinity::pin_current_thread_to_p_cores();
                    rt.run_loop();
                })
                .map_err(|e| format!("실행 스레드 시작 실패: {e}"))?;
            *self.worker_handle.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        }
        self.notify_state();
        Ok(())
    }

    fn disarm_and_notify_profiler(&self) {
        self.set_hook_armed(false);
        if let Some(prof) = self
            .habit_profiler
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            prof.notify_runner_disarmed(monotonic_ms());
        }
    }

    pub fn pause(&self) {
        self.authority.fail_closed();
        self.disarm_and_notify_profiler();
        self.waiting_for_focus.store(false, Ordering::Release);
        self.worker_active.store(false, Ordering::Release);
        *self
            .last_status_detail
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = "Standby".into();
        if let Some(handle) = self
            .worker_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = handle.join();
        }
        self.notify_state();
    }

    fn notify_dispatch(&self, event: &ExecutedKeyEvent) {
        if let Ok(guard) = self.observers.lock() {
            if let Some(cb) = guard.0.as_ref() {
                cb(event);
            }
        }
    }

    fn notify_state(&self) {
        if let Ok(guard) = self.observers.lock() {
            if let Some(cb) = guard.1.as_ref() {
                cb();
            }
        }
    }

    fn record_event(&self, event: ExecutedKeyEvent) {
        {
            let mut log = self.recent_events.lock().unwrap_or_else(|e| e.into_inner());
            if log.len() >= MAX_RECENT_EVENTS {
                log.pop_front();
            }
            log.push_back(event.clone());
        }
        self.notify_dispatch(&event);
    }

    fn run_loop(self: Arc<Self>) {
        #[cfg(target_os = "windows")]
        let windows_controller =
            crate::win32_io::win32_native::Win32SendInputController::with_motor(Arc::clone(
                &self.motor,
            ));
        #[cfg(all(not(target_os = "windows"), feature = "native-io"))]
        let cross_platform_controller = if self.target_snapshot().mode == TargetMode::Windows {
            Some(
                crate::platform_io::native_enigo::CrossPlatformEnigoController::with_motor(
                    Arc::clone(&self.motor),
                ),
            )
        } else {
            None
        };
        let mut last_fired: HashMap<usize, Instant> = HashMap::new();
        let mut next_jittered_wait: HashMap<usize, f64> = HashMap::new();
        let mut rule_key_cursor: HashMap<usize, usize> = HashMap::new();
        let mut rule_cursor: usize = 0;
        let mut seq: u64 = 0;
        let mut telemetry = IntegrityTelemetry::default();
        // These timestamps represent the start of successful dispatches, which is the runner's
        // press-to-press contract. The loop polling timestamp is intentionally not used here.
        let mut prev_press_at: Option<Instant> = None;
        let mut prev_dwell_ms: Option<u32> = None;
        let mut prev_dispatched_key: Option<String> = None;
        {
            let mut engine = self
                .behavior_engine
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            engine.reset_run_timers();
        }
        let loop_start = Instant::now();
        let mut pending_behavior_keys: VecDeque<(String, String)> = VecDeque::new();
        let mut prev_dispatched_key: Option<String> = None;

        while self.worker_active.load(Ordering::Acquire) {
            if crate::win32_io::take_atomic_emergency_shutdown() {
                self.pressed_ledger.trigger_abort();
                let _ = self.pressed_ledger.atomic_drain_all();
                self.authority.fail_closed();
                self.worker_active.store(false, Ordering::Release);
                self.disarm_and_notify_profiler();
                self.notify_state();
                break;
            }
            let now_mono = Instant::now();
            let now_epoch = monotonic_secs();
            self.authority.advance(now_epoch);

            if self.breaker.is_tripped() {
                self.authority.fail_closed();
                self.worker_active.store(false, Ordering::Release);
                self.disarm_and_notify_profiler();
                self.notify_state();
                break;
            }

            let auth_state = self.authority.state();
            if auth_state == AuthorityState::HumanTakeoverDebounce
                || auth_state == AuthorityState::HandoffCooldown
            {
                self.set_hook_armed(false);
                thread::sleep(Duration::from_millis(80));
                continue;
            }
            if auth_state != AuthorityState::Armed {
                self.set_hook_armed(false);
                thread::sleep(Duration::from_millis(80));
                continue;
            }

            let target = self.target_snapshot();
            self.set_hook_armed(target.mode == TargetMode::Windows);

            let km = self
                .active_keymap
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let state_vec = *self.state_vector.lock().unwrap_or_else(|e| e.into_inner());
            let signals = self
                .latest_signals
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let rules = &km.input_rules;
            if !km.behavior_rules.is_empty() && pending_behavior_keys.is_empty() {
                let incoming_hook_key = self
                    .pending_hook_keys
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .pop_front();
                let mut engine = self
                    .behavior_engine
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let mut motor_guard = self.motor.lock().unwrap_or_else(|e| e.into_inner());
                let step_out = engine.step_with_motor(
                    &km,
                    now_mono.duration_since(loop_start),
                    incoming_hook_key.as_deref(),
                    Some(&signals),
                    Some(&mut *motor_guard),
                );
                drop(motor_guard);
                let label = step_out
                    .fired_rule_ids
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "BEHAVIOR".to_string());
                for k in step_out.dispatched_keys {
                    pending_behavior_keys.push_back((label.clone(), k));
                }
            }
            if rules.is_empty() && pending_behavior_keys.is_empty() {
                thread::sleep(Duration::from_millis(100));
                continue;
            }

            // Pick next eligible due rule: pending behavior rule keys first, then InputRule round-robin.
            let mut chosen: Option<(DispatchSource, String, f64)> = None;
            let mut selected_key_cursor: Option<(usize, usize)> = None;
            if let Some((_label, bkey)) = pending_behavior_keys.pop_front() {
                chosen = Some((DispatchSource::BehaviorRule, bkey, 0.08));
            } else {
                for offset in 0..rules.len() {
                    let idx = (rule_cursor + offset) % rules.len();
                    let rule = &rules[idx];
                    if !rule_conditions_match(rule, &state_vec) {
                        continue;
                    }
                    let elapsed_s = last_fired
                        .get(&idx)
                        .map(|t| now_mono.saturating_duration_since(*t).as_secs_f64())
                        .unwrap_or(f64::INFINITY);

                    // Compute natural human rhythm variation while never violating minimum interval.
                    let min_req = rule.minimum_interval_seconds.max(0.08);
                    let base_wait = if let Some(refresh) = rule.refresh_interval_seconds {
                        refresh.max(min_req)
                    } else {
                        min_req.max(0.28)
                    };
                    let target_wait = *next_jittered_wait.entry(idx).or_insert_with(|| {
                        let mut m = self.motor.lock().unwrap_or_else(|e| e.into_inner());
                        m.sample_rule_jitter_seconds(base_wait, min_req)
                    });
                    if elapsed_s >= target_wait {
                        let cursor = rule_key_cursor.get(&idx).copied().unwrap_or(0);
                        let Some((key, next_cursor)) = select_round_robin_key(rule, cursor) else {
                            continue;
                        };
                        chosen = Some((DispatchSource::InputRule(idx), key, target_wait));
                        selected_key_cursor = Some((idx, next_cursor));
                        rule_cursor = (idx + 1) % rules.len();
                        let mut m = self.motor.lock().unwrap_or_else(|e| e.into_inner());
                        next_jittered_wait
                            .insert(idx, m.sample_rule_jitter_seconds(base_wait, min_req));
                        break;
                    }
                }
            }

            let Some((source, key, _target_wait)) = chosen else {
                thread::sleep(Duration::from_millis(45));
                continue;
            };

            let (dwell_ms, flight_ms, rollover_ms) = {
                let mut m = self.motor.lock().unwrap_or_else(|e| e.into_inner());
                m.sample_key_timing(&key, prev_dispatched_key.as_deref())
            };

            if let Some(GateDecision::Halt { source, reason, .. }) = self.evaluate_safety_gate() {
                self.authority.fail_closed();
                let detail = if source.trim().is_empty() {
                    format!("Safety gate halted: {reason}")
                } else {
                    format!("Safety gate {source} halted: {reason}")
                };
                self.breaker.trip(detail.clone());
                self.worker_active.store(false, Ordering::Release);
                self.disarm_and_notify_profiler();
                *self
                    .last_status_detail
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = detail;
                self.notify_state();
                break;
            }

            let Ok(Some(step)) = self.authority.begin_authorized_step() else {
                thread::sleep(Duration::from_millis(45));
                continue;
            };

            let action_id = match source {
                DispatchSource::BehaviorRule => "BEHAVIOR".to_string(),
                DispatchSource::InputRule(rule_idx) => format!("RULE_{rule_idx}"),
            };
            let action = KinematicAction {
                action_id,
                kind: ActionKind::Key,
                key: Some(key.clone()),
                dwell_duration: (dwell_ms as f64) / 1000.0,
                inter_action_delay: (flight_ms as f64) / 1000.0,
                pointer_delta: (0, 0),
                pointer_target: None,
                mouse_button: None,
            };

            let press_started_at = Instant::now();
            let dispatch_result: Result<(), IoError> = match target.mode {
                TargetMode::Virtual => self.sandbox.dispatch(&action, &step),
                TargetMode::Windows => {
                    #[cfg(target_os = "windows")]
                    {
                        let hid_controller = self
                            .hid_controller
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone();
                        if let Some(controller) = hid_controller {
                            let authorized = AuthorizedWindowController {
                                authorized_title: target.title.clone(),
                                explicitly_confirmed: target.confirmed,
                                sensor: crate::win32_io::win32_native::Win32SensorAdapter,
                                inner: controller,
                            };
                            authorized.dispatch(&action, &step)
                        } else {
                            let controller = AuthorizedWindowController {
                                authorized_title: target.title.clone(),
                                explicitly_confirmed: target.confirmed,
                                sensor: crate::win32_io::win32_native::Win32SensorAdapter,
                                inner: windows_controller.clone(),
                            };
                            controller.dispatch(&action, &step)
                        }
                    }
                    #[cfg(all(not(target_os = "windows"), feature = "native-io"))]
                    {
                        match cross_platform_controller.as_ref() {
                            Some(Ok(controller)) => controller.dispatch(&action, &step),
                            Some(Err(err)) => Err(IoError::InjectionFailed(err.clone())),
                            None => Err(IoError::UnsupportedPlatform),
                        }
                    }
                    #[cfg(all(not(target_os = "windows"), not(feature = "native-io")))]
                    {
                        let _ = &action;
                        Err(IoError::UnsupportedPlatform)
                    }
                }
            };
            drop(step);

            match dispatch_result {
                Ok(()) => {
                    self.waiting_for_focus.store(false, Ordering::Release);
                    let interval_ms = prev_press_at
                        .map(|t| press_started_at.saturating_duration_since(t).as_millis() as u32)
                        .unwrap_or(0);
                    if let Some(prev) = prev_press_at {
                        telemetry.intervals.push(
                            press_started_at
                                .saturating_duration_since(prev)
                                .as_secs_f64(),
                        );
                        let dist = prev_dispatched_key
                            .as_deref()
                            .map(|pk| qwerty_distance(pk, &key))
                            .unwrap_or(2.5);
                        telemetry.key_distances.push(dist);
                        // Pair the interval ending at this press with the dwell from the preceding
                        // press. This keeps dwell-flight correlation aligned to one transition.
                        telemetry
                            .dwells_ms
                            .push(prev_dwell_ms.unwrap_or(dwell_ms) as f64);
                    }
                    prev_press_at = Some(press_started_at);
                    prev_dwell_ms = Some(dwell_ms);
                    prev_dispatched_key = Some(key.clone());
                    if let DispatchSource::InputRule(rule_idx) = source {
                        last_fired.insert(rule_idx, Instant::now());
                        if let Some((selected_idx, next_cursor)) = selected_key_cursor {
                            debug_assert_eq!(selected_idx, rule_idx);
                            rule_key_cursor.insert(selected_idx, next_cursor);
                        }
                    }
                    self.total_dispatched.fetch_add(1, Ordering::AcqRel);
                    prev_dispatched_key = Some(key.clone());

                    telemetry.actions.push(key.clone());
                    if telemetry.intervals.len() > MAX_TELEMETRY_WINDOW {
                        telemetry.intervals.remove(0);
                    }
                    if telemetry.key_distances.len() > MAX_TELEMETRY_WINDOW {
                        telemetry.key_distances.remove(0);
                    }
                    if telemetry.dwells_ms.len() > MAX_TELEMETRY_WINDOW {
                        telemetry.dwells_ms.remove(0);
                    }
                    if telemetry.actions.len() > MAX_TELEMETRY_WINDOW {
                        telemetry.actions.remove(0);
                    }

                    // The benchmark report is diagnostic telemetry. It is recorded and exposed
                    // through the runtime while the window is warming up, but it never trips the
                    // fail-closed breaker by itself.
                    let benchmark_report = self.critic.analyze_benchmarks(&telemetry);
                    *self
                        .last_benchmark_report
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some(benchmark_report.clone());

                    // Run IntegrityCritic cadence safety check (only enforce entropy collapse when >=2 rules exist).
                    let report = self.critic.analyze(&telemetry);
                    let multi_rule = rules.len() >= 2;
                    let critical_trip = report.fixed_035_artifact
                        || report.periodic_collapse
                        || (multi_rule && report.entropy_collapse);
                    if critical_trip {
                        self.breaker.trip(report.reasons.join(", "));
                        self.authority.fail_closed();
                        *self
                            .last_status_detail
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) =
                            format!("Breaker tripped: {}", report.reasons.join(", "));
                        self.worker_active.store(false, Ordering::Release);
                        self.disarm_and_notify_profiler();
                        self.notify_state();
                        break;
                    }

                    let base_status = if target.mode == TargetMode::Windows {
                        format!("Sending to {}", target.title)
                    } else {
                        "Running · Sandbox (Virtual)".into()
                    };
                    let benchmark_status = if benchmark_report.insufficient_data {
                        format!(
                            " · Benchmark warming ({}/{})",
                            benchmark_report.sample_count, self.critic.minimum_samples
                        )
                    } else {
                        format!(
                            " · B1-B5 score={:.0} margin={:.2}",
                            benchmark_report.human_likeness_score(),
                            benchmark_report.min_margin
                        )
                    };
                    *self
                        .last_status_detail
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) =
                        format!("{base_status}{benchmark_status}");

                    seq += 1;
                    self.record_event(ExecutedKeyEvent {
                        id: format!("ev-{seq}"),
                        key,
                        dwell_ms,
                        interval_ms,
                        target: target.title.clone(),
                        is_virtual: target.mode == TargetMode::Virtual,
                        timestamp_ms: now_millis(),
                        status: if target.mode == TargetMode::Virtual {
                            "simulated".into()
                        } else {
                            "sent".into()
                        },
                    });

                    // Wait randomized flight time (adjusted by rollover overlap) in small slices so Pause responds within ~30ms.
                    let flight_sleep_ms = (flight_ms.saturating_sub(rollover_ms) as u64).max(35);
                    let slice_end = Instant::now() + Duration::from_millis(flight_sleep_ms);
                    while self.worker_active.load(Ordering::Acquire)
                        && self.authority.state() == AuthorityState::Armed
                        && Instant::now() < slice_end
                    {
                        if crate::win32_io::take_atomic_emergency_shutdown() {
                            self.pressed_ledger.trigger_abort();
                            let _ = self.pressed_ledger.atomic_drain_all();
                            self.authority.fail_closed();
                            self.worker_active.store(false, Ordering::Release);
                            self.disarm_and_notify_profiler();
                            self.notify_state();
                            break;
                        }
                        let remaining = slice_end.saturating_duration_since(Instant::now());
                        if remaining <= Duration::from_millis(30) {
                            crate::win32_io::precise_sleep(remaining);
                            break;
                        }
                        thread::sleep(Duration::from_millis(30));
                    }
                }
                Err(IoError::FocusMismatch { expected, actual }) => {
                    if matches!(source, DispatchSource::BehaviorRule) {
                        pending_behavior_keys.push_front(("BEHAVIOR".to_string(), key));
                    }
                    let was_waiting = self.waiting_for_focus.swap(true, Ordering::AcqRel);
                    let actual_label = if actual.is_empty() { "없음" } else { &actual };
                    let next_detail =
                        format!("포커스 대기 중: '{expected}' (현재 창: '{actual_label}')");
                    let changed = {
                        let mut detail = self
                            .last_status_detail
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if *detail != next_detail {
                            *detail = next_detail;
                            true
                        } else {
                            false
                        }
                    };
                    if !was_waiting || changed {
                        self.notify_state();
                    }
                    thread::sleep(Duration::from_millis(220));
                }
                Err(IoError::Authority(_)) => {
                    if matches!(source, DispatchSource::BehaviorRule) {
                        pending_behavior_keys.push_front(("BEHAVIOR".to_string(), key));
                    }
                    thread::sleep(Duration::from_millis(120));
                }
                Err(err) => {
                    self.waiting_for_focus.store(false, Ordering::Release);
                    self.authority.fail_closed();
                    self.breaker.trip(err.to_string());
                    *self
                        .last_status_detail
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = format!("Stopped: {err}");
                    self.worker_active.store(false, Ordering::Release);
                    self.disarm_and_notify_profiler();
                    self.notify_state();
                    break;
                }
            }
        }
    }
}

fn rule_conditions_match(rule: &InputRule, state: &[f64; STATE_DIM]) -> bool {
    rule.conditions.iter().all(|c| {
        state
            .get(c.state_index)
            .copied()
            .map(|v| c.matches_value(v))
            .unwrap_or(false)
    })
}

fn select_round_robin_key(rule: &InputRule, cursor: usize) -> Option<(String, usize)> {
    if rule.keys.is_empty() {
        return None;
    }
    let index = cursor % rule.keys.len();
    Some((rule.keys[index].clone(), (index + 1) % rule.keys.len()))
}


fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motor::HabitCalibration;
    use crate::telemetry_adapter::HubTelemetryFrame;

    struct AlwaysHaltGate;

    impl SafetyGateAdapter for AlwaysHaltGate {
        fn gate_id(&self) -> &str {
            "test_gate"
        }

        fn is_online(&self) -> bool {
            true
        }

        fn evaluate_gate(&self) -> GateDecision {
            GateDecision::Halt {
                source: "test_gate".into(),
                reason: "test stop".into(),
                metadata: serde_json::json!({}),
            }
        }
    }

    #[test]
    fn human_input_continuously_resets_debounce_during_takeover_and_cooldown() {
        let rt = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 3));
        rt.authority.arm().unwrap();

        rt.process_human_input(None, 10.0);
        assert_eq!(rt.authority.state(), AuthorityState::HumanTakeoverDebounce);
        assert_eq!(rt.authority.deadline(), Some(14.0));

        rt.process_human_input(None, 13.0);
        assert_eq!(rt.authority.deadline(), Some(17.0));
        assert_eq!(
            rt.authority.advance(16.99),
            AuthorityState::HumanTakeoverDebounce
        );
        assert_eq!(rt.authority.advance(17.0), AuthorityState::HandoffCooldown);

        rt.process_human_input(None, 17.25);
        assert_eq!(rt.authority.state(), AuthorityState::HumanTakeoverDebounce);
        assert_eq!(rt.authority.deadline(), Some(21.25));
    }

    #[test]
    fn input_rule_keys_are_selected_round_robin() {
        let rule = InputRule {
            keys: vec!["a".into(), "b".into(), "c".into()],
            conditions: vec![],
            minimum_interval_seconds: 0.08,
            refresh_interval_seconds: Some(0.1),
        };
        let (a, cursor) = select_round_robin_key(&rule, 0).unwrap();
        let (b, cursor) = select_round_robin_key(&rule, cursor).unwrap();
        let (c, cursor) = select_round_robin_key(&rule, cursor).unwrap();
        let (wrapped, _) = select_round_robin_key(&rule, cursor).unwrap();
        assert_eq!([a, b, c, wrapped], ["a", "b", "c", "a"]);
    }

    #[test]
    fn behavior_dispatch_does_not_consume_input_rule_zero_cooldown() {
        use crate::rules::{BehaviorEffect, BehaviorRule, RuleTrigger};

        let rt = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 13));
        let mut km = KeymapConfig::default();
        km.input_rules = vec![InputRule {
            keys: vec!["d".into()],
            conditions: vec![],
            minimum_interval_seconds: 0.08,
            refresh_interval_seconds: Some(5.0),
        }];
        km.behavior_rules = vec![BehaviorRule {
            id: "once".into(),
            priority: 1,
            trigger: RuleTrigger::OnInterval { seconds: 100.0 },
            guards: vec![],
            effects: vec![BehaviorEffect::DispatchKeys {
                keys: vec!["x".into()],
            }],
        }];
        rt.update_keymap(km);
        rt.start().unwrap();
        thread::sleep(Duration::from_millis(700));
        rt.pause();

        let actions = rt.sandbox.dispatched_actions();
        assert!(actions.iter().any(|a| a.action_id == "BEHAVIOR"));
        assert!(actions.iter().any(|a| a.action_id == "RULE_0"));
    }

    #[test]
    fn safety_gate_halts_before_virtual_dispatch() {
        let rt = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 23));
        rt.set_safety_gate(Some(Arc::new(AlwaysHaltGate)));
        let mut km = KeymapConfig::default();
        km.input_rules.push(InputRule {
            keys: vec!["d".into()],
            conditions: vec![],
            minimum_interval_seconds: 0.08,
            refresh_interval_seconds: Some(0.1),
        });
        rt.update_keymap(km);
        rt.start().unwrap();
        thread::sleep(Duration::from_millis(140));

        assert!(rt.sandbox.dispatched_actions().is_empty());
        assert!(!rt.worker_active.load(Ordering::Acquire));
        assert!(rt.breaker.is_tripped());
        assert_eq!(rt.authority.state(), AuthorityState::Disarmed);
        assert!(rt.status_detail().contains("Safety gate"));
        rt.pause();
    }

    #[test]
    fn telemetry_signal_buffer_reaches_behavior_engine_in_run_loop() {
        use crate::rules::{BehaviorEffect, BehaviorRule, RuleTrigger};

        let rt = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 31));
        let mut km = KeymapConfig::default();
        km.behavior_rules = vec![BehaviorRule {
            id: "signal_dispatch".into(),
            priority: 1,
            trigger: RuleTrigger::OnSignal {
                signal: "danger".into(),
                operator: "gte".into(),
                value: 1.0,
            },
            guards: vec![],
            effects: vec![BehaviorEffect::DispatchKeys {
                keys: vec!["x".into()],
            }],
        }];
        rt.update_keymap(km);
        let mut frame = HubTelemetryFrame::default();
        frame.signals.insert("danger".into(), 1.0);
        rt.update_telemetry(frame);
        rt.start().unwrap();
        thread::sleep(Duration::from_millis(140));
        rt.pause();

        assert!(rt
            .sandbox
            .dispatched_actions()
            .iter()
            .any(|action| action.key.as_deref() == Some("x")));
        assert_eq!(rt.latest_signals_snapshot().get("danger"), Some(&1.0));
    }

    #[test]
    fn runtime_snapshot_uses_unbounded_dispatch_counter_beyond_recent_event_window() {
        let rt = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 37));
        rt.total_dispatched.store(25, Ordering::Release);
        for index in 0..MAX_RECENT_EVENTS {
            rt.record_event(ExecutedKeyEvent {
                id: format!("ev-{index}"),
                key: "d".into(),
                dwell_ms: 50,
                interval_ms: 300,
                target: "Sandbox (Virtual)".into(),
                is_virtual: true,
                timestamp_ms: index as u64,
                status: "simulated".into(),
            });
        }

        let snapshot = crate::commands::build_snapshot(&rt);
        assert_eq!(snapshot.recent_events.len(), MAX_RECENT_EVENTS);
        assert_eq!(snapshot.dispatched_count, 25);
    }

    #[test]
    fn virtual_runtime_worker_dispatches_real_rule_events() {
        let rt = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 42));
        let mut km = KeymapConfig::default();
        km.input_rules = vec![
            InputRule {
                keys: vec!["d".into()],
                conditions: vec![],
                minimum_interval_seconds: 0.08,
                refresh_interval_seconds: Some(0.1),
            },
            InputRule {
                keys: vec!["UP".into()],
                conditions: vec![],
                minimum_interval_seconds: 0.08,
                refresh_interval_seconds: Some(0.12),
            },
        ];
        rt.update_keymap(km);
        rt.start().unwrap();
        thread::sleep(Duration::from_millis(420));
        rt.pause();

        assert!(!rt.sandbox.dispatched_actions().is_empty());
        let events = rt.recent_event_list();
        assert!(!events.is_empty());
        assert_eq!(rt.total_dispatched.load(Ordering::Acquire), events.len());
        assert!(events
            .iter()
            .all(|e| e.is_virtual && e.status == "simulated"));
    }

    #[test]
    fn windows_target_without_confirmation_refuses_to_start() {
        let rt = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 7));
        let mut km = KeymapConfig::default();
        km.input_rules.push(InputRule {
            keys: vec!["SPACE".into()],
            conditions: vec![],
            minimum_interval_seconds: 0.5,
            refresh_interval_seconds: Some(3.0),
        });
        rt.update_keymap(km);
        rt.configure_target(TargetMode::Windows, "Notepad".into(), false)
            .unwrap();
        assert!(rt.start().is_err());
    }

    #[test]
    fn composable_primitives_execute_cycle_pool_breather_and_relocate_scenario() {
        use crate::rules::{
            BehaviorEffect, BehaviorGuard, BehaviorRule, PoolFullPolicy, PoolRetriggerPolicy,
            ReactionWindowDef, RuleTrigger, StateVarDef, TimerPoolDef,
        };

        let mut km = KeymapConfig::default();
        km.state_vars = vec![StateVarDef {
            name: "pos".into(),
            initial: 1.0,
        }];
        km.timer_pools = vec![
            TimerPoolDef {
                id: "d_pool".into(),
                duration_seconds: 30.0,
                max_slots: 3,
                on_full: PoolFullPolicy::RefreshOldest,
                on_retrigger: PoolRetriggerPolicy::AddOrFullPolicy,
            },
            TimerPoolDef {
                id: "key2_pool".into(),
                duration_seconds: 60.0,
                max_slots: 1,
                on_full: PoolFullPolicy::RefreshOldest,
                on_retrigger: PoolRetriggerPolicy::RelocateKeepExpiry,
            },
        ];
        km.reaction_windows = vec![ReactionWindowDef {
            id: "breather".into(),
            duration_seconds: 5.0,
            cancel_keys: vec!["a".into(), "d".into()],
            suppress_target_on_cancel: true,
        }];
        km.behavior_rules = vec![
            BehaviorRule {
                id: "cycle_up".into(),
                priority: 10,
                trigger: RuleTrigger::OnKey { key: "UP".into() },
                guards: vec![],
                effects: vec![BehaviorEffect::CycleVar {
                    var: "pos".into(),
                    min: 1,
                    max: 3,
                    step: 1,
                }],
            },
            BehaviorRule {
                id: "cancel_breather_a".into(),
                priority: 100,
                trigger: RuleTrigger::OnKey { key: "a".into() },
                guards: vec![BehaviorGuard::WindowOpen {
                    window_id: "breather".into(),
                }],
                effects: vec![BehaviorEffect::CancelWindow {
                    window_id: "breather".into(),
                }],
            },
            BehaviorRule {
                id: "cancel_breather_d".into(),
                priority: 100,
                trigger: RuleTrigger::OnKey { key: "d".into() },
                guards: vec![BehaviorGuard::WindowOpen {
                    window_id: "breather".into(),
                }],
                effects: vec![BehaviorEffect::CancelWindow {
                    window_id: "breather".into(),
                }],
            },
            BehaviorRule {
                id: "d_timer".into(),
                priority: 10,
                trigger: RuleTrigger::OnKey { key: "d".into() },
                guards: vec![BehaviorGuard::WindowClosed {
                    window_id: "breather".into(),
                }],
                effects: vec![BehaviorEffect::TriggerPool {
                    pool_id: "d_pool".into(),
                    key_by_var: Some("pos".into()),
                }],
            },
            BehaviorRule {
                id: "key2_relocate".into(),
                priority: 10,
                trigger: RuleTrigger::OnKey { key: "2".into() },
                guards: vec![],
                effects: vec![BehaviorEffect::TriggerPool {
                    pool_id: "key2_pool".into(),
                    key_by_var: Some("pos".into()),
                }],
            },
        ];
        km.normalize_and_validate().unwrap();

        let rt = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 99));
        rt.update_keymap(km.clone());

        // 1. Position starts at 1, UP cycles 1 -> 2 -> 3 -> 1.
        rt.step_behavior_at(Duration::from_secs(0), Some("d"), None); // slot pos=1, exp=30s
        rt.step_behavior_at(Duration::from_secs(1), Some("UP"), None); // pos=2
        rt.step_behavior_at(Duration::from_secs(2), Some("d"), None); // slot pos=2, exp=32s
        rt.step_behavior_at(Duration::from_secs(3), Some("UP"), None); // pos=3
        rt.step_behavior_at(Duration::from_secs(4), Some("d"), None); // slot pos=3, exp=34s
        rt.step_behavior_at(Duration::from_secs(5), Some("UP"), None); // wraps back to pos=1

        {
            let eng = rt.behavior_engine.lock().unwrap();
            assert_eq!(eng.vars["pos"], 1.0);
            assert_eq!(eng.pools["d_pool"].len(), 3);
            assert_eq!(eng.pools["d_pool"][0].expires_at, Duration::from_secs(30));
        }

        // 2. 4th D at t=10s refreshes the oldest slot (idx 0) to 10+30 = 40s.
        rt.step_behavior_at(Duration::from_secs(10), Some("d"), None);
        {
            let eng = rt.behavior_engine.lock().unwrap();
            assert_eq!(eng.pools["d_pool"].len(), 3);
            assert_eq!(eng.pools["d_pool"][0].expires_at, Duration::from_secs(40));
        }

        // 3. Open 5s breather window at t=12s; pressing D at t=14s cancels window & suppresses D timer.
        {
            let mut eng = rt.behavior_engine.lock().unwrap();
            eng.open_windows
                .insert("breather".into(), Duration::from_secs(17));
        }
        let breather_out = rt.step_behavior_at(Duration::from_secs(14), Some("d"), None);
        assert!(breather_out.suppressed_by_window);
        assert!(!breather_out.fired_rule_ids.contains(&"d_timer".to_string()));

        // 4. Key 2 at t=15s (pos=1) starts 60s timer (exp=75s); UP->pos=2, Key 2 at t=25s moves slot to "2" keeping exp=75s.
        rt.step_behavior_at(Duration::from_secs(15), Some("2"), None);
        rt.step_behavior_at(Duration::from_secs(20), Some("UP"), None);
        rt.step_behavior_at(Duration::from_secs(25), Some("2"), None);
        {
            let eng = rt.behavior_engine.lock().unwrap();
            let slot = &eng.pools["key2_pool"][0];
            assert_eq!(slot.slot_key, "2");
            assert_eq!(slot.expires_at, Duration::from_secs(75));
        }

        // 5. After t=76s (>75s), pressing Key 2 creates a fresh 60s timer (exp=136s).
        rt.step_behavior_at(Duration::from_secs(76), Some("2"), None);
        {
            let eng = rt.behavior_engine.lock().unwrap();
            let slot = &eng.pools["key2_pool"][0];
            assert_eq!(slot.slot_key, "2");
            assert_eq!(slot.expires_at, Duration::from_secs(136));
        }
    }

    #[test]
    fn raw_input_human_events_extend_debounce_and_only_release_on_armed_transition() {
        use crate::hid_bridge::{decode_frame, HidOpcode, MockSerialTransport, SerialHidControllerAdapter, SerialTransport};
        use crate::raw_input_guard::{RawInputEvent, RawInputEventKind, RawInputGuard};

        let rt = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 55));
        let transport = Arc::new(MockSerialTransport::new());
        let erased: Arc<dyn SerialTransport> = transport.clone();
        let adapter = Arc::new(SerialHidControllerAdapter::from_shared(
            erased,
            rt.authority.clone(),
            rt.breaker.clone(),
        ));
        *rt.hid_controller.lock().unwrap() = Some(adapter);

        let guard = RawInputGuard::new([10]).unwrap();
        let human_evt = RawInputEvent {
            device_handle: 99,
            kind: RawInputEventKind::KeyDown {
                virtual_key: 0x41,
                scan_code: 0x1E,
                flags: 0,
            },
        };

        rt.authority.arm().unwrap();
        // 1. First human input during Armed -> transitions to HumanTakeoverDebounce + sends 1 emergency_release_all.
        rt.handle_raw_input_event(human_evt, &guard, 100.0);
        assert_eq!(rt.authority.state(), AuthorityState::HumanTakeoverDebounce);
        let release_count_1 = transport
            .requests()
            .iter()
            .filter(|f| decode_frame(f).unwrap().0 == HidOpcode::EmergencyReleaseAll as u8)
            .count();
        assert_eq!(release_count_1, 1);

        // 2. Continuous human input at t=102.0 extends deadline to 106.0 without duplicate emergency_release_all.
        rt.handle_raw_input_event(human_evt, &guard, 102.0);
        rt.authority.advance(104.5);
        assert_eq!(rt.authority.state(), AuthorityState::HumanTakeoverDebounce);
        let release_count_2 = transport
            .requests()
            .iter()
            .filter(|f| decode_frame(f).unwrap().0 == HidOpcode::EmergencyReleaseAll as u8)
            .count();
        assert_eq!(release_count_2, 1);

        // 3. Advance into HandoffCooldown at t=106.1, then another human input at t=106.2 resets to 4s debounce.
        rt.authority.advance(106.1);
        assert_eq!(rt.authority.state(), AuthorityState::HandoffCooldown);
        rt.handle_raw_input_event(human_evt, &guard, 106.2);
        assert_eq!(rt.authority.state(), AuthorityState::HumanTakeoverDebounce);
        rt.authority.advance(109.0);
        assert_eq!(rt.authority.state(), AuthorityState::HumanTakeoverDebounce);
    }

    #[test]
    fn behavior_interval_cycle_fires_one_key_per_interval_without_cascading() {
        use crate::rules::{BehaviorEffect, BehaviorGuard, BehaviorRule, RuleTrigger, StateVarDef};

        let mut km = KeymapConfig::default();
        km.state_vars.push(StateVarDef {
            name: "asd_cycle_pos".into(),
            initial: 1.0,
        });
        for (idx, (pos, key)) in [(1.0, "a"), (2.0, "s"), (3.0, "d")].into_iter().enumerate() {
            km.behavior_rules.push(BehaviorRule {
                id: format!("asd_{idx}"),
                priority: 10,
                trigger: RuleTrigger::OnInterval { seconds: 10.0 },
                guards: vec![BehaviorGuard::VarCompare {
                    var: "asd_cycle_pos".into(),
                    operator: "eq".into(),
                    value: pos,
                }],
                effects: vec![
                    BehaviorEffect::DispatchKeys {
                        keys: vec![key.into()],
                    },
                    BehaviorEffect::CycleVar {
                        var: "asd_cycle_pos".into(),
                        min: 1,
                        max: 3,
                        step: 1,
                    },
                ],
            });
        }

        let mut engine = BehaviorEngine::default();
        let step0 = engine.step(&km, Duration::from_secs(0), None, None);
        assert_eq!(step0.dispatched_keys, vec!["a"]);
        let step1 = engine.step(&km, Duration::from_secs(10), None, None);
        assert_eq!(step1.dispatched_keys, vec!["s"]);
        let step2 = engine.step(&km, Duration::from_secs(20), None, None);
        assert_eq!(step2.dispatched_keys, vec!["d"]);
    }


    #[test]
    fn behavior_dispatch_random_key_emits_single_key_from_choices() {
        use crate::rules::{BehaviorEffect, BehaviorRule, RuleTrigger};

        let mut km = KeymapConfig::default();
        km.behavior_rules.push(BehaviorRule {
            id: "rand_asd".into(),
            priority: 10,
            trigger: RuleTrigger::OnInterval { seconds: 10.0 },
            guards: vec![],
            effects: vec![BehaviorEffect::DispatchRandomKey {
                keys: vec!["a".into(), "s".into(), "d".into()],
            }],
        });

        let mut engine = BehaviorEngine::default();
        engine.rng_state = 42;
        let mut seen = BTreeSet::new();
        for step_idx in 0..12 {
            let out = engine.step(&km, Duration::from_secs(step_idx * 10), None, None);
            assert_eq!(out.dispatched_keys.len(), 1);
            let k = &out.dispatched_keys[0];
            assert!(matches!(k.as_str(), "a" | "s" | "d"));
            seen.insert(k.clone());
        }
        assert!(seen.len() >= 2, "expected random variety across a/s/d, got {seen:?}");
    }


    #[test]
    fn raw_input_adapter_device_ignored_and_zero_handle_triggers_fail_closed_takeover() {
        use crate::motor::HabitCalibration;
        use crate::raw_input_guard::{RawInputEvent, RawInputEventKind, RawInputGuard};

        let rt = RunnerRuntime::new(HumanMotorEngine::new(HabitCalibration::default(), 55));
        rt.authority.arm().expect("arm runtime");
        assert_eq!(rt.authority.state(), AuthorityState::Armed);

        let guard = RawInputGuard::new([0x1001isize]).expect("valid adapter handle");

        // Adapter-owned device event must be ignored (no false takeover).
        rt.handle_raw_input_event(
            RawInputEvent {
                device_handle: 0x1001isize,
                kind: RawInputEventKind::KeyDown {
                    virtual_key: 0x41,
                    scan_code: 0x1E,
                    flags: 0,
                },
            },
            &guard,
            10.0,
        );
        assert_eq!(rt.authority.state(), AuthorityState::Armed);

        // Zero / unmapped handle (e.g. WM_INPUT_DEVICE_CHANGE race) must fail-closed to takeover.
        rt.handle_raw_input_event(
            RawInputEvent {
                device_handle: 0,
                kind: RawInputEventKind::KeyDown {
                    virtual_key: 0x42,
                    scan_code: 0x30,
                    flags: 0,
                },
            },
            &guard,
            10.1,
        );
        assert_ne!(rt.authority.state(), AuthorityState::Armed);
    }

    #[test]
    fn atomic_emergency_shutdown_latch_triggers_and_consumes_once() {
        // Clear any prior state first.
        let _ = crate::win32_io::take_atomic_emergency_shutdown();
        assert!(!crate::win32_io::take_atomic_emergency_shutdown());

        crate::win32_io::trigger_atomic_emergency_shutdown();
        assert!(crate::win32_io::take_atomic_emergency_shutdown());
        // Consumed exactly once.
        assert!(!crate::win32_io::take_atomic_emergency_shutdown());
    }

    #[test]
    fn monotonic_clock_is_non_decreasing_across_consecutive_reads() {
        let s1 = monotonic_secs();
        let ms1 = monotonic_ms();
        let s2 = monotonic_secs();
        let ms2 = monotonic_ms();
        assert!(s2 >= s1, "monotonic_secs regressed: {s1} -> {s2}");
        assert!(ms2 >= ms1, "monotonic_ms regressed: {ms1} -> {ms2}");
    }
}
