//! Key codes across systems. Perry stores shortcuts as macOS virtual key
//! codes (`kVK_*` in Carbon's `Events.h`); this table maps each to its
//! Windows virtual key, X11 keysym and Linux evdev code by physical position
//! on a US layout.
//!
//! PC keys with no Mac key map the way macOS maps a PC keyboard: Print Screen,
//! Scroll Lock and Pause are F13, F14 and F15, and Insert is Help.

/// One physical key on every system. `None` where the system has no code for
/// the key: the Mac `fn` key has no Windows virtual key or X11 keysym, and
/// Windows reports keypad Enter as `VK_RETURN` with the extended flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyMapping {
    pub mac: u16,
    pub windows_vk: Option<u16>,
    pub x11_keysym: Option<u32>,
    pub evdev: Option<u16>,
    /// The keysym name GTK and GNOME accelerators use, such as `Left` in `<Super>Left`.
    pub x11_name: Option<&'static str>,
    /// The key name Qt and KDE use, such as `PgUp` in `Meta+PgUp`.
    pub qt_name: Option<&'static str>,
}

const fn key(
    mac: u16,
    windows_vk: u16,
    x11_keysym: u32,
    evdev: u16,
    x11_name: &'static str,
    qt_name: &'static str,
) -> KeyMapping {
    KeyMapping {
        mac,
        windows_vk: Some(windows_vk),
        x11_keysym: Some(x11_keysym),
        evdev: Some(evdev),
        x11_name: Some(x11_name),
        qt_name: if qt_name.is_empty() { None } else { Some(qt_name) },
    }
}

