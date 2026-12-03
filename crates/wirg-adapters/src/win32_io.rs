//! OS Input/Output adapter isolating Win32 FFI and Korean IME `VK_PROCESSKEY` fallback.

use wirg_abi::KeyCode;

/// Virtual-key code emitted by Windows IME when composing Hangul/CJK text.
pub const VK_PROCESSKEY: u16 = 0xE5;

/// Resolves a raw virtual-key code into a canonical [`KeyCode`], falling back to a
/// scan-code-translated virtual key when Windows IME masks the key as `VK_PROCESSKEY` (`0xE5`).
#[must_use]
pub fn resolve_vk_with_ime_fallback(
    vk_code: u16,
    mapped_from_scancode: Option<u16>,
) -> Option<KeyCode> {
    let effective_vk = if vk_code == VK_PROCESSKEY {
        mapped_from_scancode.filter(|&vk| vk != 0 && vk != VK_PROCESSKEY)?
    } else {
        vk_code
    };
    vk_to_key_code(effective_vk)
}

/// Converts a Windows Virtual-Key code into a canonical [`KeyCode`].
#[must_use]
pub fn vk_to_key_code(vk: u16) -> Option<KeyCode> {
    let label = match vk {
        0x14 => "CAPS_LOCK".to_string(),
        0x13 => "PAUSE".to_string(),
        0x20 => "SPACE".to_string(),
        0x0D => "ENTER".to_string(),
        0x1B => "ESC".to_string(),
        0x09 => "TAB".to_string(),
        0x30..=0x39 | 0x41..=0x5A => {
            let ch = char::from(u8::try_from(vk).ok()?);
            ch.to_string()
        }
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        _ => return None,
    };
    KeyCode::new(label).ok()
}

