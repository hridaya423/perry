//! System-wide hotkeys, in place of Carbon `RegisterEventHotKey`.

use crate::hotkeys::keymap::{KEYS, mac_to_evdev, mac_to_windows_vk};
use crate::hotkeys::{COMMAND, CONTROL, OPTION, SHIFT};
use crate::service::{Events, ServiceResult};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::SystemGlobalHotkeys;
#[cfg(windows)]
pub use windows::SystemGlobalHotkeys;

/// A key with modifiers, as macOS key code and `NSEvent` modifier bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub key_code: u16,
    pub modifiers: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyEvent {
    Activated(String),
    /// The chord was released. Systems that cannot tell never send it.
    Deactivated(String),
}

pub trait GlobalHotkeys: Send + Sync {
    fn register(&self, id: &str, chord: Chord) -> ServiceResult<()>;
    fn unregister(&self, id: &str);
    fn events(&self) -> Events<HotkeyEvent>;
}

impl Chord {
    fn has(self, modifier: i64) -> bool {
        self.modifiers & modifier as u64 != 0
    }

    /// `RegisterHotKey`'s modifiers, with `MOD_NOREPEAT`, and virtual key.
    pub fn windows(self) -> Option<(u32, u32)> {
        let virtual_key = mac_to_windows_vk(i64::from(self.key_code))?;
        let modifiers = [(OPTION, 0x1), (CONTROL, 0x2), (SHIFT, 0x4), (COMMAND, 0x8)]
            .into_iter()
            .filter(|(modifier, _)| self.has(*modifier))
            .fold(0x4000, |bits, (_, bit)| bits | bit);
        Some((modifiers, u32::from(virtual_key)))
    }

    /// The core modifier mask and key code to grab under the evdev rules:
    /// Option is Mod1 and Command (Super) is Mod4.
    pub fn x11(self) -> Option<(u16, u8)> {
        let keycode = u8::try_from(mac_to_evdev(i64::from(self.key_code))? + 8).ok()?;
        let mask = [(SHIFT, 0x1), (CONTROL, 0x4), (OPTION, 0x8), (COMMAND, 0x40)]
            .into_iter()
            .filter(|(modifier, _)| self.has(*modifier))
            .fold(0, |bits, (_, bit)| bits | bit);
        Some((mask, keycode))
    }

    /// The trigger in the XDG shortcuts format the GlobalShortcuts portal
    /// takes as `preferred_trigger`, such as `CTRL+ALT+space`.
    pub fn portal_trigger(self) -> Option<String> {
        let key = KEYS.iter().find(|key| key.mac == self.key_code)?.x11_name?;
        let mut parts: Vec<&str> = [(SHIFT, "SHIFT"), (CONTROL, "CTRL"), (OPTION, "ALT"), (COMMAND, "LOGO")]
            .into_iter()
            .filter(|(modifier, _)| self.has(*modifier))
            .map(|(_, name)| name)
            .collect();
        parts.push(key);
        Some(parts.join("+"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: u16 = 0x31;
    const FN_KEY: u16 = 0x3F;

    fn chord(key_code: u16, modifiers: i64) -> Chord {
        Chord { key_code, modifiers: modifiers as u64 }
    }

    #[test]
    fn alt_win_space_maps_on_every_system() {
        let dictate = chord(SPACE, OPTION | COMMAND);
        assert_eq!(dictate.windows(), Some((0x4000 | 0x1 | 0x8, 0x20)));
        assert_eq!(dictate.x11(), Some((0x8 | 0x40, 57 + 8)));
        assert_eq!(dictate.portal_trigger().as_deref(), Some("ALT+LOGO+space"));
    }

    #[test]
    fn every_modifier_has_its_bit() {
        let all = chord(0x00, SHIFT | CONTROL | OPTION | COMMAND);
        assert_eq!(all.windows(), Some((0x400F, 0x41)));
        assert_eq!(all.x11(), Some((0x4D, 38)));
        assert_eq!(all.portal_trigger().as_deref(), Some("SHIFT+CTRL+ALT+LOGO+a"));
    }

    #[test]
    fn a_key_with_no_code_on_a_system_cannot_be_bound_there() {
        let function = chord(FN_KEY, CONTROL);
        assert_eq!(function.windows(), None);
        assert_eq!(function.portal_trigger(), None);
    }
}
