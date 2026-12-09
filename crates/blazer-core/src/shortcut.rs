//! Keyboard shortcuts as written in the config (`"hyper+a"`, `"opt+space"`).
//!
//! Keys are identified by macOS virtual key codes, which name physical
//! positions (ANSI layout), so a shortcut keeps working across keyboard
//! layouts. The shell renders the code with the active layout.

use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    pub command: bool,
    pub option: bool,
    pub control: bool,
    pub shift: bool,
}

impl Modifiers {
    pub const HYPER: Self = Self {
        command: true,
        option: true,
        control: true,
        shift: true,
    };

    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub key: Key,
    pub modifiers: Modifiers,
}

/// A physical key: its virtual key code and, where it can serve as a Hyper
/// Key source or proxy, its HID usage (keyboard page 0x07).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub name: &'static str,
    pub key_code: u16,
    pub hid_usage: Option<u16>,
}

impl Key {
    pub fn named(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase();
        KEYS.iter()
            .find(|(n, ..)| *n == name)
            .map(|&(name, key_code, hid_usage)| Self {
                name,
                key_code,
                hid_usage,
            })
    }

    pub fn from_code(key_code: u16) -> Option<Self> {
        KEYS.iter()
            .find(|(_, code, _)| *code == key_code)
            .map(|&(name, key_code, hid_usage)| Self {
                name,
                key_code,
                hid_usage,
            })
    }

