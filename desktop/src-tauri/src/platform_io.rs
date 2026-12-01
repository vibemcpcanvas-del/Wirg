//! Cross-platform OS input backend (`enigo` + `rdev`) behind the `native-io` feature gate,
//! plus runtime platform capability detection for Linux, Windows, and macOS.

#[cfg(feature = "native-io")]
use crate::authority::ArmedStep;
#[cfg(feature = "native-io")]
#[allow(dead_code)]
const _RDEV_CAPABILITY_LINKED: fn() -> bool = || std::mem::size_of::<rdev::Event>() > 0;
use crate::rules::normalize_key_name;
use crate::win32_io::IoError;
#[cfg(feature = "native-io")]
use crate::win32_io::{ActionKind, ControllerAdapter, KinematicAction};
use serde::{Deserialize, Serialize};
use std::env;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformCapabilities {
    pub os: String,
    pub display_server: String,
    pub uinput_available: bool,
    pub native_io_compiled: bool,
    pub recommended_backend: String,
}

/// Inspects the current host OS and display/device capabilities without invoking OS hooks.
pub fn detect_platform_capabilities() -> PlatformCapabilities {
    let os = env::consts::OS.to_string();
    let (display_server, uinput_available) = if os == "linux" {
        let server = if env::var_os("WAYLAND_DISPLAY").is_some() {
            "wayland".to_string()
        } else if env::var_os("DISPLAY").is_some() {
            "x11".to_string()
        } else {
            "headless".to_string()
        };
        let uinput = Path::new("/dev/uinput").exists();
        (server, uinput)
    } else if os == "windows" {
        ("win32".to_string(), false)
    } else if os == "macos" {
        ("cocoa".to_string(), false)
    } else {
        ("unknown".to_string(), false)
    };

    let native_io_compiled = cfg!(feature = "native-io");
    let recommended_backend = if !native_io_compiled {
        "Virtual Sandbox".to_string()
    } else if os == "windows" {
        "Windows (enigo/SendInput)".to_string()
    } else if os == "linux" {
        if uinput_available {
            format!("Linux ({display_server} + uinput)")
        } else {
            format!("Linux ({display_server})")
        }
    } else {
        format!("{os} (enigo)")
    };

    PlatformCapabilities {
        os,
        display_server,
        uinput_available,
        native_io_compiled,
        recommended_backend,
    }
}

/// Platform-neutral symbolic key mapping shared by tests and the `enigo` backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortableKey {
    Unicode(char),
    Special(&'static str),
    Function(u8),
}

pub fn map_canonical_key(raw: &str) -> Result<PortableKey, IoError> {
    let canonical = normalize_key_name(raw)?;
    if canonical.contains('+') {
        return Err(IoError::MissingKey);
    }
    let special = match canonical.as_str() {
        "SPACE" => Some("Space"),
        "ENTER" => Some("Return"),
        "ESC" => Some("Escape"),
        "TAB" => Some("Tab"),
        "SHIFT" => Some("Shift"),
        "LSHIFT" => Some("LShift"),
        "RSHIFT" => Some("RShift"),
        "CTRL" => Some("Control"),
        "LCTRL" => Some("LControl"),
        "RCTRL" => Some("RControl"),
        "ALT" => Some("Alt"),
        "LALT" => Some("LAlt"),
        "RALT" => Some("RAlt"),
        "LWIN" => Some("LWin"),
        "RWIN" => Some("RWin"),
        "MENU" => Some("Menu"),
        "BACKSPACE" => Some("Backspace"),
        "DELETE" => Some("Delete"),
        "HOME" => Some("Home"),
        "END" => Some("End"),
        "PAGE_UP" => Some("PageUp"),
        "PAGE_DOWN" => Some("PageDown"),
        "INSERT" => Some("Insert"),
        "UP" => Some("UpArrow"),
        "DOWN" => Some("DownArrow"),
        "LEFT" => Some("LeftArrow"),
        "RIGHT" => Some("RightArrow"),
        "CAPS_LOCK" => Some("CapsLock"),
        "PAUSE" => Some("Pause"),
        "PRINT_SCREEN" => Some("Print"),
        "SCROLL_LOCK" => Some("ScrollLock"),
        "NUM_LOCK" => Some("Numlock"),
        "NUMPAD_ENTER" => Some("NumpadEnter"),
        "NUMPAD_MUL" => Some("NumpadMultiply"),
        "NUMPAD_ADD" => Some("NumpadAdd"),
        "NUMPAD_SUB" => Some("NumpadSubtract"),
        "NUMPAD_DEC" => Some("NumpadDecimal"),
        "NUMPAD_DIV" => Some("NumpadDivide"),
        "GRAVE" => return Ok(PortableKey::Unicode('`')),
        "MINUS" => return Ok(PortableKey::Unicode('-')),
        "EQUAL" => return Ok(PortableKey::Unicode('=')),
        "LBRACKET" => return Ok(PortableKey::Unicode('[')),
        "RBRACKET" => return Ok(PortableKey::Unicode(']')),
        "BACKSLASH" => return Ok(PortableKey::Unicode('\\')),
        "SEMICOLON" => return Ok(PortableKey::Unicode(';')),
        "APOSTROPHE" => return Ok(PortableKey::Unicode('\'')),
        "COMMA" => return Ok(PortableKey::Unicode(',')),
        "PERIOD" => return Ok(PortableKey::Unicode('.')),
        "SLASH" => return Ok(PortableKey::Unicode('/')),
        _ => None,
    };
    if let Some(name) = special {
        return Ok(PortableKey::Special(name));
    }
    if let Some(rest) = canonical.strip_prefix('F') {
        if let Ok(num) = rest.parse::<u8>() {
            if (1..=12).contains(&num) {
                return Ok(PortableKey::Function(num));
            }
        }
    }
    if let Some(digit) = canonical.strip_prefix("NUMPAD") {
        if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() {
            return Ok(PortableKey::Special(match digit {
                "0" => "Numpad0",
                "1" => "Numpad1",
                "2" => "Numpad2",
                "3" => "Numpad3",
                "4" => "Numpad4",
                "5" => "Numpad5",
                "6" => "Numpad6",
                "7" => "Numpad7",
                "8" => "Numpad8",
                _ => "Numpad9",
            }));
        }
    }
    let ch = canonical.chars().next().ok_or(IoError::MissingKey)?;
    Ok(PortableKey::Unicode(ch))
}

