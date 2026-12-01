//! ANSI 104-key to USB HID Keyboard/Keypad usage mapping.

use crate::rules::{chord_key_names, normalize_key_name, RuleError};
use thiserror::Error;

pub const HID_KEYBOARD_PAGE: u16 = 0x07;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HidKeyUsage {
    pub usage_page: u16,
    pub usage_id: u16,
    pub modifier_mask: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidChordUsage {
    pub main_key: HidKeyUsage,
    pub modifier_mask: u8,
}

#[derive(Debug, Error)]
pub enum HidUsageError {
    #[error("unsupported key usage: {0}")]
    UnsupportedKey(String),
    #[error("invalid key name: {0}")]
    Rule(#[from] RuleError),
}

pub fn key_usage(raw: &str) -> Result<HidKeyUsage, HidUsageError> {
    let canonical = normalize_key_name(raw)?;
    if canonical.contains('+') {
        return Err(HidUsageError::UnsupportedKey(canonical));
    }
    let (usage_id, modifier_mask) = match canonical.as_str() {
        "SHIFT" | "LSHIFT" => (0, 0x02),
        "RSHIFT" => (0, 0x20),
        "CTRL" | "LCTRL" => (0, 0x01),
        "RCTRL" => (0, 0x10),
        "ALT" | "LALT" => (0, 0x04),
        "RALT" => (0, 0x40),
        "LWIN" => (0, 0x08),
        "RWIN" => (0, 0x80),
        "MENU" => (0x65, 0),
        "ESC" => (0x29, 0),
        "ENTER" => (0x28, 0),
        "BACKSPACE" => (0x2A, 0),
        "TAB" => (0x2B, 0),
        "SPACE" => (0x2C, 0),
        "CAPS_LOCK" => (0x39, 0),
        "PRINT_SCREEN" => (0x46, 0),
        "SCROLL_LOCK" => (0x47, 0),
        "PAUSE" => (0x48, 0),
        "INSERT" => (0x49, 0),
        "HOME" => (0x4A, 0),
        "PAGE_UP" => (0x4B, 0),
        "DELETE" => (0x4C, 0),
        "END" => (0x4D, 0),
        "PAGE_DOWN" => (0x4E, 0),
        "RIGHT" => (0x4F, 0),
        "LEFT" => (0x50, 0),
        "DOWN" => (0x51, 0),
        "UP" => (0x52, 0),
        "NUM_LOCK" => (0x53, 0),
        "NUMPAD_DIV" => (0x54, 0),
        "NUMPAD_MUL" => (0x55, 0),
        "NUMPAD_SUB" => (0x56, 0),
        "NUMPAD_ADD" => (0x57, 0),
        "NUMPAD_ENTER" => (0x58, 0),
        "NUMPAD1" => (0x59, 0),
        "NUMPAD2" => (0x5A, 0),
        "NUMPAD3" => (0x5B, 0),
        "NUMPAD4" => (0x5C, 0),
        "NUMPAD5" => (0x5D, 0),
        "NUMPAD6" => (0x5E, 0),
        "NUMPAD7" => (0x5F, 0),
        "NUMPAD8" => (0x60, 0),
        "NUMPAD9" => (0x61, 0),
        "NUMPAD0" => (0x62, 0),
        "NUMPAD_DEC" => (0x63, 0),
        "GRAVE" => (0x35, 0),
        "MINUS" => (0x2D, 0),
        "EQUAL" => (0x2E, 0),
        "LBRACKET" => (0x2F, 0),
        "RBRACKET" => (0x30, 0),
        "BACKSLASH" => (0x31, 0),
        "SEMICOLON" => (0x33, 0),
        "APOSTROPHE" => (0x34, 0),
        "COMMA" => (0x36, 0),
        "PERIOD" => (0x37, 0),
        "SLASH" => (0x38, 0),
        _ if canonical.len() == 1 && canonical.as_bytes()[0].is_ascii_lowercase() => {
            (0x04 + (canonical.as_bytes()[0] - b'a') as u16, 0)
        }
        _ if canonical.len() == 1 && canonical.as_bytes()[0].is_ascii_digit() => {
            let digit = canonical.as_bytes()[0] - b'0';
            (
                if digit == 0 {
                    0x27
                } else {
                    0x1D + digit as u16
                },
                0,
            )
        }
        _ if canonical.starts_with('F') => {
            let number = canonical[1..].parse::<u16>().ok();
            match number.filter(|value| (1..=12).contains(value)) {
                Some(value) => (0x39 + value, 0),
                None => return Err(HidUsageError::UnsupportedKey(canonical)),
            }
        }
        _ => return Err(HidUsageError::UnsupportedKey(canonical)),
    };
    Ok(HidKeyUsage {
        usage_page: HID_KEYBOARD_PAGE,
        usage_id,
        modifier_mask,
    })
}

pub fn chord_usage(raw: &str) -> Result<HidChordUsage, HidUsageError> {
    let canonical = normalize_key_name(raw)?;
    let parts = chord_key_names(&canonical)?;
    let mut modifier_mask = 0u8;
    for modifier in &parts[..parts.len().saturating_sub(1)] {
        modifier_mask |= key_usage(modifier)?.modifier_mask;
    }
    let main_key = key_usage(
        parts
            .last()
            .ok_or_else(|| HidUsageError::UnsupportedKey(canonical.clone()))?,
    )?;
    // Phase 24 (RT-24): Allow standalone modifier keys (e.g. SHIFT, CTRL, ALT) for game parity,
    // while still rejecting invalid multi-modifier chords with no main key (e.g. CTRL+SHIFT).
    if main_key.usage_id == 0 {
        if parts.len() == 1 && main_key.modifier_mask != 0 {
            return Ok(HidChordUsage {
                main_key,
                modifier_mask: main_key.modifier_mask,
            });
        }
        return Err(HidUsageError::UnsupportedKey(canonical));
    }
    if main_key.modifier_mask != 0 {
        return Err(HidUsageError::UnsupportedKey(canonical));
    }
    Ok(HidChordUsage {
        main_key,
        modifier_mask,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motor::ANSI_104_KEY_NAMES;
    use std::collections::BTreeSet;

    #[test]
    fn maps_every_ansi_physical_key_to_keyboard_usage_page() {
        let mut usages = BTreeSet::new();
        for key in ANSI_104_KEY_NAMES {
            let usage = key_usage(key).unwrap_or_else(|error| panic!("{key}: {error}"));
            assert_eq!(usage.usage_page, HID_KEYBOARD_PAGE);
            assert!(usage.usage_id != 0 || usage.modifier_mask != 0, "{key}");
            if usage.usage_id != 0 {
                assert!(
                    usages.insert(usage.usage_id),
                    "duplicate HID usage for {key}"
                );
            }
        }
        assert_eq!(ANSI_104_KEY_NAMES.len(), 104);
        assert_eq!(usages.len(), 96);
    }

    #[test]
    fn maps_chord_modifiers_and_main_key_separately() {
        let chord = chord_usage("shift+ctrl+s").unwrap();
        assert_eq!(chord.modifier_mask, 0x03);
        assert_eq!(chord.main_key.usage_id, 0x16);
    }

    #[test]
    fn rejects_invalid_chords_and_unknown_usages() {
        assert!(chord_usage("CTRL+SHIFT").is_err());
        assert!(key_usage("F13").is_err());
    }
}