pub const KEYS: &[KeyMapping] = &[
    key(0x00, 0x41, 0x61, 30, "a", "A"),
    key(0x01, 0x53, 0x73, 31, "s", "S"),
    key(0x02, 0x44, 0x64, 32, "d", "D"),
    key(0x03, 0x46, 0x66, 33, "f", "F"),
    key(0x04, 0x48, 0x68, 35, "h", "H"),
    key(0x05, 0x47, 0x67, 34, "g", "G"),
    key(0x06, 0x5A, 0x7a, 44, "z", "Z"),
    key(0x07, 0x58, 0x78, 45, "x", "X"),
    key(0x08, 0x43, 0x63, 46, "c", "C"),
    key(0x09, 0x56, 0x76, 47, "v", "V"),
    key(0x0A, 0xE2, 0x3c, 86, "less", "<"),
    key(0x0B, 0x42, 0x62, 48, "b", "B"),
    key(0x0C, 0x51, 0x71, 16, "q", "Q"),
    key(0x0D, 0x57, 0x77, 17, "w", "W"),
    key(0x0E, 0x45, 0x65, 18, "e", "E"),
    key(0x0F, 0x52, 0x72, 19, "r", "R"),
    key(0x10, 0x59, 0x79, 21, "y", "Y"),
    key(0x11, 0x54, 0x74, 20, "t", "T"),
    key(0x12, 0x31, 0x31, 2, "1", "1"),
    key(0x13, 0x32, 0x32, 3, "2", "2"),
    key(0x14, 0x33, 0x33, 4, "3", "3"),
    key(0x15, 0x34, 0x34, 5, "4", "4"),
    key(0x16, 0x36, 0x36, 7, "6", "6"),
    key(0x17, 0x35, 0x35, 6, "5", "5"),
    key(0x18, 0xBB, 0x3d, 13, "equal", "="),
    key(0x19, 0x39, 0x39, 10, "9", "9"),
    key(0x1A, 0x37, 0x37, 8, "7", "7"),
    key(0x1B, 0xBD, 0x2d, 12, "minus", "-"),
    key(0x1C, 0x38, 0x38, 9, "8", "8"),
    key(0x1D, 0x30, 0x30, 11, "0", "0"),
    key(0x1E, 0xDD, 0x5d, 27, "bracketright", "]"),
    key(0x1F, 0x4F, 0x6f, 24, "o", "O"),
    key(0x20, 0x55, 0x75, 22, "u", "U"),
    key(0x21, 0xDB, 0x5b, 26, "bracketleft", "["),
    key(0x22, 0x49, 0x69, 23, "i", "I"),
    key(0x23, 0x50, 0x70, 25, "p", "P"),
    key(0x24, 0x0D, 0xff0d, 28, "Return", "Return"),
    key(0x25, 0x4C, 0x6c, 38, "l", "L"),
    key(0x26, 0x4A, 0x6a, 36, "j", "J"),
    key(0x27, 0xDE, 0x27, 40, "apostrophe", "'"),
    key(0x28, 0x4B, 0x6b, 37, "k", "K"),
    key(0x29, 0xBA, 0x3b, 39, "semicolon", ";"),
    key(0x2A, 0xDC, 0x5c, 43, "backslash", "\\"),
    key(0x2B, 0xBC, 0x2c, 51, "comma", ","),
    key(0x2C, 0xBF, 0x2f, 53, "slash", "/"),
    key(0x2D, 0x4E, 0x6e, 49, "n", "N"),
    key(0x2E, 0x4D, 0x6d, 50, "m", "M"),
    key(0x2F, 0xBE, 0x2e, 52, "period", "."),
    key(0x30, 0x09, 0xff09, 15, "Tab", "Tab"),
    key(0x31, 0x20, 0x20, 57, "space", "Space"),
    key(0x32, 0xC0, 0x60, 41, "grave", "`"),
    key(0x33, 0x08, 0xff08, 14, "BackSpace", "Backspace"),
    key(0x35, 0x1B, 0xff1b, 1, "Escape", "Esc"),
    key(0x36, 0x5C, 0xffec, 126, "Super_R", ""),
    key(0x37, 0x5B, 0xffeb, 125, "Super_L", ""),
    key(0x38, 0xA0, 0xffe1, 42, "Shift_L", ""),
    key(0x39, 0x14, 0xffe5, 58, "Caps_Lock", "CapsLock"),
    key(0x3A, 0xA4, 0xffe9, 56, "Alt_L", ""),
    key(0x3B, 0xA2, 0xffe3, 29, "Control_L", ""),
    key(0x3C, 0xA1, 0xffe2, 54, "Shift_R", ""),
    key(0x3D, 0xA5, 0xffea, 100, "Alt_R", ""),
    key(0x3E, 0xA3, 0xffe4, 97, "Control_R", ""),
    KeyMapping { mac: 0x3F, windows_vk: None, x11_keysym: None, evdev: Some(464), x11_name: None, qt_name: None },
    key(0x40, 0x80, 0xffce, 187, "F17", "F17"),
    key(0x41, 0x6E, 0xffae, 83, "KP_Decimal", ""),
    key(0x43, 0x6A, 0xffaa, 55, "KP_Multiply", ""),
    key(0x45, 0x6B, 0xffab, 78, "KP_Add", ""),
    key(0x47, 0x90, 0xff7f, 69, "Num_Lock", "NumLock"),
    key(0x48, 0xAF, 0x1008ff13, 115, "XF86AudioRaiseVolume", "Volume Up"),
    key(0x49, 0xAE, 0x1008ff11, 114, "XF86AudioLowerVolume", "Volume Down"),
    key(0x4A, 0xAD, 0x1008ff12, 113, "XF86AudioMute", "Volume Mute"),
    key(0x4B, 0x6F, 0xffaf, 98, "KP_Divide", ""),
    KeyMapping {
        mac: 0x4C,
        windows_vk: None,
        x11_keysym: Some(0xff8d),
        evdev: Some(96),
        x11_name: Some("KP_Enter"),
        qt_name: Some("Enter"),
    },
    key(0x4E, 0x6D, 0xffad, 74, "KP_Subtract", ""),
    key(0x4F, 0x81, 0xffcf, 188, "F18", "F18"),
    key(0x50, 0x82, 0xffd0, 189, "F19", "F19"),
    KeyMapping {
        mac: 0x51,
        windows_vk: None,
        x11_keysym: Some(0xffbd),
        evdev: Some(117),
        x11_name: Some("KP_Equal"),
        qt_name: None,
    },
    key(0x52, 0x60, 0xffb0, 82, "KP_0", ""),
    key(0x53, 0x61, 0xffb1, 79, "KP_1", ""),
    key(0x54, 0x62, 0xffb2, 80, "KP_2", ""),
    key(0x55, 0x63, 0xffb3, 81, "KP_3", ""),
    key(0x56, 0x64, 0xffb4, 75, "KP_4", ""),
    key(0x57, 0x65, 0xffb5, 76, "KP_5", ""),
    key(0x58, 0x66, 0xffb6, 77, "KP_6", ""),
    key(0x59, 0x67, 0xffb7, 71, "KP_7", ""),
    key(0x5A, 0x83, 0xffd1, 190, "F20", "F20"),
    key(0x5B, 0x68, 0xffb8, 72, "KP_8", ""),
    key(0x5C, 0x69, 0xffb9, 73, "KP_9", ""),
    key(0x60, 0x74, 0xffc2, 63, "F5", "F5"),
    key(0x61, 0x75, 0xffc3, 64, "F6", "F6"),
    key(0x62, 0x76, 0xffc4, 65, "F7", "F7"),
    key(0x63, 0x72, 0xffc0, 61, "F3", "F3"),
    key(0x64, 0x77, 0xffc5, 66, "F8", "F8"),
    key(0x65, 0x78, 0xffc6, 67, "F9", "F9"),
    key(0x67, 0x7A, 0xffc8, 87, "F11", "F11"),
    key(0x69, 0x7C, 0xffca, 183, "F13", "F13"),
    key(0x6A, 0x7F, 0xffcd, 186, "F16", "F16"),
    key(0x6B, 0x7D, 0xffcb, 184, "F14", "F14"),
    key(0x6D, 0x79, 0xffc7, 68, "F10", "F10"),
    key(0x6E, 0x5D, 0xff67, 127, "Menu", "Menu"),
    key(0x6F, 0x7B, 0xffc9, 88, "F12", "F12"),
    key(0x71, 0x7E, 0xffcc, 185, "F15", "F15"),
    key(0x72, 0x2D, 0xff63, 110, "Insert", "Ins"),
    key(0x73, 0x24, 0xff50, 102, "Home", "Home"),
    key(0x74, 0x21, 0xff55, 104, "Prior", "PgUp"),
    key(0x75, 0x2E, 0xffff, 111, "Delete", "Del"),
    key(0x76, 0x73, 0xffc1, 62, "F4", "F4"),
    key(0x77, 0x23, 0xff57, 107, "End", "End"),
    key(0x78, 0x71, 0xffbf, 60, "F2", "F2"),
    key(0x79, 0x22, 0xff56, 109, "Next", "PgDown"),
    key(0x7A, 0x70, 0xffbe, 59, "F1", "F1"),
    key(0x7B, 0x25, 0xff51, 105, "Left", "Left"),
    key(0x7C, 0x27, 0xff53, 106, "Right", "Right"),
    key(0x7D, 0x28, 0xff54, 108, "Down", "Down"),
    key(0x7E, 0x26, 0xff52, 103, "Up", "Up"),
];

