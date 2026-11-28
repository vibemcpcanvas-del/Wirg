//! Live background runtime scheduler connecting behavior rules,
//! HumanMotorEngine timing, AuthorizedWindowController safety gate,
//! Win32/native-io physical key dispatch, and real-time UI event emission.

use crate::authority::{AuthorityState, ControlAuthority};
use crate::integrity::{CircuitBreaker, IntegrityCritic, IntegrityTelemetry};
use crate::motor::HumanMotorEngine;
use crate::rules::{key_to_vk, InputRule, KeymapConfig, STATE_DIM};
use crate::win32_io::{
    ActionKind, AuthorizedWindowController, ControllerAdapter, IoError, KinematicAction,
    VirtualSandboxAdapter,
};
#[cfg(not(target_os = "windows"))]
use crate::win32_io::SensorAdapter;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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

pub struct RunnerRuntime {
    pub authority: ControlAuthority,
    pub breaker: CircuitBreaker,
    pub critic: IntegrityCritic,
    pub sandbox: VirtualSandboxAdapter,
    pub motor: Arc<Mutex<HumanMotorEngine>>,
    pub target: Mutex<TargetSelection>,
    pub active_keymap: Mutex<KeymapConfig>,
    pub state_vector: Mutex<[f64; STATE_DIM]>,
    pub last_status_detail: Mutex<String>,
    pub waiting_for_focus: AtomicBool,
    pub recent_events: Mutex<VecDeque<ExecutedKeyEvent>>,
    worker_active: Arc<AtomicBool>,
    worker_handle: Mutex<Option<thread::JoinHandle<()>>>,
    observers: Mutex<(Option<DispatchObserver>, Option<StateObserver>)>,
    #[cfg(target_os = "windows")]
    hook_guard: Mutex<Option<crate::win32_io::win32_native::GlobalHookGuard>>,
}

impl RunnerRuntime {
    pub fn new(motor: HumanMotorEngine) -> Arc<Self> {
        Arc::new(Self {
            authority: ControlAuthority::new(),
            breaker: CircuitBreaker::new(),
            critic: IntegrityCritic::default(),
            sandbox: VirtualSandboxAdapter::new(),
            motor: Arc::new(Mutex::new(motor)),
            target: Mutex::new(TargetSelection::default()),
            active_keymap: Mutex::new(KeymapConfig::default()),
            state_vector: Mutex::new([0.0; STATE_DIM]),
            last_status_detail: Mutex::new("Standby".to_string()),
            waiting_for_focus: AtomicBool::new(false),
            recent_events: Mutex::new(VecDeque::with_capacity(MAX_RECENT_EVENTS)),
            worker_active: Arc::new(AtomicBool::new(false)),
            worker_handle: Mutex::new(None),
            observers: Mutex::new((None, None)),
            #[cfg(target_os = "windows")]
            hook_guard: Mutex::new(None),
        })
    }

    pub fn set_observers(&self, on_dispatch: DispatchObserver, on_state: StateObserver) {
        let mut guard = self.observers.lock().unwrap_or_else(|e| e.into_inner());
        *guard = (Some(on_dispatch), Some(on_state));
    }

