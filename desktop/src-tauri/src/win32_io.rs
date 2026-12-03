//! Mockable OS sensor/controller traits, high-precision timing helper, and gated Win32 boundary.

use crate::authority::{ArmedStep, AuthorityError};
#[cfg(target_os = "windows")]
use crate::rules::chord_key_names;
use crate::rules::{key_to_vk, normalize_key_name, RuleError};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Cross-platform atomic emergency shutdown latch (set by OS safety hook or test/control plane,
/// consumed once by the runtime worker loop to guarantee fail-closed preemption).
static ATOMIC_EMERGENCY_SHUTDOWN: AtomicBool = AtomicBool::new(false);

pub fn trigger_atomic_emergency_shutdown() {
    ATOMIC_EMERGENCY_SHUTDOWN.store(true, Ordering::SeqCst);
}

pub fn take_atomic_emergency_shutdown() -> bool {
    ATOMIC_EMERGENCY_SHUTDOWN.swap(false, Ordering::SeqCst)
}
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
    Click,
    Wait,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "space", rename_all = "snake_case")]
pub enum PointerTarget {
    WindowNormalized {
        u: f64,
        v: f64,
        target_width_px: f64,
    },
    WindowClient {
        x: i32,
        y: i32,
        target_width_px: f64,
    },
    Relative {
        dx: i32,
        dy: i32,
        target_width_px: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientBounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedPointerTarget {
    pub screen_x: i32,
    pub screen_y: i32,
    pub target_dx: i32,
    pub target_dy: i32,
    pub target_width_px: f64,
    pub dpi: f64,
}

impl PointerTarget {
    pub fn target_width_px(&self) -> f64 {
        match self {
            Self::WindowNormalized {
                target_width_px, ..
            }
            | Self::WindowClient {
                target_width_px, ..
            }
            | Self::Relative {
                target_width_px, ..
            } => *target_width_px,
        }
    }

    fn validate(&self) -> Result<(), IoError> {
        let width = self.target_width_px();
        if !width.is_finite() || width <= 0.0 {
            return Err(IoError::InvalidPointerTarget);
        }
        if let Self::WindowNormalized { u, v, .. } = self {
            if !u.is_finite()
                || !v.is_finite()
                || !(0.0..=1.0).contains(u)
                || !(0.0..=1.0).contains(v)
            {
                return Err(IoError::InvalidPointerTarget);
            }
        }
        Ok(())
    }
}

pub fn resolve_pointer_target(
    target: &PointerTarget,
    client: ClientBounds,
    cursor_x: i32,
    cursor_y: i32,
    dpi: f64,
) -> Result<ResolvedPointerTarget, IoError> {
    target.validate()?;
    let client_width = client.right as i64 - client.left as i64;
    let client_height = client.bottom as i64 - client.top as i64;
    if !dpi.is_finite() || dpi <= 0.0 || client_width <= 0 || client_height <= 0 {
        return Err(IoError::InvalidPointerTarget);
    }
    let scale = dpi / 96.0;
    let scaled_target_width = target.target_width_px() * scale;
    if !scaled_target_width.is_finite() || scaled_target_width <= 0.0 {
        return Err(IoError::InvalidPointerTarget);
    }
    let (screen_x, screen_y) = match target {
        PointerTarget::WindowNormalized { u, v, .. } => (
            client.left as f64 + (u * (client_width - 1) as f64).round(),
            client.top as f64 + (v * (client_height - 1) as f64).round(),
        ),
        PointerTarget::WindowClient { x, y, .. } => (
            client.left as f64 + *x as f64,
            client.top as f64 + *y as f64,
        ),
        PointerTarget::Relative { dx, dy, .. } => (
            cursor_x as f64 + (*dx as f64 * scale).round(),
            cursor_y as f64 + (*dy as f64 * scale).round(),
        ),
    };
    if !screen_x.is_finite()
        || !screen_y.is_finite()
        || screen_x < client.left as f64
        || screen_x >= client.right as f64
        || screen_y < client.top as f64
        || screen_y >= client.bottom as f64
    {
        return Err(IoError::OutOfTargetBounds);
    }
    let screen_x = screen_x.round() as i32;
    let screen_y = screen_y.round() as i32;
    Ok(ResolvedPointerTarget {
        screen_x,
        screen_y,
        target_dx: screen_x.saturating_sub(cursor_x),
        target_dy: screen_y.saturating_sub(cursor_y),
        target_width_px: target.target_width_px() * scale,
        dpi,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KinematicAction {
    pub action_id: String,
    pub kind: ActionKind,
    pub key: Option<String>,
    pub dwell_duration: f64,
    pub inter_action_delay: f64,
    pub pointer_delta: (i32, i32),
    #[serde(default)]
    pub pointer_target: Option<PointerTarget>,
    #[serde(default)]
    pub mouse_button: Option<MouseButton>,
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
    #[error("pointer target is invalid")]
    InvalidPointerTarget,
    #[error("pointer target resolves outside the authorized client window")]
    OutOfTargetBounds,
    #[error("hardware HID link lost: {0}")]
    HardwareLinkLost(String),
    #[error("raw input device attribution is unavailable: {0}")]
    DeviceAttributionUnavailable(String),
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
        if matches!(self.kind, ActionKind::Pointer | ActionKind::Click) {
            if let Some(target) = &self.pointer_target {
                target.validate()?;
            }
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

impl<C: ControllerAdapter + ?Sized> ControllerAdapter for Arc<C> {
    fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError> {
        (**self).dispatch(action, step)
    }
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

impl<S: SensorAdapter, C: ControllerAdapter> ControllerAdapter
    for AuthorizedWindowController<S, C>
{
    fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError> {
        if !self.explicitly_confirmed || self.authorized_title.trim().is_empty() {
            return Err(IoError::UnconfirmedTarget);
        }
        action.validate()?;
        step.assert_current()?;
        let focus = self.sensor.focus_snapshot(&self.authorized_title);
        let norm_fg = focus
            .foreground_title
            .trim()
            .trim_start_matches('*')
            .trim_start_matches('●')
            .trim();
        let norm_auth = self
            .authorized_title
            .trim()
            .trim_start_matches('*')
            .trim_start_matches('●')
            .trim();
        if !focus.focus_valid
            || !focus.screen_bounds_valid
            || norm_fg.is_empty()
            || norm_fg != norm_auth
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
            | "RCTRL"
            | "RALT"
            | "LWIN"
            | "RWIN"
            | "MENU"
            | "PRINT_SCREEN"
            | "NUMPAD_DIV"
            | "NUMPAD_ENTER"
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
        "LSHIFT" => 0x2A,
        "RSHIFT" => 0x36,
        "LCTRL" | "RCTRL" => 0x1D,
        "LALT" | "RALT" => 0x38,
        "GRAVE" => 0x29,
        "MINUS" => 0x0C,
        "EQUAL" => 0x0D,
        "LBRACKET" => 0x1A,
        "RBRACKET" => 0x1B,
        "BACKSLASH" => 0x2B,
        "SEMICOLON" => 0x27,
        "APOSTROPHE" => 0x28,
        "COMMA" => 0x33,
        "PERIOD" => 0x34,
        "SLASH" => 0x35,
        "PRINT_SCREEN" => 0x37,
        "SCROLL_LOCK" => 0x46,
        "NUM_LOCK" => 0x45,
        "LWIN" => 0x5B,
        "RWIN" => 0x5C,
        "MENU" => 0x5D,
        "NUMPAD_ENTER" => 0x1C,
        "NUMPAD_DIV" => 0x35,
        "NUMPAD_MUL" => 0x37,
        "NUMPAD_SUB" => 0x4A,
        "NUMPAD_ADD" => 0x4E,
        "NUMPAD_DEC" => 0x53,
        "NUMPAD0" => 0x52,
        "NUMPAD1" => 0x4F,
        "NUMPAD2" => 0x50,
        "NUMPAD3" => 0x51,
        "NUMPAD4" => 0x4B,
        "NUMPAD5" => 0x4C,
        "NUMPAD6" => 0x4D,
        "NUMPAD7" => 0x47,
        "NUMPAD8" => 0x48,
        "NUMPAD9" => 0x49,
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
    #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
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
    use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering};

    type HWND = isize;
    type HANDLE = isize;
    type HHOOK = isize;

    const INPUT_MOUSE: u32 = 0;
    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const MOUSEEVENTF_MOVE: u32 = 0x0001;
    const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
    const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
    const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
    const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
    const MOUSEEVENTF_MIDDLEDOWN: u32 = 0x0020;
    const MOUSEEVENTF_MIDDLEUP: u32 = 0x0040;
    const MOUSEEVENTF_VIRTUALDESK: u32 = 0x4000;
    const MOUSEEVENTF_ABSOLUTE: u32 = 0x8000;
    const MAPVK_VK_TO_VSC: u32 = 0;

    const SM_XVIRTUALSCREEN: i32 = 76;
    const SM_YVIRTUALSCREEN: i32 = 77;
    const SM_CXVIRTUALSCREEN: i32 = 78;
    const SM_CYVIRTUALSCREEN: i32 = 79;

    const WH_KEYBOARD_LL: i32 = 13;
    const WH_MOUSE_LL: i32 = 14;
    const WM_QUIT: u32 = 0x0012;
    const WM_KEYDOWN: usize = 0x0100;
    const WM_KEYUP: usize = 0x0101;
    const WM_SYSKEYDOWN: usize = 0x0104;
    const WM_SYSKEYUP: usize = 0x0105;
    const WM_MOUSEMOVE: usize = 0x0200;
    const WM_LBUTTONDOWN: usize = 0x0201;
    const WM_LBUTTONUP: usize = 0x0202;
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
        fn EnumWindows(
            lp_enum_func: unsafe extern "system" fn(HWND, isize) -> i32,
            l_param: isize,
        ) -> i32;
        fn IsWindowVisible(hwnd: HWND) -> i32;
        fn GetWindowTextLengthW(hwnd: HWND) -> i32;
        fn GetWindowTextW(hwnd: HWND, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn GetForegroundWindow() -> HWND;
        fn GetWindowRect(hwnd: HWND, lp_rect: *mut RECT) -> i32;
        fn GetClientRect(hwnd: HWND, lp_rect: *mut RECT) -> i32;
        fn ClientToScreen(hwnd: HWND, lp_point: *mut POINT) -> i32;
        fn GetCursorPos(lp_point: *mut POINT) -> i32;
        fn GetDpiForWindow(hwnd: HWND) -> u32;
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
        fn GetMessageW(
            lp_msg: *mut MSG,
            hwnd: HWND,
            msg_filter_min: u32,
            msg_filter_max: u32,
        ) -> i32;
        fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: usize, l_param: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    unsafe extern "system" fn collect_window_proc(hwnd: HWND, l_param: isize) -> i32 {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if IsWindowVisible(hwnd) == 0 || l_param == 0 {
                return;
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return;
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if copied > 0 {
                let title = String::from_utf16_lossy(&buf[..copied as usize])
                    .trim()
                    .to_string();
                if !title.is_empty() {
                    let titles = &mut *(l_param as *mut Vec<String>);
                    titles.push(title);
                }
            }
        }));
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
        String::from_utf16_lossy(&buf[..copied as usize])
            .trim()
            .to_string()
    }

    pub struct Win32SensorAdapter;

    impl SensorAdapter for Win32SensorAdapter {
        fn focus_snapshot(&self, authorized_title: &str) -> FocusSnapshot {
            let fg = unsafe { GetForegroundWindow() };
            let fg_title = read_window_title(fg);
            let norm_fg = fg_title.trim().trim_start_matches('*').trim_start_matches('●').trim();
            let norm_auth = authorized_title.trim().trim_start_matches('*').trim_start_matches('●').trim();
            let focus_valid = !norm_fg.is_empty() && norm_fg == norm_auth;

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

    #[derive(Clone)]
    pub struct Win32SendInputController {
        motor: Arc<Mutex<crate::motor::HumanMotorEngine>>,
    }

    impl Win32SendInputController {
        pub fn with_motor(motor: Arc<Mutex<crate::motor::HumanMotorEngine>>) -> Self {
            Self { motor }
        }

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

        fn send_mouse_absolute(x: i32, y: i32) -> Result<(), IoError> {
            let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
            let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
            let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
            let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
            if width <= 1 || height <= 1 {
                return Err(IoError::InjectionFailed(
                    "virtual screen bounds unavailable".into(),
                ));
            }
            let input = INPUT {
                kind: INPUT_MOUSE,
                u: INPUT_UNION {
                    mi: MOUSEINPUT {
                        dx: (((x - left) as i64 * 65535) / (width - 1) as i64).clamp(0, 65535)
                            as i32,
                        dy: (((y - top) as i64 * 65535) / (height - 1) as i64).clamp(0, 65535)
                            as i32,
                        mouse_data: 0,
                        dw_flags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        time: 0,
                        dw_extra_info: RUNNER_MAGIC_EXTRA_INFO,
                    },
                },
            };
            let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
            if sent != 1 {
                return Err(IoError::InjectionFailed(format!(
                    "SendInput absolute mouse returned {sent}"
                )));
            }
            Ok(())
        }

        fn send_mouse_button(button: MouseButton, pressed: bool) -> Result<(), IoError> {
            let flags = match (button, pressed) {
                (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
                (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
                (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
                (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
                (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
            };
            let input = INPUT {
                kind: INPUT_MOUSE,
                u: INPUT_UNION {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouse_data: 0,
                        dw_flags: flags,
                        time: 0,
                        dw_extra_info: RUNNER_MAGIC_EXTRA_INFO,
                    },
                },
            };
            let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
            if sent != 1 {
                return Err(IoError::InjectionFailed(format!(
                    "SendInput mouse button returned {sent}"
                )));
            }
            Ok(())
        }

        fn resolve_focused_pointer(
            target: &PointerTarget,
        ) -> Result<(ResolvedPointerTarget, POINT), IoError> {
            let hwnd = unsafe { GetForegroundWindow() };
            if hwnd == 0 {
                return Err(IoError::OutOfTargetBounds);
            }
            let mut rect = RECT::default();
            if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
                return Err(IoError::OutOfTargetBounds);
            }
            let mut upper_left = POINT {
                x: rect.left,
                y: rect.top,
            };
            let mut lower_right = POINT {
                x: rect.right,
                y: rect.bottom,
            };
            if unsafe { ClientToScreen(hwnd, &mut upper_left) } == 0
                || unsafe { ClientToScreen(hwnd, &mut lower_right) } == 0
            {
                return Err(IoError::OutOfTargetBounds);
            }
            let mut cursor = POINT::default();
            if unsafe { GetCursorPos(&mut cursor) } == 0 {
                return Err(IoError::OutOfTargetBounds);
            }
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f64;
            let client = ClientBounds {
                left: upper_left.x,
                top: upper_left.y,
                right: lower_right.x,
                bottom: lower_right.y,
            };
            let resolved = resolve_pointer_target(target, client, cursor.x, cursor.y, dpi)?;
            Ok((resolved, cursor))
        }

        fn send_pointer_plan(
            &self,
            target: &PointerTarget,
            step: &ArmedStep,
        ) -> Result<(), IoError> {
            let (resolved, cursor) = Self::resolve_focused_pointer(target)?;
            let plan = self
                .motor
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .plan_mouse_movement(
                    resolved.target_dx,
                    resolved.target_dy,
                    resolved.target_width_px,
                    96.0,
                )
                .map_err(|_error| IoError::InvalidPointerTarget)?;
            let mut x = cursor.x;
            let mut y = cursor.y;
            for part in plan {
                step.assert_current()?;
                x = x.saturating_add(part.dx);
                y = y.saturating_add(part.dy);
                Self::send_mouse_absolute(x, y)?;
                precise_sleep(Duration::from_millis(part.dt_ms as u64));
            }
            step.assert_current()?;
            Ok(())
        }

        fn send_key_chord(
            &self,
            canonical: &str,
            dwell: Duration,
            step: &ArmedStep,
        ) -> Result<(), IoError> {
            let mut keys = chord_key_names(canonical)?;
            let main_key = keys.pop().ok_or(IoError::MissingKey)?;
            let mut held = Vec::new();
            for modifier in keys {
                if let Err(error) = step.assert_current() {
                    Self::release_held_keys(&mut held);
                    return Err(error.into());
                }
                if let Err(error) = Self::send_key_event(&modifier, true) {
                    Self::release_held_keys(&mut held);
                    return Err(error);
                }
                held.push(modifier);
            }
            if !held.is_empty() {
                precise_sleep(Duration::from_millis(chord_stagger_ms(12, 35)));
            }
            if let Err(error) = step.assert_current() {
                Self::release_held_keys(&mut held);
                return Err(error.into());
            }
            if let Err(error) = Self::send_key_event(&main_key, true) {
                Self::release_held_keys(&mut held);
                return Err(error);
            }
            held.push(main_key.clone());
            precise_sleep(dwell);
            if let Err(error) = Self::send_key_event(&main_key, false) {
                Self::release_held_keys(&mut held);
                return Err(error);
            }
            held.pop();
            if let Err(error) = step.assert_current() {
                Self::release_held_keys(&mut held);
                return Err(error.into());
            }
            if !held.is_empty() {
                precise_sleep(Duration::from_millis(chord_stagger_ms(10, 28)));
            }
            let mut release_error = None;
            while let Some(modifier) = held.pop() {
                if let Err(error) = Self::send_key_event(&modifier, false) {
                    release_error = Some(error);
                }
            }
            step.assert_current()?;
            if let Some(error) = release_error {
                return Err(error);
            }
            Ok(())
        }

        fn release_held_keys(held: &mut Vec<String>) {
            while let Some(key) = held.pop() {
                let _ = Self::send_key_event(&key, false);
            }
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
                    if let Some(target) = &action.pointer_target {
                        self.send_pointer_plan(target, step)?;
                    } else {
                        let (dx, dy) = action.pointer_delta;
                        Self::send_mouse_rel(dx, dy)?;
                        step.assert_current()?;
                    }
                }
                ActionKind::Key => {
                    let raw = action.key.as_deref().ok_or(IoError::MissingKey)?;
                    let canonical = normalize_key_name(raw)?;
                    self.send_key_chord(
                        &canonical,
                        Duration::from_secs_f64(action.dwell_duration),
                        step,
                    )?;
                }
                ActionKind::Click => {
                    if let Some(target) = &action.pointer_target {
                        self.send_pointer_plan(target, step)?;
                    } else {
                        let transfer = self
                            .motor
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .hand_transfer_to_mouse_ms();
                        precise_sleep(Duration::from_millis(transfer as u64));
                    }
                    let dwell = self
                        .motor
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .sample_mouse_click_dwell_ms();
                    step.assert_current()?;
                    let button = action.mouse_button.unwrap_or_default();
                    Self::send_mouse_button(button, true)?;
                    precise_sleep(Duration::from_millis(dwell as u64));
                    let release_result = Self::send_mouse_button(button, false);
                    step.assert_current()?;
                    release_result?;
                }
            }
            Ok(())
        }
    }

    static CHORD_STAGGER_STATE: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);

    fn chord_stagger_ms(minimum: u64, maximum: u64) -> u64 {
        let time_seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos() as u64;
        let mut value = CHORD_STAGGER_STATE.fetch_add(time_seed | 1, Ordering::Relaxed) ^ time_seed;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        minimum + value % (maximum - minimum + 1)
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum MouseHookKind {
        Move,
        LeftDown,
        LeftUp,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum HookSignal {
        ArmToggle,
        Shutdown,
        HumanInput(Option<u32>),
        HumanKeyHabit {
            vk_code: u32,
            pressed: bool,
            time_ms: u32,
        },
        HumanMouseHabit {
            x: i32,
            y: i32,
            kind: MouseHookKind,
            time_ms: u32,
        },
    }

    static HOOK_ARM_VK: AtomicU16 = AtomicU16::new(0x14); // CAPS_LOCK
    static HOOK_SHUTDOWN_VK: AtomicU16 = AtomicU16::new(0x13); // PAUSE
    static HOOK_ACTIVE: AtomicBool = AtomicBool::new(false);
    static RAW_INPUT_ATTRIBUTION_ACTIVE: AtomicBool = AtomicBool::new(false);
    static LAST_MOUSE_MOVE_SAMPLE_MS: AtomicU32 = AtomicU32::new(0);
    static HOOK_SIGNAL_TX: Mutex<Option<std::sync::mpsc::Sender<HookSignal>>> = Mutex::new(None);
    static SAFETY_SIGNAL_TX: Mutex<Option<std::sync::mpsc::Sender<HookSignal>>> = Mutex::new(None);
    pub use super::{take_atomic_emergency_shutdown, trigger_atomic_emergency_shutdown};

    pub fn set_raw_input_attribution_active(active: bool) {
        RAW_INPUT_ATTRIBUTION_ACTIVE.store(active, Ordering::Release);
    }

    unsafe extern "system" fn ll_keyboard_proc(code: i32, w_param: usize, l_param: isize) -> isize {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if code >= 0 && l_param != 0 {
                let kb = &*(l_param as *const KBDLLHOOKSTRUCT);
                const VK_PROCESSKEY: u32 = 0xE5;
                const MAPVK_VSC_TO_VK_EX: u32 = 3;
                let effective_vk = if kb.vk_code == VK_PROCESSKEY && kb.scan_code != 0 {
                    let mapped = MapVirtualKeyW(kb.scan_code, MAPVK_VSC_TO_VK_EX);
                    if mapped != 0 { mapped } else { kb.vk_code }
                } else {
                    kb.vk_code
                };
                let is_runner_event = kb.dw_extra_info == RUNNER_MAGIC_EXTRA_INFO;
                let is_hardware_human = !is_runner_event && (kb.flags & LLKHF_INJECTED) == 0;
                let is_down = w_param == WM_KEYDOWN || w_param == WM_SYSKEYDOWN;
                let is_up = w_param == WM_KEYUP || w_param == WM_SYSKEYUP;

                if !is_runner_event && is_down {
                    let arm_vk = HOOK_ARM_VK.load(Ordering::Relaxed) as u32;
                    let shut_vk = HOOK_SHUTDOWN_VK.load(Ordering::Relaxed) as u32;
                    if kb.vk_code == shut_vk {
                        trigger_atomic_emergency_shutdown();
                        if let Ok(guard) = SAFETY_SIGNAL_TX.lock() {
                            if let Some(tx) = guard.as_ref() {
                                let _ = tx.send(HookSignal::Shutdown);
                            }
                        }
                    } else if kb.vk_code == arm_vk {
                        if let Ok(guard) = SAFETY_SIGNAL_TX.lock() {
                            if let Some(tx) = guard.as_ref() {
                                let _ = tx.send(HookSignal::ArmToggle);
                            }
                        }
                    } else if is_hardware_human
                        && HOOK_ACTIVE.load(Ordering::Relaxed)
                        && !RAW_INPUT_ATTRIBUTION_ACTIVE.load(Ordering::Relaxed)
                    {
                        if let Ok(guard) = SAFETY_SIGNAL_TX.lock() {
                            if let Some(tx) = guard.as_ref() {
                                let _ = tx.send(HookSignal::HumanInput(Some(kb.vk_code)));
                            }
                        }
                    } else if is_hardware_human && !HOOK_ACTIVE.load(Ordering::Relaxed) {
                        if let Ok(guard) = HOOK_SIGNAL_TX.lock() {
                            if let Some(tx) = guard.as_ref() {
                                let _ = tx.send(HookSignal::HumanKeyHabit {
                                    vk_code: effective_vk,
                                    pressed: true,
                                    time_ms: kb.time,
                                });
                            }
                        }
                    }
                } else if is_hardware_human && is_up && !HOOK_ACTIVE.load(Ordering::Relaxed) {
                    if let Ok(guard) = HOOK_SIGNAL_TX.lock() {
                        if let Some(tx) = guard.as_ref() {
                            let _ = tx.send(HookSignal::HumanKeyHabit {
                                vk_code: effective_vk,
                                pressed: false,
                                time_ms: kb.time,
                            });
                        }
                    }
                }
            }
        }));
        CallNextHookEx(0, code, w_param, l_param)
    }

    unsafe extern "system" fn ll_mouse_proc(code: i32, w_param: usize, l_param: isize) -> isize {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if code >= 0 && l_param != 0 {
                let ms = &*(l_param as *const MSLLHOOKSTRUCT);
                let is_hardware_human =
                    ms.dw_extra_info != RUNNER_MAGIC_EXTRA_INFO && (ms.flags & LLMHF_INJECTED) == 0;
                if is_hardware_human {
                    if HOOK_ACTIVE.load(Ordering::Relaxed) {
                        if !RAW_INPUT_ATTRIBUTION_ACTIVE.load(Ordering::Relaxed) {
                            let is_click = w_param == WM_LBUTTONDOWN
                                || w_param == WM_RBUTTONDOWN
                                || w_param == WM_MBUTTONDOWN;
                            if is_click {
                                if let Ok(guard) = SAFETY_SIGNAL_TX.lock() {
                                    if let Some(tx) = guard.as_ref() {
                                        let _ = tx.send(HookSignal::HumanInput(None));
                                    }
                                }
                            }
                        }
                    } else {
                        let habit_kind = match w_param {
                            WM_LBUTTONDOWN => Some(MouseHookKind::LeftDown),
                            WM_LBUTTONUP => Some(MouseHookKind::LeftUp),
                            WM_MOUSEMOVE => {
                                let prev = LAST_MOUSE_MOVE_SAMPLE_MS.load(Ordering::Relaxed);
                                if ms.time.wrapping_sub(prev) >= 12 {
                                    LAST_MOUSE_MOVE_SAMPLE_MS.store(ms.time, Ordering::Relaxed);
                                    Some(MouseHookKind::Move)
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        };
                        if let Some(kind) = habit_kind {
                            if let Ok(guard) = HOOK_SIGNAL_TX.lock() {
                                if let Some(tx) = guard.as_ref() {
                                    let _ = tx.send(HookSignal::HumanMouseHabit {
                                        x: ms.pt.x,
                                        y: ms.pt.y,
                                        kind,
                                        time_ms: ms.time,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }));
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
        F: Fn(HookSignal) + Send + Sync + 'static,
    {
        HOOK_ARM_VK.store(arm_vk, Ordering::Relaxed);
        HOOK_SHUTDOWN_VK.store(shutdown_vk, Ordering::Relaxed);
        let (habit_tx, habit_rx) = std::sync::mpsc::channel::<HookSignal>();
        if let Ok(mut guard) = HOOK_SIGNAL_TX.lock() {
            *guard = Some(habit_tx);
        }
        let (safety_tx, safety_rx) = std::sync::mpsc::channel::<HookSignal>();
        if let Ok(mut guard) = SAFETY_SIGNAL_TX.lock() {
            *guard = Some(safety_tx);
        }

        let thread_id = Arc::new(AtomicU32::new(0));
        let hooks_installed = Arc::new(AtomicBool::new(false));
        let tid_clone = Arc::clone(&thread_id);
        let installed_clone = Arc::clone(&hooks_installed);
        let on_signal_shared = Arc::new(on_signal);
        let on_safety = Arc::clone(&on_signal_shared);

        let _ = thread::Builder::new()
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
            });

        let _ = thread::Builder::new()
            .name("adaptive-safety-dispatcher".into())
            .spawn(move || {
                while let Ok(sig) = safety_rx.recv() {
                    on_safety(sig);
                }
            });

        let _ = thread::Builder::new()
            .name("adaptive-hook-dispatcher".into())
            .spawn(move || {
                while let Ok(sig) = habit_rx.recv() {
                    on_signal_shared(sig);
                }
            });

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
            pointer_target: None,
            mouse_button: None,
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
        assert!(is_extended_key("RCTRL"));
        assert!(is_extended_key("NUMPAD_DIV"));
        assert_eq!(fallback_scan_code("GRAVE"), 0x29);
        assert_eq!(fallback_scan_code("NUMPAD7"), 0x47);
        assert_eq!(fallback_scan_code("RSHIFT"), 0x36);
    }

    #[test]
    fn fallback_scan_codes_cover_the_ansi_104_physical_domain() {
        for key in crate::motor::ANSI_104_KEY_NAMES {
            let canonical = normalize_key_name(key).unwrap();
            assert!(key_to_vk(key).is_ok(), "missing virtual key: {key}");
            assert_ne!(
                fallback_scan_code(&canonical),
                0,
                "missing scan code: {key}"
            );
        }
    }

    #[test]
    fn pointer_targets_resolve_dpi_and_reject_client_boundary_escape() {
        let client = ClientBounds {
            left: 100,
            top: 50,
            right: 500,
            bottom: 350,
        };
        let normalized = resolve_pointer_target(
            &PointerTarget::WindowNormalized {
                u: 1.0,
                v: 0.0,
                target_width_px: 20.0,
            },
            client,
            120,
            80,
            144.0,
        )
        .unwrap();
        assert_eq!((normalized.screen_x, normalized.screen_y), (499, 50));
        assert_eq!((normalized.target_dx, normalized.target_dy), (379, -30));
        assert_eq!(normalized.target_width_px, 30.0);

        let relative = resolve_pointer_target(
            &PointerTarget::Relative {
                dx: 20,
                dy: 10,
                target_width_px: 8.0,
            },
            client,
            200,
            100,
            144.0,
        )
        .unwrap();
        assert_eq!((relative.screen_x, relative.screen_y), (230, 115));

        assert!(matches!(
            resolve_pointer_target(
                &PointerTarget::WindowClient {
                    x: 400,
                    y: 10,
                    target_width_px: 12.0
                },
                client,
                120,
                80,
                96.0,
            ),
            Err(IoError::OutOfTargetBounds)
        ));
    }

    #[test]
    fn pointer_target_rejects_non_finite_coordinates_and_dpi() {
        let bounds = ClientBounds {
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        };
        assert!(matches!(
            resolve_pointer_target(
                &PointerTarget::WindowNormalized {
                    u: f64::NAN,
                    v: 0.5,
                    target_width_px: 4.0
                },
                bounds,
                5,
                5,
                96.0,
            ),
            Err(IoError::InvalidPointerTarget)
        ));
        assert!(matches!(
            resolve_pointer_target(
                &PointerTarget::WindowNormalized {
                    u: 0.5,
                    v: 0.5,
                    target_width_px: 4.0
                },
                bounds,
                5,
                5,
                f64::INFINITY,
            ),
            Err(IoError::InvalidPointerTarget)
        ));
    }

    #[test]
    fn key_actions_validate_canonical_modifier_chords() {
        let mut action = sample_action();
        action.key = Some("shift+d".into());
        assert!(action.validate().is_ok());
        action.key = Some("CTRL+SHIFT".into());
        assert!(action.validate().is_err());
    }

    #[test]
    fn enumerate_target_windows_includes_virtual_sandbox() {
        let list = enumerate_target_windows();
        assert!(!list.is_empty());
        assert_eq!(list[0].title, "Sandbox (Virtual)");
        assert!(list[0].is_virtual);
    }
}