const F13: u16 = 0x69;
const F14: u16 = 0x6B;
const F15: u16 = 0x71;
const SHIFT: u16 = 0x38;
const OPTION: u16 = 0x3A;
const CONTROL: u16 = 0x3B;
const GRAVE: u16 = 0x32;
const HELP: u16 = 0x72;
const FORWARD_DELETE: u16 = 0x75;
const ESCAPE: u16 = 0x35;
const PAGE_UP: u16 = 0x74;
const PAGE_DOWN: u16 = 0x79;

/// Windows virtual keys with no row of their own: PC-only keys, and the
/// side-neutral modifier keys.
pub const WINDOWS_ALIASES: &[(u16, u16)] =
    &[(0x2C, F13), (0x91, F14), (0x13, F15), (0x10, SHIFT), (0x11, CONTROL), (0x12, OPTION)];

/// X11 keysyms with no row of their own.
pub const X11_ALIASES: &[(u32, u16)] = &[(0xff61, F13), (0xff14, F14), (0xff13, F15)];

/// Keysym names GTK accepts besides the canonical ones.
pub const X11_NAME_ALIASES: &[(&str, u16)] = &[
    ("Print", F13),
    ("Scroll_Lock", F14),
    ("Pause", F15),
    ("Page_Up", PAGE_UP),
    ("Page_Down", PAGE_DOWN),
    ("Above_Tab", GRAVE),
    ("KP_Insert", HELP),
];