    pub fn update_keymap(&self, keymap: KeymapConfig) {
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
        self.target.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn status_detail(&self) -> String {
        self.last_status_detail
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

    pub fn install_global_hotkeys(self: &Arc<Self>) {
        #[cfg(target_os = "windows")]
        {
            let mut guard = self.hook_guard.lock().unwrap_or_else(|e| e.into_inner());
            if guard.is_some() {
                return;
            }
            let km = self.active_keymap.lock().unwrap_or_else(|e| e.into_inner()).clone();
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
                            rt.pause();
                            *rt.last_status_detail.lock().unwrap_or_else(|e| e.into_inner()) =
                                "Emergency stop (shutdown hotkey)".into();
                            rt.notify_state();
                        }
                        HookSignal::HumanInput => {
                            if rt.authority.state() == AuthorityState::Armed {
                                let now = now_seconds();
                                if rt.authority.human_input(now) {
                                    *rt.last_status_detail.lock().unwrap_or_else(|e| e.into_inner()) =
                                        "Human override detected — paused 4.0s".into();
                                    rt.notify_state();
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
        if target.mode == TargetMode::Windows && (!target.confirmed || target.title.trim().is_empty())
        {
            return Err("Windows 창에 물리 키를 전송하려면 대상 창 선택 후 '실행 확인' 체크가 필요합니다.".into());
        }
        let has_rules = !self
            .active_keymap
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .input_rules
            .is_empty();
        if !has_rules {
            return Err("실행할 Behavior Rules가 없습니다. 먼저 우측 AI 채팅 또는 규칙 추가로 1개 이상 등록해 주세요.".into());
        }

        self.breaker.reset();
        self.waiting_for_focus.store(false, Ordering::Release);
        if self.authority.state() != AuthorityState::Armed {
            self.authority.fail_closed();
            self.authority.arm().map_err(|e| e.to_string())?;
        }
        // Only enable human-override mouse/key hook when targeting an external Windows app,
        // or keep hotkey watch always on while armed flag mirrors target safety.
        self.set_hook_armed(target.mode == TargetMode::Windows);

        *self.last_status_detail.lock().unwrap_or_else(|e| e.into_inner()) =
            if target.mode == TargetMode::Windows {
                format!("Armed · {}", target.title)
            } else {
                "Running · Sandbox (Virtual)".into()
            };

        if !self.worker_active.swap(true, Ordering::AcqRel) {
            let rt = Arc::clone(self);
            let handle = thread::Builder::new()
                .name("adaptive-runner-worker".into())
                .spawn(move || rt.run_loop())
                .map_err(|e| format!("실행 스레드 시작 실패: {e}"))?;
            *self.worker_handle.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        }
        self.notify_state();
        Ok(())
    }

    pub fn pause(&self) {
        self.authority.fail_closed();
        self.set_hook_armed(false);
        self.waiting_for_focus.store(false, Ordering::Release);
        self.worker_active.store(false, Ordering::Release);
        *self.last_status_detail.lock().unwrap_or_else(|e| e.into_inner()) = "Standby".into();
        if let Some(handle) = self.worker_handle.lock().unwrap_or_else(|e| e.into_inner()).take() {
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
        let mut last_fired: HashMap<usize, Instant> = HashMap::new();
        let mut rule_cursor: usize = 0;
        let mut seq: u64 = 0;
        let mut telemetry = IntegrityTelemetry::default();
        let mut prev_dispatch_at: Option<Instant> = None;

        while self.worker_active.load(Ordering::Acquire) {
            let now_mono = Instant::now();
            let now_epoch = now_seconds();
            self.authority.advance(now_epoch);

            if self.breaker.is_tripped() {
                self.authority.fail_closed();
                self.worker_active.store(false, Ordering::Release);
                self.set_hook_armed(false);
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

            let km = self.active_keymap.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let state_vec = *self.state_vector.lock().unwrap_or_else(|e| e.into_inner());
            let rules = &km.input_rules;
            if rules.is_empty() {
                thread::sleep(Duration::from_millis(100));
                continue;
            }

            // Pick next eligible due rule in round-robin priority order.
            let mut chosen: Option<(usize, String, f64)> = None;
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
                let target_wait = if let Some(refresh) = rule.refresh_interval_seconds {
                    refresh.max(min_req)
                } else {
                    min_req.max(0.28)
                };
                if elapsed_s >= target_wait {
                    let key = rule.keys[0].clone();
                    chosen = Some((idx, key, target_wait));
                    rule_cursor = (idx + 1) % rules.len();
                    break;
                }
            }

            let Some((rule_idx, key, _target_wait)) = chosen else {
                thread::sleep(Duration::from_millis(45));
                continue;
            };

            let (dwell_ms, flight_ms, _rollover) = {
                let mut m = self.motor.lock().unwrap_or_else(|e| e.into_inner());
                m.sample_key_timing(&key, Some(900.0))
            };

            let Ok(Some(step)) = self.authority.begin_authorized_step() else {
                thread::sleep(Duration::from_millis(45));
                continue;
            };

            let action = KinematicAction {
                action_id: format!("RULE_{rule_idx}"),
                kind: ActionKind::Key,
                key: Some(key.clone()),
                dwell_duration: (dwell_ms as f64) / 1000.0,
                inter_action_delay: (flight_ms as f64) / 1000.0,
                pointer_delta: (0, 0),
            };

            let dispatch_result: Result<(), IoError> = match target.mode {
                TargetMode::Virtual => self.sandbox.dispatch(&action, &step),
                TargetMode::Windows => {
                    #[cfg(target_os = "windows")]
                    {
                        let controller = AuthorizedWindowController {
                            authorized_title: target.title.clone(),
                            explicitly_confirmed: target.confirmed,
                            sensor: crate::win32_io::win32_native::Win32SensorAdapter,
                            inner: crate::win32_io::win32_native::Win32SendInputController,
                        };
                        controller.dispatch(&action, &step)
                    }
                    #[cfg(not(target_os = "windows"))]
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
                    let interval_ms = prev_dispatch_at
                        .map(|t| now_mono.saturating_duration_since(t).as_millis() as u32)
                        .unwrap_or(0);
                    if let Some(prev) = prev_dispatch_at {
                        telemetry.intervals.push(now_mono.saturating_duration_since(prev).as_secs_f64());
                    }
                    prev_dispatch_at = Some(now_mono);
                    last_fired.insert(rule_idx, Instant::now());

                    telemetry.actions.push(key.clone());
                    if telemetry.intervals.len() > MAX_TELEMETRY_WINDOW {
                        telemetry.intervals.remove(0);
                    }
                    if telemetry.actions.len() > MAX_TELEMETRY_WINDOW {
                        telemetry.actions.remove(0);
                    }

                    // Run IntegrityCritic cadence safety check (only enforce entropy collapse when >=2 rules exist).
                    let report = self.critic.analyze(&telemetry);
                    let multi_rule = rules.len() >= 2;
                    let critical_trip =
                        report.fixed_035_artifact || report.periodic_collapse || (multi_rule && report.entropy_collapse);
                    if critical_trip {
                        self.breaker.trip(report.reasons.join(", "));
                        self.authority.fail_closed();
                        *self.last_status_detail.lock().unwrap_or_else(|e| e.into_inner()) =
                            format!("Breaker tripped: {}", report.reasons.join(", "));
                        self.worker_active.store(false, Ordering::Release);
                        self.notify_state();
                        break;
                    }

                    *self.last_status_detail.lock().unwrap_or_else(|e| e.into_inner()) =
                        if target.mode == TargetMode::Windows {
                            format!("Sending to {}", target.title)
                        } else {
                            "Running · Sandbox (Virtual)".into()
                        };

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

                    // Wait randomized flight time in small slices so Pause responds within ~30ms.
                    let flight_sleep_ms = (flight_ms as u64).clamp(60, 450);
                    let slice_end = Instant::now() + Duration::from_millis(flight_sleep_ms);
                    while self.worker_active.load(Ordering::Acquire) && Instant::now() < slice_end
                    {
                        thread::sleep(Duration::from_millis(30));
                    }
                }
                Err(IoError::FocusMismatch { expected, actual }) => {
                    self.waiting_for_focus.store(true, Ordering::Release);
                    let actual_label = if actual.is_empty() { "없음" } else { &actual };
                    *self.last_status_detail.lock().unwrap_or_else(|e| e.into_inner()) =
                        format!("포커스 대기 중: '{expected}' (현재 창: '{actual_label}')");
                    self.notify_state();
                    thread::sleep(Duration::from_millis(120));
                }
                Err(IoError::Authority(_)) => {
                    self.notify_state();
                    thread::sleep(Duration::from_millis(80));
                }
                Err(err) => {
                    self.waiting_for_focus.store(false, Ordering::Release);
                    self.authority.fail_closed();
                    self.breaker.trip(err.to_string());
                    *self.last_status_detail.lock().unwrap_or_else(|e| e.into_inner()) =
                        format!("Stopped: {err}");
                    self.worker_active.store(false, Ordering::Release);
                    self.notify_state();
                    break;
                }
            }
        }
    }
}

fn rule_conditions_match(rule: &InputRule, state: &[f64; STATE_DIM]) -> bool {
    rule.conditions
        .iter()
        .all(|c| state.get(c.state_index).copied().map(|v| c.matches_value(v)).unwrap_or(false))
}

fn now_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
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
        assert!(events.iter().all(|e| e.is_virtual && e.status == "simulated"));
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
}