    /// The 64-bit value `hidutil` expects: usage page 0x07 in the high bits.
    pub fn hidutil_usage(self) -> Option<u64> {
        self.hid_usage.map(|usage| 0x7_0000_0000 | u64::from(usage))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseShortcutError {
    #[error("empty shortcut")]
    Empty,
    #[error("unknown modifier `{0}` (use cmd, opt, ctrl, shift or hyper)")]
    UnknownModifier(String),
    #[error("unknown key `{0}`")]
    UnknownKey(String),
}

impl FromStr for Shortcut {
    type Err = ParseShortcutError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let key_name = parts
            .pop()
            .filter(|k| !k.is_empty())
            .ok_or(ParseShortcutError::Empty)?;
        let key = Key::named(key_name)
            .ok_or_else(|| ParseShortcutError::UnknownKey(key_name.to_owned()))?;
        let mut modifiers = Modifiers::default();
        for part in parts {
            match part.to_ascii_lowercase().as_str() {
                "cmd" | "command" => modifiers.command = true,
                "opt" | "option" | "alt" => modifiers.option = true,
                "ctrl" | "control" => modifiers.control = true,
                "shift" => modifiers.shift = true,
                "hyper" => modifiers = Modifiers::HYPER,
                other => return Err(ParseShortcutError::UnknownModifier(other.to_owned())),
            }
        }
        Ok(Self { key, modifiers })
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.modifiers;
        if m == Modifiers::HYPER {
            f.write_str("hyper+")?;
        } else {
            for (on, name) in [
                (m.control, "ctrl+"),
                (m.option, "opt+"),
                (m.shift, "shift+"),
                (m.command, "cmd+"),
            ] {
                if on {
                    f.write_str(name)?;
                }
            }
        }
        f.write_str(self.key.name)
    }
}

/// (config name, macOS virtual key code, HID usage). Codes from
/// `HIToolbox/Events.h` (kVK_*) and the USB HID Usage Tables, page 0x07.
#[rustfmt::skip]
const KEYS: &[(&str, u16, Option<u16>)] = &[
    ("a", 0x00, Some(0x04)), ("b", 0x0B, Some(0x05)), ("c", 0x08, Some(0x06)), ("d", 0x02, Some(0x07)),
    ("e", 0x0E, Some(0x08)), ("f", 0x03, Some(0x09)), ("g", 0x05, Some(0x0A)), ("h", 0x04, Some(0x0B)),
    ("i", 0x22, Some(0x0C)), ("j", 0x26, Some(0x0D)), ("k", 0x28, Some(0x0E)), ("l", 0x25, Some(0x0F)),
    ("m", 0x2E, Some(0x10)), ("n", 0x2D, Some(0x11)), ("o", 0x1F, Some(0x12)), ("p", 0x23, Some(0x13)),
    ("q", 0x0C, Some(0x14)), ("r", 0x0F, Some(0x15)), ("s", 0x01, Some(0x16)), ("t", 0x11, Some(0x17)),
    ("u", 0x20, Some(0x18)), ("v", 0x09, Some(0x19)), ("w", 0x0D, Some(0x1A)), ("x", 0x07, Some(0x1B)),
    ("y", 0x10, Some(0x1C)), ("z", 0x06, Some(0x1D)),
    ("1", 0x12, Some(0x1E)), ("2", 0x13, Some(0x1F)), ("3", 0x14, Some(0x20)), ("4", 0x15, Some(0x21)),
    ("5", 0x17, Some(0x22)), ("6", 0x16, Some(0x23)), ("7", 0x1A, Some(0x24)), ("8", 0x1C, Some(0x25)),
    ("9", 0x19, Some(0x26)), ("0", 0x1D, Some(0x27)),
    ("return", 0x24, Some(0x28)), ("escape", 0x35, Some(0x29)), ("delete", 0x33, Some(0x2A)),
    ("tab", 0x30, Some(0x2B)), ("space", 0x31, Some(0x2C)), ("minus", 0x1B, Some(0x2D)),
    ("equal", 0x18, Some(0x2E)), ("left_bracket", 0x21, Some(0x2F)), ("right_bracket", 0x1E, Some(0x30)),
    ("backslash", 0x2A, Some(0x31)), ("semicolon", 0x29, Some(0x33)), ("quote", 0x27, Some(0x34)),
    ("grave", 0x32, Some(0x35)), ("comma", 0x2B, Some(0x36)), ("period", 0x2F, Some(0x37)),
    ("slash", 0x2C, Some(0x38)), ("caps_lock", 0x39, Some(0x39)),
    ("f1", 0x7A, Some(0x3A)), ("f2", 0x78, Some(0x3B)), ("f3", 0x63, Some(0x3C)), ("f4", 0x76, Some(0x3D)),
    ("f5", 0x60, Some(0x3E)), ("f6", 0x61, Some(0x3F)), ("f7", 0x62, Some(0x40)), ("f8", 0x64, Some(0x41)),
    ("f9", 0x65, Some(0x42)), ("f10", 0x6D, Some(0x43)), ("f11", 0x67, Some(0x44)), ("f12", 0x6F, Some(0x45)),
    ("f13", 0x69, Some(0x68)), ("f14", 0x6B, Some(0x69)), ("f15", 0x71, Some(0x6A)), ("f16", 0x6A, Some(0x6B)),
    ("f17", 0x40, Some(0x6C)), ("f18", 0x4F, Some(0x6D)), ("f19", 0x50, Some(0x6E)), ("f20", 0x5A, Some(0x6F)),
    ("forward_delete", 0x75, Some(0x4C)), ("home", 0x73, Some(0x4A)), ("end", 0x77, Some(0x4D)),
    ("page_up", 0x74, Some(0x4B)), ("page_down", 0x79, Some(0x4E)),
    ("right", 0x7C, Some(0x4F)), ("left", 0x7B, Some(0x50)), ("down", 0x7D, Some(0x51)), ("up", 0x7E, Some(0x52)),
    ("right_control", 0x3E, Some(0xE4)), ("right_shift", 0x3C, Some(0xE5)),
    ("right_option", 0x3D, Some(0xE6)), ("right_command", 0x36, Some(0xE7)),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hyper_shortcut() {
        let s: Shortcut = "hyper+a".parse().unwrap();
        assert_eq!((s.key.key_code, s.modifiers), (0x00, Modifiers::HYPER));
    }

    #[test]
    fn parses_modifiers_in_any_case_and_order() {
        let s: Shortcut = "Shift + CMD + space".parse().unwrap();
        assert_eq!(
            s.modifiers,
            Modifiers {
                command: true,
                shift: true,
                ..Modifiers::default()
            }
        );
    }

    #[test]
    fn display_round_trips() {
        for text in ["hyper+a", "ctrl+opt+shift+cmd+k", "opt+space", "cmd+f18"] {
            let s: Shortcut = text.parse().unwrap();
            assert_eq!(s.to_string().parse::<Shortcut>().unwrap(), s);
        }
    }

    #[test]
    fn rejects_unknown_key() {
        assert_eq!(
            "cmd+nope".parse::<Shortcut>(),
            Err(ParseShortcutError::UnknownKey("nope".into()))
        );
    }

    #[test]
    fn key_codes_are_unique() {
        let mut codes: Vec<u16> = KEYS.iter().map(|k| k.1).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), KEYS.len());
    }

    #[test]
    fn caps_lock_maps_to_hidutil_usage() {
        assert_eq!(
            Key::named("caps_lock").unwrap().hidutil_usage(),
            Some(0x7_0000_0039)
        );
    }
}
