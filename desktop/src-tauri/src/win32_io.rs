//! Mockable OS sensor/controller traits, high-precision timing helper, and gated Win32 boundary.

use crate::authority::{ArmedStep, AuthorityError};
use crate::rules::{key_to_vk, normalize_key_name, RuleError};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use thiserror::Error;

/// Extra-info attribution tag stamped onto runner-generated OS events so our own
/// low-level input monitor never misclassifies runner output as human takeover.
pub const RUNNER_MAGIC_EXTRA_INFO: usize = 0xAD00_0001;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    Key,
    Pointer,
    Wait,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KinematicAction {
    pub action_id: String,
    pub kind: ActionKind,
    pub key: Option<String>,
    pub dwell_duration: f64,
    pub inter_action_delay: f64,
    pub pointer_delta: (i32, i32),
}

#[derive(Debug, Error)]
pub enum IoError {
    #[error("authorization failed: {0}")]
    Authority(#[from] AuthorityError),
    #[error("invalid key: {0}")]
    Rule(#[from] RuleError),
    #[error("dwell duration must be finite and between 0 and 5 seconds")]
    InvalidDwell,
    #[error("inter-action delay must be finite and between 0 and 30 seconds")]
    InvalidDelay,
    #[error("key action requires a concrete key name")]
    MissingKey,
    #[error("Windows target execution requires explicit confirmation and exact window title")]
    UnconfirmedTarget,
    #[error("foreground focus or screen bounds mismatch: expected {expected:?}, got {actual:?}")]
    FocusMismatch { expected: String, actual: String },
    #[error("OS input injection failed: {0}")]
    InjectionFailed(String),
    #[error("live OS input injection is only supported on Windows")]
    UnsupportedPlatform,
}

impl KinematicAction {
    pub fn validate(&self) -> Result<(), IoError> {
        if !self.dwell_duration.is_finite() || !(0.0..=5.0).contains(&self.dwell_duration) {
            return Err(IoError::InvalidDwell);
        }
        if !self.inter_action_delay.is_finite() || !(0.0..=30.0).contains(&self.inter_action_delay)
        {
            return Err(IoError::InvalidDelay);
        }
        if self.kind == ActionKind::Key {
            let key = self.key.as_deref().ok_or(IoError::MissingKey)?;
            normalize_key_name(key)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FocusSnapshot {
    pub foreground_title: String,
    pub focus_valid: bool,
    pub screen_bounds_valid: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowTarget {
    pub title: String,
    pub is_virtual: bool,
}

pub trait SensorAdapter: Send + Sync {
    fn focus_snapshot(&self, authorized_title: &str) -> FocusSnapshot;
    fn enumerate_visible_windows(&self) -> Vec<String>;
}

pub trait ControllerAdapter: Send + Sync {
    fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError>;
}

/// Safe in-memory virtual adapter used by default consumer mode and automated tests.
#[derive(Clone, Default)]
pub struct VirtualSandboxAdapter {
    dispatched: Arc<Mutex<Vec<KinematicAction>>>,
}

impl VirtualSandboxAdapter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn dispatched_actions(&self) -> Vec<KinematicAction> {
        self.dispatched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn clear(&self) {
        self.dispatched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

impl SensorAdapter for VirtualSandboxAdapter {
    fn focus_snapshot(&self, authorized_title: &str) -> FocusSnapshot {
        FocusSnapshot {
            foreground_title: authorized_title.to_string(),
            focus_valid: true,
            screen_bounds_valid: true,
        }
    }

    fn enumerate_visible_windows(&self) -> Vec<String> {
        vec![
            "Sandbox (Virtual)".to_string(),
            "I/O Verification Sandbox".to_string(),
        ]
    }
}

impl ControllerAdapter for VirtualSandboxAdapter {
    fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError> {
        action.validate()?;
        step.assert_current()?;
        self.dispatched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(action.clone());
        step.assert_current()?;
        Ok(())
    }
}

/// Explicit safety gate wrapping any Windows target controller.
pub struct AuthorizedWindowController<S: SensorAdapter, C: ControllerAdapter> {
    pub authorized_title: String,
    pub explicitly_confirmed: bool,
    pub sensor: S,
    pub inner: C,
}

impl<S: SensorAdapter, C: ControllerAdapter> ControllerAdapter for AuthorizedWindowController<S, C> {
    fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError> {
        if !self.explicitly_confirmed || self.authorized_title.trim().is_empty() {
            return Err(IoError::UnconfirmedTarget);
        }
        action.validate()?;
        step.assert_current()?;
        let focus = self.sensor.focus_snapshot(&self.authorized_title);
        if !focus.focus_valid
            || !focus.screen_bounds_valid
            || focus.foreground_title != self.authorized_title
        {
            return Err(IoError::FocusMismatch {
                expected: self.authorized_title.clone(),
                actual: focus.foreground_title,
            });
        }
        self.inner.dispatch(action, step)
    }
}

/// Hybrid sleep + short spin-wait tail for sub-millisecond dwell/interval fidelity.
pub fn precise_sleep(duration: Duration) {
    let deadline = Instant::now() + duration;
    let spin_guard = Duration::from_millis(2);
    if duration > spin_guard {
        thread::sleep(duration - spin_guard);
    }
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

pub fn is_extended_key(canonical: &str) -> bool {
    matches!(
        canonical,
        "LEFT"
            | "RIGHT"
            | "UP"
            | "DOWN"
            | "HOME"
            | "END"
            | "PAGE_UP"
            | "PAGE_DOWN"
            | "INSERT"
            | "DELETE"
    )
}

pub fn fallback_scan_code(canonical: &str) -> u16 {
    match canonical {
        "ESC" => 0x01,
        "BACKSPACE" => 0x0E,
        "TAB" => 0x0F,
        "ENTER" => 0x1C,
        "CTRL" => 0x1D,
        "SHIFT" => 0x2A,
        "ALT" => 0x38,
        "SPACE" => 0x39,
        "CAPS_LOCK" => 0x3A,
        "PAUSE" => 0x45,
        "UP" => 0x48,
        "PAGE_UP" => 0x49,
        "LEFT" => 0x4B,
        "RIGHT" => 0x4D,
        "HOME" => 0x47,
        "END" => 0x4F,
        "PAGE_DOWN" => 0x51,
        "INSERT" => 0x52,
        "DELETE" => 0x53,
        "DOWN" => 0x50,
        "a" => 0x1E,
        "b" => 0x30,
        "c" => 0x2E,
        "d" => 0x20,
        "e" => 0x12,
        "f" => 0x21,
        "g" => 0x22,
        "h" => 0x23,
        "i" => 0x17,
        "j" => 0x24,
        "k" => 0x25,
        "l" => 0x26,
        "m" => 0x32,
        "n" => 0x31,
        "o" => 0x18,
        "p" => 0x19,
        "q" => 0x10,
        "r" => 0x13,
        "s" => 0x1F,
        "t" => 0x14,
        "u" => 0x16,
        "v" => 0x2F,
        "w" => 0x11,
        "x" => 0x2D,
        "y" => 0x15,
        "z" => 0x2C,
        "0" => 0x0B,
        "1" => 0x02,
        "2" => 0x03,
        "3" => 0x04,
        "4" => 0x05,
        "5" => 0x06,
        "6" => 0x07,
        "7" => 0x08,
        "8" => 0x09,
        "9" => 0x0A,
        "F1" => 0x3B,
        "F2" => 0x3C,
        "F3" => 0x3D,
        "F4" => 0x3E,
        "F5" => 0x3F,
        "F6" => 0x40,
        "F7" => 0x41,
        "F8" => 0x42,
        "F9" => 0x43,
        "F10" => 0x44,
        "F11" => 0x57,
        "F12" => 0x58,
        _ => {
            let _ = key_to_vk(canonical);
            0
        }
    }
}

/// Enumerates visible OS desktop windows alongside the safe built-in virtual sandbox targets.
pub fn enumerate_target_windows() -> Vec<WindowTarget> {
    let mut targets = vec![WindowTarget {
        title: "Sandbox (Virtual)".to_string(),
        is_virtual: true,
    }];

    #[cfg(target_os = "windows")]
    {
        for title in win32_native::Win32SensorAdapter.enumerate_visible_windows() {
            if !title.eq_ignore_ascii_case("Adaptive Runner")
                && !targets.iter().any(|t| t.title == title)
            {
                targets.push(WindowTarget {
                    title,
                    is_virtual: false,
                });
            }
        }
    }

    targets
}

#[cfg(target_os = "windows")]
pub mod win32_native {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};

    type HWND = isize;
    type HANDLE = isize;
    type HHOOK = isize;

    const INPUT_MOUSE: u32 = 0;
    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const MOUSEEVENTF_MOVE: u32 = 0x0001;
    const MAPVK_VK_TO_VSC: u32 = 0;

    const SM_XVIRTUALSCREEN: i32 = 76;
    const SM_YVIRTUALSCREEN: i32 = 77;
    const SM_CXVIRTUALSCREEN: i32 = 78;
    const SM_CYVIRTUALSCREEN: i32 = 79;

    const WH_KEYBOARD_LL: i32 = 13;
    const WH_MOUSE_LL: i32 = 14;
    const WM_QUIT: u32 = 0x0012;
    const WM_KEYDOWN: usize = 0x0100;
    const WM_SYSKEYDOWN: usize = 0x0104;
    const WM_LBUTTONDOWN: usize = 0x0201;
    const WM_RBUTTONDOWN: usize = 0x0204;
    const WM_MBUTTONDOWN: usize = 0x0207;
    const LLKHF_INJECTED: u32 = 0x0000_0010;
    const LLMHF_INJECTED: u32 = 0x0000_0001;

    #[repr(C)]
    #[derive(Copy, Clone, Default)]
    pub struct RECT {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[repr(C)]
    #[derive(Copy, Clone, Default)]
    pub struct POINT {
        pub x: i32,
        pub y: i32,
    }

    #[repr(C)]
    #[derive(Copy, Clone)]
    pub struct MOUSEINPUT {
        pub dx: i32,
        pub dy: i32,
        pub mouse_data: u32,
        pub dw_flags: u32,
        pub time: u32,
        pub dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Copy, Clone)]
    pub struct KEYBDINPUT {
        pub w_vk: u16,
        pub w_scan: u16,
        pub dw_flags: u32,
        pub time: u32,
        pub dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Copy, Clone)]
    pub union INPUT_UNION {
        pub mi: MOUSEINPUT,
        pub ki: KEYBDINPUT,
    }

    #[repr(C)]
    #[derive(Copy, Clone)]
    pub struct INPUT {
        pub kind: u32,
        pub u: INPUT_UNION,
    }

    #[repr(C)]
    pub struct KBDLLHOOKSTRUCT {
        pub vk_code: u32,
        pub scan_code: u32,
        pub flags: u32,
        pub time: u32,
        pub dw_extra_info: usize,
    }

    #[repr(C)]
    pub struct MSLLHOOKSTRUCT {
        pub pt: POINT,
        pub mouse_data: u32,
        pub flags: u32,
        pub time: u32,
        pub dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct MSG {
        pub hwnd: HWND,
        pub message: u32,
        pub w_param: usize,
        pub l_param: isize,
        pub time: u32,
        pub pt: POINT,
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(lp_enum_func: unsafe extern "system" fn(HWND, isize) -> i32, l_param: isize) -> i32;
        fn IsWindowVisible(hwnd: HWND) -> i32;
        fn GetWindowTextLengthW(hwnd: HWND) -> i32;
        fn GetWindowTextW(hwnd: HWND, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn GetForegroundWindow() -> HWND;
        fn GetWindowRect(hwnd: HWND, lp_rect: *mut RECT) -> i32;
        fn GetSystemMetrics(n_index: i32) -> i32;
        fn MapVirtualKeyW(u_code: u32, u_map_type: u32) -> u32;
        fn SendInput(c_inputs: u32, p_inputs: *const INPUT, cb_size: i32) -> u32;
        fn SetWindowsHookExW(
            id_hook: i32,
            lpfn: unsafe extern "system" fn(i32, usize, isize) -> isize,
            hmod: HANDLE,
            dw_thread_id: u32,
        ) -> HHOOK;
        fn UnhookWindowsHookEx(hhk: HHOOK) -> i32;
        fn CallNextHookEx(hhk: HHOOK, n_code: i32, w_param: usize, l_param: isize) -> isize;
        fn GetMessageW(lp_msg: *mut MSG, hwnd: HWND, msg_filter_min: u32, msg_filter_max: u32) -> i32;
        fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: usize, l_param: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    unsafe extern "system" fn collect_window_proc(hwnd: HWND, l_param: isize) -> i32 {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied > 0 {
            let title = String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string();
            if !title.is_empty() {
                let titles = &mut *(l_param as *mut Vec<String>);
                titles.push(title);
            }
        }
        1
    }

    fn read_window_title(hwnd: HWND) -> String {
        if hwnd == 0 {
            return String::new();
        }
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if copied <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string()
    }

    pub struct Win32SensorAdapter;

    impl SensorAdapter for Win32SensorAdapter {
        fn focus_snapshot(&self, authorized_title: &str) -> FocusSnapshot {
            let fg = unsafe { GetForegroundWindow() };
            let fg_title = read_window_title(fg);
            let focus_valid = !fg_title.is_empty() && fg_title == authorized_title.trim();

            let mut rect = RECT::default();
            let got_rect = fg != 0 && unsafe { GetWindowRect(fg, &mut rect) } != 0;
            let screen_bounds_valid = if got_rect {
                let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
                let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
                let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
                let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
                let width = rect.right - rect.left;
                let height = rect.bottom - rect.top;
                width > 0
                    && height > 0
                    && rect.right > vx
                    && rect.bottom > vy
                    && rect.left < vx + vw
                    && rect.top < vy + vh
            } else {
                false
            };

            FocusSnapshot {
                foreground_title: fg_title,
                focus_valid,
                screen_bounds_valid,
            }
        }

        fn enumerate_visible_windows(&self) -> Vec<String> {
            let mut raw = Vec::<String>::new();
            unsafe {
                EnumWindows(collect_window_proc, (&mut raw as *mut Vec<String>) as isize);
            }
            let mut seen = BTreeSet::new();
            let mut unique = Vec::new();
            for title in raw {
                if seen.insert(title.clone()) {
                    unique.push(title);
                }
            }
            unique
        }
    }

    pub struct Win32SendInputController;

    impl Win32SendInputController {
        fn send_key_event(canonical: &str, pressed: bool) -> Result<(), IoError> {
            let vk = key_to_vk(canonical)?;
            let mapped = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
            let scan = if mapped != 0 {
                mapped
            } else {
                fallback_scan_code(canonical)
            };
            let mut flags = if is_extended_key(canonical) {
                KEYEVENTF_EXTENDEDKEY
            } else {
                0
            };
            if !pressed {
                flags |= KEYEVENTF_KEYUP;
            }
            let input = INPUT {
                kind: INPUT_KEYBOARD,
                u: INPUT_UNION {
                    ki: KEYBDINPUT {
                        w_vk: vk,
                        w_scan: scan,
                        dw_flags: flags,
                        time: 0,
                        dw_extra_info: RUNNER_MAGIC_EXTRA_INFO,
                    },
                },
            };
            let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
            if sent != 1 {
                return Err(IoError::InjectionFailed(format!(
                    "SendInput returned {sent} for key {canonical}"
                )));
            }
            Ok(())
        }

        fn send_mouse_rel(dx: i32, dy: i32) -> Result<(), IoError> {
            let input = INPUT {
                kind: INPUT_MOUSE,
                u: INPUT_UNION {
                    mi: MOUSEINPUT {
                        dx,
                        dy,
                        mouse_data: 0,
                        dw_flags: MOUSEEVENTF_MOVE,
                        time: 0,
                        dw_extra_info: RUNNER_MAGIC_EXTRA_INFO,
                    },
                },
            };
            let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
            if sent != 1 {
                return Err(IoError::InjectionFailed(format!(
                    "SendInput mouse move returned {sent}"
                )));
            }
            Ok(())
        }
    }

    impl ControllerAdapter for Win32SendInputController {
        fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError> {
            action.validate()?;
            step.assert_current()?;
            match action.kind {
                ActionKind::Wait => {
                    precise_sleep(Duration::from_secs_f64(action.dwell_duration));
                    step.assert_current()?;
                }
                ActionKind::Pointer => {
                    let (dx, dy) = action.pointer_delta;
                    Self::send_mouse_rel(dx, dy)?;
                    step.assert_current()?;
                }
                ActionKind::Key => {
                    let raw = action.key.as_deref().ok_or(IoError::MissingKey)?;
                    let canonical = normalize_key_name(raw)?;
                    Self::send_key_event(&canonical, true)?;
                    precise_sleep(Duration::from_secs_f64(action.dwell_duration));
                    // Always release key-up even if human override revoked the step mid-dwell.
                    let release_res = Self::send_key_event(&canonical, false);
                    step.assert_current()?;
                    release_res?;
                }
            }
            Ok(())
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum HookSignal {
        ArmToggle,
        Shutdown,
        HumanInput(Option<u32>),
    }

    static HOOK_ARM_VK: AtomicU16 = AtomicU16::new(0x14); // CAPS_LOCK
    static HOOK_SHUTDOWN_VK: AtomicU16 = AtomicU16::new(0x13); // PAUSE
    static HOOK_ACTIVE: AtomicBool = AtomicBool::new(false);
    static HOOK_SIGNAL_TX: Mutex<Option<std::sync::mpsc::Sender<HookSignal>>> = Mutex::new(None);

    unsafe extern "system" fn ll_keyboard_proc(code: i32, w_param: usize, l_param: isize) -> isize {
        if code >= 0 && l_param != 0 {
            let kb = &*(l_param as *const KBDLLHOOKSTRUCT);
            // Ignore our own SendInput events cleanly via magic extra_info tag.
            let is_runner_event = kb.dw_extra_info == RUNNER_MAGIC_EXTRA_INFO;
            if !is_runner_event && (w_param == WM_KEYDOWN || w_param == WM_SYSKEYDOWN) {
                let arm_vk = HOOK_ARM_VK.load(Ordering::Relaxed) as u32;
                let shut_vk = HOOK_SHUTDOWN_VK.load(Ordering::Relaxed) as u32;
                let sig = if kb.vk_code == shut_vk {
                    Some(HookSignal::Shutdown)
                } else if kb.vk_code == arm_vk {
                    Some(HookSignal::ArmToggle)
                } else if (kb.flags & LLKHF_INJECTED) == 0 && HOOK_ACTIVE.load(Ordering::Relaxed) {
                    Some(HookSignal::HumanInput(Some(kb.vk_code)))
                } else {
                    None
                };
                if let Some(signal) = sig {
                    if let Ok(guard) = HOOK_SIGNAL_TX.try_lock() {
                        if let Some(tx) = guard.as_ref() {
                            let _ = tx.send(signal);
                        }
                    }
                }
            }
        }
        CallNextHookEx(0, code, w_param, l_param)
    }

    unsafe extern "system" fn ll_mouse_proc(code: i32, w_param: usize, l_param: isize) -> isize {
        if code >= 0 && l_param != 0 && HOOK_ACTIVE.load(Ordering::Relaxed) {
            let ms = &*(l_param as *const MSLLHOOKSTRUCT);
            let is_click =
                w_param == WM_LBUTTONDOWN || w_param == WM_RBUTTONDOWN || w_param == WM_MBUTTONDOWN;
            if is_click
                && ms.dw_extra_info != RUNNER_MAGIC_EXTRA_INFO
                && (ms.flags & LLMHF_INJECTED) == 0
            {
                if let Ok(guard) = HOOK_SIGNAL_TX.try_lock() {
                    if let Some(tx) = guard.as_ref() {
                        let _ = tx.send(HookSignal::HumanInput(None));
                    }
                }
            }
        }
        CallNextHookEx(0, code, w_param, l_param)
    }

    pub struct GlobalHookGuard {
        thread_id: Arc<AtomicU32>,
        hooks_installed: Arc<AtomicBool>,
    }

    impl GlobalHookGuard {
        pub fn set_hotkeys(&self, arm_vk: u16, shutdown_vk: u16) {
            HOOK_ARM_VK.store(arm_vk, Ordering::Relaxed);
            HOOK_SHUTDOWN_VK.store(shutdown_vk, Ordering::Relaxed);
        }

        pub fn set_armed(&self, armed: bool) {
            HOOK_ACTIVE.store(armed, Ordering::Relaxed);
        }

        pub fn is_installed(&self) -> bool {
            self.hooks_installed.load(Ordering::Acquire)
        }

        pub fn stop(&self) {
            self.hooks_installed.store(false, Ordering::Release);
            let tid = self.thread_id.load(Ordering::Acquire);
            if tid != 0 {
                unsafe {
                    PostThreadMessageW(tid, WM_QUIT, 0, 0);
                }
            }
        }
    }

    impl Drop for GlobalHookGuard {
        fn drop(&mut self) {
            self.stop();
        }
    }

    pub fn spawn_global_input_monitor<F>(
        arm_vk: u16,
        shutdown_vk: u16,
        on_signal: F,
    ) -> GlobalHookGuard
    where
        F: Fn(HookSignal) + Send + 'static,
    {
        HOOK_ARM_VK.store(arm_vk, Ordering::Relaxed);
        HOOK_SHUTDOWN_VK.store(shutdown_vk, Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel::<HookSignal>();
        if let Ok(mut guard) = HOOK_SIGNAL_TX.lock() {
            *guard = Some(tx);
        }

        let thread_id = Arc::new(AtomicU32::new(0));
        let hooks_installed = Arc::new(AtomicBool::new(false));
        let tid_clone = Arc::clone(&thread_id);
        let installed_clone = Arc::clone(&hooks_installed);

        thread::Builder::new()
            .name("adaptive-win32-hooks".into())
            .spawn(move || unsafe {
                let tid = GetCurrentThreadId();
                tid_clone.store(tid, Ordering::Release);
                let k_hook = SetWindowsHookExW(WH_KEYBOARD_LL, ll_keyboard_proc, 0, 0);
                let m_hook = SetWindowsHookExW(WH_MOUSE_LL, ll_mouse_proc, 0, 0);
                installed_clone.store(k_hook != 0 && m_hook != 0, Ordering::Release);

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, 0, 0, 0) > 0 {}

                installed_clone.store(false, Ordering::Release);
                if k_hook != 0 {
                    UnhookWindowsHookEx(k_hook);
                }
                if m_hook != 0 {
                    UnhookWindowsHookEx(m_hook);
                }
                HOOK_ACTIVE.store(false, Ordering::Relaxed);
            })
            .expect("failed to spawn win32 hook thread");

        thread::Builder::new()
            .name("adaptive-hook-dispatcher".into())
            .spawn(move || {
                while let Ok(sig) = rx.recv() {
                    on_signal(sig);
                }
            })
            .expect("failed to spawn hook signal dispatcher");

        GlobalHookGuard {
            thread_id,
            hooks_installed,
        }
    }

    #[cfg(test)]
    mod win32_tests {
        use super::*;

        #[test]
        fn win32_input_struct_matches_abi_size() {
            #[cfg(target_pointer_width = "64")]
            assert_eq!(std::mem::size_of::<INPUT>(), 40);
            #[cfg(target_pointer_width = "32")]
            assert_eq!(std::mem::size_of::<INPUT>(), 28);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authority::ControlAuthority;

    struct MismatchedFocusSensor;
    impl SensorAdapter for MismatchedFocusSensor {
        fn focus_snapshot(&self, _authorized_title: &str) -> FocusSnapshot {
            FocusSnapshot {
                foreground_title: "Other Window".into(),
                focus_valid: false,
                screen_bounds_valid: true,
            }
        }
        fn enumerate_visible_windows(&self) -> Vec<String> {
            vec!["Other Window".into()]
        }
    }

    fn sample_action() -> KinematicAction {
        KinematicAction {
            action_id: "BATTERY".into(),
            kind: ActionKind::Key,
            key: Some("d".into()),
            dwell_duration: 0.058,
            inter_action_delay: 0.42,
            pointer_delta: (0, 0),
        }
    }

    #[test]
    fn unconfirmed_target_rejects_dispatch() {
        let auth = ControlAuthority::new();
        auth.arm().unwrap();
        let step = auth.begin_authorized_step().unwrap().unwrap();
        let controller = AuthorizedWindowController {
            authorized_title: "Target App".into(),
            explicitly_confirmed: false,
            sensor: VirtualSandboxAdapter::new(),
            inner: VirtualSandboxAdapter::new(),
        };
        assert!(matches!(
            controller.dispatch(&sample_action(), &step),
            Err(IoError::UnconfirmedTarget)
        ));
    }

    #[test]
    fn focus_mismatch_rejects_dispatch() {
        let auth = ControlAuthority::new();
        auth.arm().unwrap();
        let step = auth.begin_authorized_step().unwrap().unwrap();
        let controller = AuthorizedWindowController {
            authorized_title: "Target App".into(),
            explicitly_confirmed: true,
            sensor: MismatchedFocusSensor,
            inner: VirtualSandboxAdapter::new(),
        };
        assert!(matches!(
            controller.dispatch(&sample_action(), &step),
            Err(IoError::FocusMismatch { .. })
        ));
    }

    #[test]
    fn revoked_step_blocks_virtual_dispatch() {
        let auth = ControlAuthority::new();
        auth.arm().unwrap();
        let step = auth.begin_authorized_step().unwrap().unwrap();
        auth.human_input(1.0);
        let sandbox = VirtualSandboxAdapter::new();
        assert!(matches!(
            sandbox.dispatch(&sample_action(), &step),
            Err(IoError::Authority(AuthorityError::StepRevoked))
        ));
        assert!(sandbox.dispatched_actions().is_empty());
    }

    #[test]
    fn scan_codes_and_extended_flags_cover_arrows_and_alpha() {
        assert!(is_extended_key("UP"));
        assert!(!is_extended_key("d"));
        assert_eq!(fallback_scan_code("UP"), 0x48);
        assert_eq!(fallback_scan_code("d"), 0x20);
        assert_eq!(fallback_scan_code("SPACE"), 0x39);
    }

    #[test]
    fn enumerate_target_windows_includes_virtual_sandbox() {
        let list = enumerate_target_windows();
        assert!(!list.is_empty());
        assert_eq!(list[0].title, "Sandbox (Virtual)");
        assert!(list[0].is_virtual);
    }
}