#[cfg(feature = "native-io")]
pub mod native_enigo {
    use super::*;
    use crate::motor::{HabitCalibration, HumanMotorEngine, MotorError};
    use crate::win32_io::precise_sleep;
    use enigo::{Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    pub struct CrossPlatformEnigoController {
        enigo: Mutex<Enigo>,
        motor: Arc<Mutex<HumanMotorEngine>>,
    }

    impl CrossPlatformEnigoController {
        pub fn new() -> Result<Self, String> {
            Self::with_motor(Arc::new(Mutex::new(HumanMotorEngine::new(
                HabitCalibration::default(),
                17,
            ))))
        }

        pub fn with_motor(motor: Arc<Mutex<HumanMotorEngine>>) -> Result<Self, String> {
            let enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
            Ok(Self {
                enigo: Mutex::new(enigo),
                motor,
            })
        }

        fn to_enigo_key(portable: PortableKey) -> Result<Key, IoError> {
            match portable {
                PortableKey::Unicode(c) => Ok(Key::Unicode(c)),
                PortableKey::Function(n) => Ok(match n {
                    1 => Key::F1,
                    2 => Key::F2,
                    3 => Key::F3,
                    4 => Key::F4,
                    5 => Key::F5,
                    6 => Key::F6,
                    7 => Key::F7,
                    8 => Key::F8,
                    9 => Key::F9,
                    10 => Key::F10,
                    11 => Key::F11,
                    _ => Key::F12,
                }),
                PortableKey::Special(name) => Self::special_key(name),
            }
        }

        fn special_key(name: &str) -> Result<Key, IoError> {
            let key = match name {
                "Space" => Key::Space,
                "Return" | "NumpadEnter" => Key::Return,
                "Escape" => Key::Escape,
                "Tab" => Key::Tab,
                "Shift" => Key::Shift,
                "LShift" => Key::LShift,
                "RShift" => Key::RShift,
                "Control" => Key::Control,
                "LControl" => Key::LControl,
                "RControl" => Key::RControl,
                "Alt" => Key::Alt,
                "Backspace" => Key::Backspace,
                "Delete" => Key::Delete,
                "Home" => Key::Home,
                "End" => Key::End,
                "PageUp" => Key::PageUp,
                "PageDown" => Key::PageDown,
                "UpArrow" => Key::UpArrow,
                "DownArrow" => Key::DownArrow,
                "LeftArrow" => Key::LeftArrow,
                "RightArrow" => Key::RightArrow,
                "CapsLock" => Key::CapsLock,
                "Print" => {
                    #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
                    {
                        Key::Print
                    }
                    #[cfg(target_os = "macos")]
                    {
                        return Err(IoError::UnsupportedPlatform);
                    }
                }
                "Pause" => {
                    #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
                    {
                        Key::Pause
                    }
                    #[cfg(target_os = "macos")]
                    {
                        return Err(IoError::UnsupportedPlatform);
                    }
                }
                "ScrollLock" => {
                    #[cfg(target_os = "windows")]
                    {
                        Key::Scroll
                    }
                    #[cfg(all(unix, not(target_os = "macos")))]
                    {
                        Key::ScrollLock
                    }
                    #[cfg(target_os = "macos")]
                    {
                        return Err(IoError::UnsupportedPlatform);
                    }
                }
                "Numlock" => {
                    #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
                    {
                        Key::Numlock
                    }
                    #[cfg(target_os = "macos")]
                    {
                        return Err(IoError::UnsupportedPlatform);
                    }
                }
                "LAlt" => {
                    #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
                    {
                        Key::LMenu
                    }
                    #[cfg(target_os = "macos")]
                    {
                        Key::Alt
                    }
                }
                "RAlt" => {
                    #[cfg(target_os = "windows")]
                    {
                        Key::RMenu
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        Key::Alt
                    }
                }
                "LWin" => {
                    #[cfg(target_os = "windows")]
                    {
                        Key::LWin
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        Key::Meta
                    }
                }
                "RWin" => {
                    #[cfg(target_os = "windows")]
                    {
                        Key::RWin
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        Key::Meta
                    }
                }
                "Menu" => {
                    #[cfg(target_os = "windows")]
                    {
                        Key::Apps
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        return Err(IoError::UnsupportedPlatform);
                    }
                }
                "Numpad0" | "Numpad1" | "Numpad2" | "Numpad3" | "Numpad4" | "Numpad5"
                | "Numpad6" | "Numpad7" | "Numpad8" | "Numpad9" => {
                    #[cfg(target_os = "windows")]
                    {
                        match name {
                            "Numpad0" => Key::Numpad0,
                            "Numpad1" => Key::Numpad1,
                            "Numpad2" => Key::Numpad2,
                            "Numpad3" => Key::Numpad3,
                            "Numpad4" => Key::Numpad4,
                            "Numpad5" => Key::Numpad5,
                            "Numpad6" => Key::Numpad6,
                            "Numpad7" => Key::Numpad7,
                            "Numpad8" => Key::Numpad8,
                            _ => Key::Numpad9,
                        }
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        return Err(IoError::UnsupportedPlatform);
                    }
                }
                "NumpadMultiply" | "NumpadAdd" | "NumpadSubtract" | "NumpadDecimal"
                | "NumpadDivide" => {
                    #[cfg(target_os = "windows")]
                    {
                        match name {
                            "NumpadMultiply" => Key::Multiply,
                            "NumpadAdd" => Key::Add,
                            "NumpadSubtract" => Key::Subtract,
                            "NumpadDecimal" => Key::Decimal,
                            _ => Key::Divide,
                        }
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        return Err(IoError::UnsupportedPlatform);
                    }
                }
                _ => return Err(IoError::UnsupportedPlatform),
            };
            Ok(key)
        }

        fn send_chord(
            &self,
            enigo: &mut Enigo,
            canonical: &str,
            dwell: Duration,
            step: &ArmedStep,
        ) -> Result<(), IoError> {
            let mut parts: Vec<&str> = canonical.split('+').collect();
            let main = parts.pop().ok_or(IoError::MissingKey)?;
            let modifiers = parts
                .into_iter()
                .map(|modifier| Self::to_enigo_key(map_canonical_key(modifier)?))
                .collect::<Result<Vec<_>, IoError>>()?;
            let main_key = Self::to_enigo_key(map_canonical_key(main)?)?;
            let mut held = Vec::with_capacity(modifiers.len());
            for key in modifiers {
                if let Err(error) = enigo.key(key, Direction::Press) {
                    for pressed in held.iter().rev() {
                        let _ = enigo.key(*pressed, Direction::Release);
                    }
                    return Err(IoError::InjectionFailed(error.to_string()));
                }
                held.push(key);
            }
            if !held.is_empty() {
                precise_sleep(Duration::from_millis(stagger_ms(12, 35)));
            }
            if let Err(error) = step.assert_current() {
                for pressed in held.iter().rev() {
                    let _ = enigo.key(*pressed, Direction::Release);
                }
                return Err(error.into());
            }
            if let Err(error) = enigo.key(main_key, Direction::Press) {
                for pressed in held.iter().rev() {
                    let _ = enigo.key(*pressed, Direction::Release);
                }
                return Err(IoError::InjectionFailed(error.to_string()));
            }
            precise_sleep(dwell);
            let main_release = enigo.key(main_key, Direction::Release);
            if let Err(error) = step.assert_current() {
                for pressed in held.iter().rev() {
                    let _ = enigo.key(*pressed, Direction::Release);
                }
                return Err(error.into());
            }
            if !held.is_empty() {
                precise_sleep(Duration::from_millis(stagger_ms(10, 28)));
            }
            let mut release_error = None;
            for pressed in held.iter().rev() {
                if let Err(error) = enigo.key(*pressed, Direction::Release) {
                    release_error = Some(error.to_string());
                }
            }
            main_release.map_err(|error| IoError::InjectionFailed(error.to_string()))?;
            step.assert_current()?;
            if let Some(error) = release_error {
                return Err(IoError::InjectionFailed(error));
            }
            Ok(())
        }

        fn move_with_fitts(
            &self,
            enigo: &mut Enigo,
            dx: i32,
            dy: i32,
            width: f64,
            step: &ArmedStep,
        ) -> Result<(), IoError> {
            let plan = self
                .motor
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .plan_mouse_movement(dx, dy, width, 96.0)
                .map_err(|_error: MotorError| IoError::InvalidPointerTarget)?;
            for part in plan {
                step.assert_current()?;
                enigo
                    .move_mouse(part.dx, part.dy, Coordinate::Rel)
                    .map_err(|error| IoError::InjectionFailed(error.to_string()))?;
                precise_sleep(Duration::from_millis(part.dt_ms as u64));
            }
            Ok(())
        }
    }

    impl ControllerAdapter for CrossPlatformEnigoController {
        fn dispatch(&self, action: &KinematicAction, step: &ArmedStep) -> Result<(), IoError> {
            action.validate()?;
            step.assert_current()?;
            let mut enigo = self.enigo.lock().unwrap_or_else(|e| e.into_inner());
            match action.kind {
                ActionKind::Wait => {
                    precise_sleep(Duration::from_secs_f64(action.dwell_duration));
                    step.assert_current()?;
                }
                ActionKind::Pointer => {
                    if let Some(target) = &action.pointer_target {
                        match target {
                            crate::win32_io::PointerTarget::Relative {
                                dx,
                                dy,
                                target_width_px,
                            } => {
                                self.move_with_fitts(&mut enigo, *dx, *dy, *target_width_px, step)?;
                            }
                            _ => return Err(IoError::UnsupportedPlatform),
                        }
                    } else {
                        let (dx, dy) = action.pointer_delta;
                        enigo
                            .move_mouse(dx, dy, Coordinate::Rel)
                            .map_err(|error| IoError::InjectionFailed(error.to_string()))?;
                        step.assert_current()?;
                    }
                }
                ActionKind::Key => {
                    let raw = action.key.as_deref().ok_or(IoError::MissingKey)?;
                    let canonical = normalize_key_name(raw)?;
                    self.send_chord(
                        &mut enigo,
                        &canonical,
                        Duration::from_secs_f64(action.dwell_duration),
                        step,
                    )?;
                }
                ActionKind::Click => {
                    if let Some(target) = &action.pointer_target {
                        match target {
                            crate::win32_io::PointerTarget::Relative {
                                dx,
                                dy,
                                target_width_px,
                            } => {
                                self.move_with_fitts(&mut enigo, *dx, *dy, *target_width_px, step)?;
                            }
                            _ => return Err(IoError::UnsupportedPlatform),
                        }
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
                    let button = match action.mouse_button.unwrap_or_default() {
                        crate::win32_io::MouseButton::Left => Button::Left,
                        crate::win32_io::MouseButton::Right => Button::Right,
                        crate::win32_io::MouseButton::Middle => Button::Middle,
                    };
                    enigo
                        .button(button, Direction::Press)
                        .map_err(|error| IoError::InjectionFailed(error.to_string()))?;
                    precise_sleep(Duration::from_millis(dwell as u64));
                    let release = enigo.button(button, Direction::Release);
                    step.assert_current()?;
                    release.map_err(|error| IoError::InjectionFailed(error.to_string()))?;
                }
            }
            Ok(())
        }
    }

    fn stagger_ms(minimum: u64, maximum: u64) -> u64 {
        let ticks = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos() as u64;
        minimum + ticks % (maximum - minimum + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motor::ANSI_104_KEY_NAMES;

    #[test]
    fn maps_special_alpha_digit_and_function_keys() {
        assert_eq!(map_canonical_key("d").unwrap(), PortableKey::Unicode('d'));
        assert_eq!(map_canonical_key("4").unwrap(), PortableKey::Unicode('4'));
        assert_eq!(
            map_canonical_key("UP").unwrap(),
            PortableKey::Special("UpArrow")
        );
        assert_eq!(
            map_canonical_key("SPACE").unwrap(),
            PortableKey::Special("Space")
        );
        assert_eq!(map_canonical_key("f12").unwrap(), PortableKey::Function(12));
    }

    #[test]
    fn portable_mapping_accepts_every_ansi_physical_key() {
        for key in ANSI_104_KEY_NAMES {
            assert!(map_canonical_key(key).is_ok(), "{key}");
        }
    }

    #[test]
    fn detects_host_platform_capabilities() {
        let caps = detect_platform_capabilities();
        assert!(!caps.os.is_empty());
        assert!(!caps.recommended_backend.is_empty());
    }
}