/// evdev codes with no row of their own.
pub const EVDEV_ALIASES: &[(u16, u16)] = &[(99, F13), (70, F14), (119, F15)];

/// Qt key names KDE writes besides the canonical ones.
pub const QT_NAME_ALIASES: &[(&str, u16)] = &[
    ("Print", F13),
    ("SysReq", F13),
    ("ScrollLock", F14),
    ("Pause", F15),
    ("Insert", HELP),
    ("Delete", FORWARD_DELETE),
    ("Escape", ESCAPE),
    ("PageUp", PAGE_UP),
    ("PageDown", PAGE_DOWN),
];

fn find(predicate: impl Fn(&KeyMapping) -> bool) -> Option<&'static KeyMapping> {
    KEYS.iter().find(|mapping| predicate(mapping))
}

fn alias<K: PartialEq + Copy>(aliases: &[(K, u16)], key: K) -> Option<i64> {
    aliases.iter().find(|(candidate, _)| *candidate == key).map(|(_, mac)| i64::from(*mac))
}

fn mapping_for_mac(mac: i64) -> Option<&'static KeyMapping> {
    find(|mapping| i64::from(mapping.mac) == mac)
}

pub fn mac_to_windows_vk(mac: i64) -> Option<u16> {
    mapping_for_mac(mac)?.windows_vk
}

pub fn windows_vk_to_mac(vk: u16) -> Option<i64> {
    find(|mapping| mapping.windows_vk == Some(vk))
        .map(|mapping| i64::from(mapping.mac))
        .or_else(|| alias(WINDOWS_ALIASES, vk))
}

pub fn mac_to_x11_keysym(mac: i64) -> Option<u32> {
    mapping_for_mac(mac)?.x11_keysym
}

/// Upper-case Latin letters map to the same key as lower-case ones.
pub fn x11_keysym_to_mac(keysym: u32) -> Option<i64> {
    let keysym = if (0x41..=0x5a).contains(&keysym) { keysym + 0x20 } else { keysym };
    find(|mapping| mapping.x11_keysym == Some(keysym))
        .map(|mapping| i64::from(mapping.mac))
        .or_else(|| alias(X11_ALIASES, keysym))
}

pub fn mac_to_evdev(mac: i64) -> Option<u16> {
    mapping_for_mac(mac)?.evdev
}

pub fn evdev_to_mac(code: u16) -> Option<i64> {
    find(|mapping| mapping.evdev == Some(code))
        .map(|mapping| i64::from(mapping.mac))
        .or_else(|| alias(EVDEV_ALIASES, code))
}