/// Converts a canonical [`KeyCode`] back into a Windows Virtual-Key code.
#[must_use]
pub fn key_code_to_vk(key: &KeyCode) -> Option<u16> {
    let s = key.as_str();
    match s {
        "CAPS_LOCK" => Some(0x14),
        "PAUSE" => Some(0x13),
        "SPACE" => Some(0x20),
        "ENTER" => Some(0x0D),
        "ESC" => Some(0x1B),
        "TAB" => Some(0x09),
        _ if s.len() == 1 => {
            let b = s.as_bytes()[0];
            if b.is_ascii_digit() || b.is_ascii_uppercase() {
                Some(u16::from(b))
            } else {
                None
            }
        }
        _ if s.starts_with('F') => {
            let num: u16 = s[1..].parse().ok()?;
            if (1..=12).contains(&num) {
                Some(0x6F + num)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(windows)]
mod platform {
    #![allow(unsafe_code)]

    use std::collections::BTreeSet;
    use std::mem::size_of;

    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        MAPVK_VSC_TO_VK_EX,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, IsWindowVisible,
    };
    use wirg_abi::{
        AbiError, InputAction, InputOutputPort, KeyCode, TargetKind, TargetWindowId,
        TargetWindowInfo,
    };

    use super::key_code_to_vk;

    /// Production Windows `InputOutputPort` backed by Win32 `EnumWindows` / `SendInput`.
    #[derive(Debug, Default)]
    pub struct Win32IoAdapter {
        held_keys: BTreeSet<KeyCode>,
    }

    impl Win32IoAdapter {
        /// Creates a new Windows I/O adapter.
        #[must_use]
        pub const fn new() -> Self {
            Self {
                held_keys: BTreeSet::new(),
            }
        }

        /// Translates a hardware scan code via Win32 `MapVirtualKeyW(MAPVK_VSC_TO_VK_EX)`.
        #[must_use]
        pub fn map_scancode_to_vk(scan_code: u32) -> Option<u16> {
            let mapped = unsafe { MapVirtualKeyW(scan_code, MAPVK_VSC_TO_VK_EX) };
            u16::try_from(mapped).ok().filter(|&v| v != 0)
        }

        fn send_vk(vk: u16, key_up: bool) -> Result<(), AbiError> {
            let flags = if key_up { KEYEVENTF_KEYUP } else { 0 };
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            let sent = unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) };
            if sent == 1 {
                Ok(())
            } else {
                Err(AbiError::AdapterFailure(
                    "Win32 SendInput failed".to_string(),
                ))
            }
        }
    }

    unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buf[..copied as usize]);
        let raw_id = format!("{}", hwnd as usize);
        if let Ok(id) = TargetWindowId::new(raw_id) {
            let list = &mut *(lparam as *mut Vec<TargetWindowInfo>);
            list.push(TargetWindowInfo {
                id,
                title,
                process_name: String::new(),
            });
        }
        1
    }

    impl InputOutputPort for Win32IoAdapter {
        fn list_windows(&self) -> Result<Vec<TargetWindowInfo>, AbiError> {
            let mut windows = Vec::<TargetWindowInfo>::new();
            let ptr = std::ptr::addr_of_mut!(windows) as LPARAM;
            let ok = unsafe { EnumWindows(Some(enum_windows_cb), ptr) };
            if ok == 0 {
                return Err(AbiError::AdapterFailure(
                    "Win32 EnumWindows failed".to_string(),
                ));
            }
            Ok(windows)
        }

        fn is_target_focused(&self, target: &TargetKind) -> Result<bool, AbiError> {
            match target {
                TargetKind::VirtualSandbox => Ok(true),
                TargetKind::NativeWindow { id, .. } => {
                    let fg = unsafe { GetForegroundWindow() };
                    let fg_str = format!("{}", fg as usize);
                    Ok(fg_str == id.as_str())
                }
            }
        }

        fn dispatch(&mut self, target: &TargetKind, action: InputAction) -> Result<(), AbiError> {
            if !self.is_target_focused(target)? {
                return Err(AbiError::FocusLost);
            }
            if matches!(target, TargetKind::VirtualSandbox) {
                return Ok(());
            }
            match action {
                InputAction::KeyDown(code) => {
                    let vk = key_code_to_vk(&code).ok_or_else(|| {
                        AbiError::InvalidInput(format!("unsupported key: {}", code.as_str()))
                    })?;
                    Self::send_vk(vk, false)?;
                    self.held_keys.insert(code);
                    Ok(())
                }
                InputAction::KeyUp(code) => {
                    let vk = key_code_to_vk(&code).ok_or_else(|| {
                        AbiError::InvalidInput(format!("unsupported key: {}", code.as_str()))
                    })?;
                    Self::send_vk(vk, true)?;
                    self.held_keys.remove(&code);
                    Ok(())
                }
                InputAction::ReleaseAllKeys => self.emergency_release_all(),
            }
        }

        fn emergency_release_all(&mut self) -> Result<(), AbiError> {
            let keys: Vec<KeyCode> = self.held_keys.iter().cloned().collect();
            self.held_keys.clear();
            for key in keys {
                if let Some(vk) = key_code_to_vk(&key) {
                    let _ = Self::send_vk(vk, true);
                }
            }
            Ok(())
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use wirg_abi::{AbiError, InputAction, InputOutputPort, TargetKind, TargetWindowInfo};

    /// Non-Windows fallback adapter supporting `VirtualSandbox` only (Fail-Closed for native).
    #[derive(Debug, Default)]
    pub struct Win32IoAdapter;

    impl Win32IoAdapter {
        /// Creates a non-Windows sandbox-only I/O adapter.
        #[must_use]
        pub const fn new() -> Self {
            Self
        }
    }

    impl InputOutputPort for Win32IoAdapter {
        fn list_windows(&self) -> Result<Vec<TargetWindowInfo>, AbiError> {
            Ok(Vec::new())
        }

        fn is_target_focused(&self, target: &TargetKind) -> Result<bool, AbiError> {
            Ok(matches!(target, TargetKind::VirtualSandbox))
        }

        fn dispatch(&mut self, target: &TargetKind, _action: InputAction) -> Result<(), AbiError> {
            match target {
                TargetKind::VirtualSandbox => Ok(()),
                TargetKind::NativeWindow { .. } => Err(AbiError::AdapterFailure(
                    "native Win32 I/O is only supported on Windows".to_string(),
                )),
            }
        }

        fn emergency_release_all(&mut self) -> Result<(), AbiError> {
            Ok(())
        }
    }
}

pub use platform::Win32IoAdapter;
