//! Cross-platform OS input backend (`enigo` + `rdev`) behind the `native-io` feature gate,
//! plus runtime platform capability detection for Linux, Windows, and macOS.

use crate::rules::normalize_key_name;
use crate::win32_io::IoError;
#[cfg(feature = "native-io")]
use crate::authority::ArmedStep;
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
    let special = match canonical.as_str() {
        "SPACE" => Some("Space"),
        "ENTER" => Some("Return"),
        "ESC" => Some("Escape"),
        "TAB" => Some("Tab"),
        "SHIFT" => Some("Shift"),
        "CTRL" => Some("Control"),
        "ALT" => Some("Alt"),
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
    let ch = canonical
        .chars()
        .next()
        .ok_or(IoError::MissingKey)?;
    Ok(PortableKey::Unicode(ch))
}

#[cfg(feature = "native-io")]
pub mod native_enigo {
    use super::*;
    use crate::win32_io::precise_sleep;
    use enigo::{Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
    use std::sync::Mutex;
    use std::time::Duration;

    pub struct CrossPlatformEnigoController {
        enigo: Mutex<Enigo>,
    }

    impl CrossPlatformEnigoController {
        pub fn new() -> Result<Self, String> {
            let enigo = Enigo::new(&Settings::default()).map_err(|e| e.to_string())?;
            Ok(Self {
                enigo: Mutex::new(enigo),
            })
        }

        fn to_enigo_key(portable: PortableKey) -> Key {
            match portable {
                PortableKey::Unicode(c) => Key::Unicode(c),
                PortableKey::Function(n) => match n {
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
                },
                PortableKey::Special(name) => match name {
                    "Space" => Key::Space,
                    "Return" => Key::Return,
                    "Escape" => Key::Escape,
                    "Tab" => Key::Tab,
                    "Shift" => Key::Shift,
                    "Control" => Key::Control,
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
                    _ => Key::Space,
                },
            }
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
                }
                ActionKind::Pointer => {
                    let (dx, dy) = action.pointer_delta;
                    let _ = enigo.move_mouse(dx, dy, Coordinate::Rel);
                }
                ActionKind::Key => {
                    let raw = action.key.as_deref().ok_or(IoError::MissingKey)?;
                    let key = Self::to_enigo_key(map_canonical_key(raw)?);
                    let _ = enigo.key(key, Direction::Press);
                    precise_sleep(Duration::from_secs_f64(action.dwell_duration));
                    // Always release key-up even if human override revoked the step mid-dwell.
                    let _ = enigo.key(key, Direction::Release);
                    step.assert_current()?;
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_special_alpha_digit_and_function_keys() {
        assert_eq!(map_canonical_key("d").unwrap(), PortableKey::Unicode('d'));
        assert_eq!(map_canonical_key("4").unwrap(), PortableKey::Unicode('4'));
        assert_eq!(map_canonical_key("UP").unwrap(), PortableKey::Special("UpArrow"));
        assert_eq!(map_canonical_key("SPACE").unwrap(), PortableKey::Special("Space"));
        assert_eq!(map_canonical_key("f12").unwrap(), PortableKey::Function(12));
    }

    #[test]
    fn detects_host_platform_capabilities() {
        let caps = detect_platform_capabilities();
        assert!(!caps.os.is_empty());
        assert!(!caps.recommended_backend.is_empty());
    }
}