/// A GTK keysym name, as in a GNOME accelerator. Single letters match in
/// either case; other names match exactly, as GTK's do.
pub fn x11_name_to_mac(name: &str) -> Option<i64> {
    let lowered;
    let name = if name.len() == 1 {
        lowered = name.to_ascii_lowercase();
        lowered.as_str()
    } else {
        name
    };
    find(|mapping| mapping.x11_name == Some(name))
        .map(|mapping| i64::from(mapping.mac))
        .or_else(|| alias(X11_NAME_ALIASES, name))
}

/// A Qt key name, as in a KDE shortcut. Qt matches key names without regard to case.
pub fn qt_name_to_mac(name: &str) -> Option<i64> {
    find(|mapping| mapping.qt_name.is_some_and(|candidate| candidate.eq_ignore_ascii_case(name)))
        .map(|mapping| i64::from(mapping.mac))
        .or_else(|| {
            QT_NAME_ALIASES
                .iter()
                .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
                .map(|(_, mac)| i64::from(*mac))
        })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn assert_unique<T: std::fmt::Debug>(column: &str, values: impl Iterator<Item = T>) {
        let mut seen = HashSet::new();
        for value in values {
            assert!(seen.insert(format!("{value:?}")), "{column} repeats {value:?}");
        }
    }

    #[test]
    fn every_column_names_each_key_once() {
        assert_unique("mac", KEYS.iter().map(|key| key.mac));
        assert_unique("windows", KEYS.iter().filter_map(|key| key.windows_vk));
        assert_unique("x11", KEYS.iter().filter_map(|key| key.x11_keysym));
        assert_unique("evdev", KEYS.iter().filter_map(|key| key.evdev));
        assert_unique("x11 name", KEYS.iter().filter_map(|key| key.x11_name));
        assert_unique("qt name", KEYS.iter().filter_map(|key| key.qt_name.map(str::to_ascii_lowercase)));
    }

    #[test]
    fn aliases_never_shadow_a_row() {
        for (vk, _) in WINDOWS_ALIASES {
            assert!(KEYS.iter().all(|key| key.windows_vk != Some(*vk)), "VK {vk:#x}");
        }
        for (keysym, _) in X11_ALIASES {
            assert!(KEYS.iter().all(|key| key.x11_keysym != Some(*keysym)), "keysym {keysym:#x}");
        }
        for (code, _) in EVDEV_ALIASES {
            assert!(KEYS.iter().all(|key| key.evdev != Some(*code)), "evdev {code}");
        }
        for (name, _) in X11_NAME_ALIASES {
            assert!(KEYS.iter().all(|key| key.x11_name != Some(*name)), "{name}");
        }
        for (name, _) in QT_NAME_ALIASES {
            assert!(KEYS.iter().all(|key| !key.qt_name.is_some_and(|qt| qt.eq_ignore_ascii_case(name))), "{name}");
        }
    }

    #[test]
    fn every_row_round_trips_on_every_system() {
        for key in KEYS {
            let mac = i64::from(key.mac);
            if let Some(vk) = key.windows_vk {
                assert_eq!(mac_to_windows_vk(mac), Some(vk));
                assert_eq!(windows_vk_to_mac(vk), Some(mac));
            }
            if let Some(keysym) = key.x11_keysym {
                assert_eq!(mac_to_x11_keysym(mac), Some(keysym));
                assert_eq!(x11_keysym_to_mac(keysym), Some(mac));
            }
            if let Some(code) = key.evdev {
                assert_eq!(mac_to_evdev(mac), Some(code));
                assert_eq!(evdev_to_mac(code), Some(mac));
            }
            if let Some(name) = key.x11_name {
                assert_eq!(x11_name_to_mac(name), Some(mac));
            }
            if let Some(name) = key.qt_name {
                assert_eq!(qt_name_to_mac(name), Some(mac));
            }
        }
    }

    #[test]
    fn letters_and_digits_follow_their_systems_ranges() {
        let mac_letters = [
            0x00, 0x0B, 0x08, 0x02, 0x0E, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2E, 0x2D, 0x1F, 0x23, 0x0C, 0x0F,
            0x01, 0x11, 0x20, 0x09, 0x0D, 0x07, 0x10, 0x06,
        ];
        for (offset, mac) in mac_letters.into_iter().enumerate() {
            let offset = offset as u16;
            assert_eq!(mac_to_windows_vk(mac), Some(0x41 + offset), "VK for letter {offset}");
            assert_eq!(mac_to_x11_keysym(mac), Some(0x61 + u32::from(offset)));
            assert_eq!(x11_keysym_to_mac(0x41 + u32::from(offset)), Some(mac), "upper-case keysym");
        }
        let evdev_letters =
            [30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44];
        for (mac, code) in mac_letters.into_iter().zip(evdev_letters) {
            assert_eq!(mac_to_evdev(mac), Some(code));
        }
        let mac_digits = [0x1D, 0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19];
        for (digit, mac) in mac_digits.into_iter().enumerate() {
            assert_eq!(mac_to_windows_vk(mac), Some(0x30 + digit as u16));
            assert_eq!(mac_to_x11_keysym(mac), Some(0x30 + digit as u32));
            assert_eq!(mac_to_evdev(mac), Some(if digit == 0 { 11 } else { 1 + digit as u16 }));
        }
    }

    #[test]
    fn function_keys_follow_their_systems_ranges() {
        let mac_f = [
            0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71, 0x6A, 0x40, 0x4F,
            0x50, 0x5A,
        ];
        for (index, mac) in mac_f.into_iter().enumerate() {
            let n = index as u16 + 1;
            assert_eq!(mac_to_windows_vk(mac), Some(0x70 + n - 1), "VK_F{n}");
            assert_eq!(mac_to_x11_keysym(mac), Some(0xffbe + u32::from(n) - 1), "XK_F{n}");
            let evdev = match n {
                1..=10 => 58 + n,
                11 => 87,
                12 => 88,
                _ => 170 + n,
            };
            assert_eq!(mac_to_evdev(mac), Some(evdev), "KEY_F{n}");
            assert_eq!(x11_name_to_mac(&format!("F{n}")), Some(mac));
            assert_eq!(qt_name_to_mac(&format!("f{n}")), Some(mac));
        }
    }

    #[test]
    fn pc_only_keys_map_like_macos_maps_a_pc_keyboard() {
        assert_eq!(windows_vk_to_mac(0x2C), Some(0x69));
        assert_eq!(windows_vk_to_mac(0x13), Some(0x71));
        assert_eq!(x11_keysym_to_mac(0xff61), Some(0x69));
        assert_eq!(evdev_to_mac(99), Some(0x69));
        assert_eq!(x11_name_to_mac("Print"), Some(0x69));
        assert_eq!(qt_name_to_mac("Print"), Some(0x69));
        assert_eq!(mac_to_windows_vk(0x72), Some(0x2D));
        assert_eq!(windows_vk_to_mac(0x11), Some(0x3B));
        assert_eq!(mac_to_windows_vk(0x3F), None);
        assert_eq!(mac_to_windows_vk(0x4C), None);
        assert_eq!(mac_to_windows_vk(0x34), None);
    }

    #[test]
    fn names_resolve_the_way_gtk_and_qt_spell_them() {
        assert_eq!(x11_name_to_mac("L"), Some(0x25));
        assert_eq!(x11_name_to_mac("left"), None);
        assert_eq!(x11_name_to_mac("Page_Up"), Some(0x74));
        assert_eq!(x11_name_to_mac("Above_Tab"), Some(0x32));
        assert_eq!(qt_name_to_mac("pgdown"), Some(0x79));
        assert_eq!(qt_name_to_mac("Volume Up"), Some(0x48));
        assert_eq!(qt_name_to_mac("Delete"), Some(0x75));
        assert_eq!(qt_name_to_mac("Nonsense"), None);
    }
}
