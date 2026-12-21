#![cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]

use std::sync::Mutex;

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use super::{KeyEvent, KeyEventKind, UNKNOWN_KEY};
use crate::geometry::Point;
use crate::service::Events;

pub(crate) const SHIFT: u64 = 0x20000;
pub(crate) const CONTROL: u64 = 0x40000;
pub(crate) const OPTION: u64 = 0x80000;
pub(crate) const COMMAND: u64 = 0x100000;
pub(crate) const CAPS_LOCK: u64 = 0x10000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Shift,
    Control,
    Option,
    Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Modifier {
    key_code: u16,
    family: Family,
    device_bit: u64,
}

const MODIFIERS: [Modifier; 8] = [
    Modifier { key_code: 0x38, family: Family::Shift, device_bit: 0x2 },
    Modifier { key_code: 0x3C, family: Family::Shift, device_bit: 0x4 },
    Modifier { key_code: 0x3B, family: Family::Control, device_bit: 0x1 },
    Modifier { key_code: 0x3E, family: Family::Control, device_bit: 0x2000 },
    Modifier { key_code: 0x3A, family: Family::Option, device_bit: 0x20 },
    Modifier { key_code: 0x3D, family: Family::Option, device_bit: 0x40 },
    Modifier { key_code: 0x37, family: Family::Command, device_bit: 0x8 },
    Modifier { key_code: 0x36, family: Family::Command, device_bit: 0x10 },
];

const CAPS_LOCK_KEY: u16 = 0x39;

impl Family {
    fn bit(self) -> u64 {
        match self {
            Self::Shift => SHIFT,
            Self::Control => CONTROL,
            Self::Option => OPTION,
            Self::Command => COMMAND,
        }
    }

    fn opens_a_menu(self) -> bool {
        matches!(self, Self::Option | Self::Command)
    }
}

fn modifier(key_code: u16) -> Option<usize> {
    MODIFIERS.iter().position(|modifier| modifier.key_code == key_code)
}

/// `NSEvent` modifier bits, with side bits, for the modifiers `held` reports down by macOS key code.
#[cfg(windows)]
pub(crate) fn flags_of(held: impl Fn(u16) -> bool, caps_lock: bool) -> u64 {
    MODIFIERS
        .iter()
        .filter(|modifier| held(modifier.key_code))
        .fold(if caps_lock { CAPS_LOCK } else { 0 }, |flags, modifier| flags | modifier.family.bit() | modifier.device_bit)
}

/// A modifier or Caps Lock, which change flags rather than type.
#[cfg(windows)]
pub(crate) fn is_modifier_key(key_code: u16) -> bool {
    key_code == CAPS_LOCK_KEY || modifier(key_code).is_some()
}

#[derive(Debug, Default, Clone, Copy)]
struct MenuSession {
    started: f64,
    shifted: bool,
    combined: bool,
    keyed: bool,
    swallowed: bool,
}

/// `ModifierHoldMonitor.tapMaxDuration`: a lone Alt held longer was a hold, not a tap for the menu.
const TAP_MAX_DURATION: f64 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Tracked {
    pub(crate) event: Option<KeyEvent>,
    /// The key released is Alt or Win and the system would read the release
    /// as a tap that opens a menu or Start, though it ended a chord of
    /// modifiers or a captured key. Windows masks it.
    pub(crate) mask_menu: bool,
}

/// Turns raw key downs and ups, by macOS key code, into the event stream the
/// Mac's event tap gives: `FlagsChanged` for modifiers with the new set,
/// `Down` with `is_repeat` for keys held down, `Up`. It never stores which
/// keys were typed beyond what is held at this moment.
#[derive(Debug, Default)]
pub(crate) struct KeyTracker {
    held: [bool; MODIFIERS.len()],
    caps_lock: bool,
    caps_down: bool,
    down: [u128; 2],
    menu: Option<MenuSession>,
}

impl KeyTracker {
    pub(crate) fn set_caps_lock(&mut self, on: bool) {
        self.caps_lock = on;
    }

    pub(crate) fn flags(&self) -> u64 {
        let mut flags = if self.caps_lock { CAPS_LOCK } else { 0 };
        for (modifier, held) in MODIFIERS.iter().zip(self.held) {
            if held {
                flags |= modifier.family.bit() | modifier.device_bit;
            }
        }
        flags
    }

    fn held_family(&self, family: Family) -> bool {
        MODIFIERS.iter().zip(self.held).any(|(modifier, held)| held && modifier.family == family)
    }

    fn menu_families_held(&self) -> usize {
        [Family::Control, Family::Option, Family::Command]
            .into_iter()
            .filter(|family| self.held_family(*family))
            .count()
    }

    fn slot(key_code: u16) -> Option<(usize, u128)> {
        (key_code < 256).then(|| (usize::from(key_code / 128), 1u128 << (key_code % 128)))
    }

    fn is_down(&self, key_code: u16) -> bool {
        Self::slot(key_code).is_some_and(|(index, bit)| self.down[index] & bit != 0)
    }

    fn set_down(&mut self, key_code: u16, down: bool) {
        if let Some((index, bit)) = Self::slot(key_code) {
            if down {
                self.down[index] |= bit;
            } else {
                self.down[index] &= !bit;
            }
        }
    }

    /// `key_code` is the macOS key code, or `None` for a key with no Mac
    /// twin; `swallowed` says the system never sees this key.
    pub(crate) fn key(&mut self, key_code: Option<u16>, pressed: bool, swallowed: bool, timestamp: f64) -> Tracked {
        let key_code = key_code.unwrap_or(UNKNOWN_KEY);
        if let Some(index) = modifier(key_code) {
            return self.modifier(index, pressed, timestamp);
        }
        if key_code == CAPS_LOCK_KEY {
            let toggled = pressed && !self.caps_down;
            self.caps_down = pressed;
            if !toggled {
                return Tracked { event: None, mask_menu: false };
            }
            self.caps_lock = !self.caps_lock;
            return Tracked {
                event: Some(self.event(KeyEventKind::FlagsChanged, key_code, false, timestamp)),
                mask_menu: false,
            };
        }
        if pressed {
            if let Some(menu) = self.menu.as_mut() {
                if swallowed {
                    menu.swallowed = true;
                } else {
                    menu.keyed = true;
                }
            }
            let is_repeat = self.is_down(key_code);
            self.set_down(key_code, true);
            Tracked { event: Some(self.event(KeyEventKind::Down, key_code, is_repeat, timestamp)), mask_menu: false }
        } else {
            self.set_down(key_code, false);
            Tracked { event: Some(self.event(KeyEventKind::Up, key_code, false, timestamp)), mask_menu: false }
        }
    }

    fn modifier(&mut self, index: usize, pressed: bool, timestamp: f64) -> Tracked {
        let family = MODIFIERS[index].family;
        if self.held[index] == pressed {
            return Tracked { event: None, mask_menu: false };
        }
        let mut mask_menu = false;
        if pressed && family.opens_a_menu() && self.menu.is_none() {
            self.menu = Some(MenuSession { started: timestamp, ..MenuSession::default() });
        }
        if !pressed
            && family.opens_a_menu()
            && let Some(menu) = self.menu
        {
            let held_alt = family == Family::Option && !menu.shifted && timestamp - menu.started >= TAP_MAX_DURATION;
            mask_menu = !menu.keyed && (menu.combined || menu.swallowed || held_alt);
        }
        self.held[index] = pressed;
        let (combined, shifted) = (self.menu_families_held() >= 2, self.held_family(Family::Shift));
        if let Some(menu) = self.menu.as_mut() {
            menu.combined |= combined;
            menu.shifted |= shifted;
        }
        if !self.held_family(Family::Option) && !self.held_family(Family::Command) {
            self.menu = None;
        }
        Tracked {
            event: Some(self.event(KeyEventKind::FlagsChanged, MODIFIERS[index].key_code, false, timestamp)),
            mask_menu,
        }
    }

    fn event(&self, kind: KeyEventKind, key_code: u16, is_repeat: bool, timestamp: f64) -> KeyEvent {
        KeyEvent { kind, key_code, modifiers: self.flags(), is_repeat, timestamp }
    }

    /// Forgets every held key, as after a lost hook.
    #[cfg(any(windows, test))]
    pub(crate) fn reset(&mut self) {
        let caps_lock = self.caps_lock;
        *self = Self::default();
        self.caps_lock = caps_lock;
    }
}

/// The left Ctrl that Windows sends ahead of AltGr on layouts that have it
/// carries scan code 0x21D, the left Ctrl's 0x1D with bit 9 set; a real left
/// Ctrl never does.
#[cfg(any(windows, test))]
pub(crate) fn is_altgr_control(virtual_key: u32, scan_code: u32) -> bool {
    virtual_key == 0xA2 && scan_code & 0x200 != 0
}

/// Counts clicks of one button the way AppKit's `clickCount` does: a press
/// within the system's double-click time and distance of the previous one
/// adds one.
#[derive(Debug, Default)]
pub(crate) struct ClickCounter {
    last: Option<(u8, Point, f64, u32)>,
}

impl ClickCounter {
    pub(crate) fn press(&mut self, button: u8, location: Point, timestamp: f64, interval: f64, slop: f64) -> u32 {
        let count = match self.last {
            Some((last_button, last_location, last_time, count))
                if last_button == button
                    && timestamp - last_time <= interval
                    && (location.x - last_location.x).abs() <= slop
                    && (location.y - last_location.y).abs() <= slop =>
            {
                count + 1
            }
            _ => 1,
        };
        self.last = Some((button, location, timestamp, count));
        count
    }
}

/// Senders for every subscriber of one kind of event.
#[derive(Debug)]
pub(crate) struct Fanout<T> {
    senders: Mutex<Vec<UnboundedSender<T>>>,
}

impl<T> Default for Fanout<T> {
    fn default() -> Self {
        Self { senders: Mutex::new(Vec::new()) }
    }
}

impl<T: Clone> Fanout<T> {
    fn senders(&self) -> std::sync::MutexGuard<'_, Vec<UnboundedSender<T>>> {
        self.senders.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    pub(crate) fn subscribe(&self) -> Events<T> {
        let (sender, receiver) = unbounded_channel();
        self.senders().push(sender);
        receiver
    }

    pub(crate) fn send(&self, event: T) {
        self.senders().retain(|sender| sender.send(event.clone()).is_ok());
    }

    pub(crate) fn live(&self) -> bool {
        let mut senders = self.senders();
        senders.retain(|sender| !sender.is_closed());
        !senders.is_empty()
    }

    /// Ends every stream, so subscribers learn the source was lost.
    pub(crate) fn close(&self) {
        self.senders().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: u16 = 0x00;
    const LEFT_CONTROL: u16 = 0x3B;
    const LEFT_OPTION: u16 = 0x3A;
    const RIGHT_OPTION: u16 = 0x3D;
    const LEFT_SHIFT: u16 = 0x38;
    const LEFT_COMMAND: u16 = 0x37;


    #[cfg(windows)]
    #[test]
    fn flags_from_held_keys_match_the_tracked_flags() {
        for held in [vec![LEFT_OPTION, LEFT_COMMAND], vec![LEFT_CONTROL, RIGHT_OPTION], vec![LEFT_SHIFT], vec![]] {
            let mut tracker = KeyTracker::default();
            for code in &held {
                tracker.key(Some(*code), true, false, 0.0);
            }
            assert_eq!(flags_of(|code| held.contains(&code), false), tracker.flags(), "{held:?}");
        }
        assert_eq!(flags_of(|_| false, true), CAPS_LOCK);
    }

    fn flags(tracked: Tracked) -> u64 {
        tracked.event.unwrap().modifiers
    }

    #[test]
    fn modifiers_report_the_new_set_with_the_side_bit() {
        let mut keys = KeyTracker::default();
        let down = keys.key(Some(LEFT_CONTROL), true, false, 0.0);
        assert_eq!(down.event.unwrap().kind, KeyEventKind::FlagsChanged);
        assert_eq!(flags(down), CONTROL | 0x1);
        assert_eq!(flags(keys.key(Some(RIGHT_OPTION), true, false, 0.0)), CONTROL | 0x1 | OPTION | 0x40);
        assert_eq!(flags(keys.key(Some(LEFT_CONTROL), false, false, 0.0)), OPTION | 0x40);
        assert_eq!(flags(keys.key(Some(RIGHT_OPTION), false, false, 0.0)), 0);
    }

    #[test]
    fn a_held_modifiers_repeat_changes_nothing() {
        let mut keys = KeyTracker::default();
        keys.key(Some(LEFT_CONTROL), true, false, 0.0);
        assert_eq!(keys.key(Some(LEFT_CONTROL), true, false, 0.1).event, None);
    }

    #[test]
    fn a_held_key_repeats_and_the_release_clears_it() {
        let mut keys = KeyTracker::default();
        assert!(!keys.key(Some(A), true, false, 0.0).event.unwrap().is_repeat);
        assert!(keys.key(Some(A), true, false, 0.1).event.unwrap().is_repeat);
        assert_eq!(keys.key(Some(A), false, false, 0.2).event.unwrap().kind, KeyEventKind::Up);
        assert!(!keys.key(Some(A), true, false, 0.3).event.unwrap().is_repeat);
    }

    #[test]
    fn caps_lock_toggles_on_press_only() {
        let mut keys = KeyTracker::default();
        assert_eq!(flags(keys.key(Some(CAPS_LOCK_KEY), true, false, 0.0)), CAPS_LOCK);
        assert_eq!(keys.key(Some(CAPS_LOCK_KEY), true, false, 0.0).event, None);
        assert_eq!(keys.key(Some(CAPS_LOCK_KEY), false, false, 0.0).event, None);
        assert_eq!(flags(keys.key(Some(CAPS_LOCK_KEY), true, false, 0.0)), 0);
    }

    #[test]
    fn unknown_keys_still_go_down() {
        let mut keys = KeyTracker::default();
        let event = keys.key(None, true, false, 0.0).event.unwrap();
        assert_eq!((event.kind, event.key_code), (KeyEventKind::Down, UNKNOWN_KEY));
    }

    #[test]
    fn releasing_a_held_control_alt_chord_masks_the_alt_release() {
        let mut keys = KeyTracker::default();
        keys.key(Some(LEFT_CONTROL), true, false, 0.0);
        keys.key(Some(LEFT_OPTION), true, false, 0.0);
        assert!(!keys.key(Some(LEFT_CONTROL), false, false, 0.5).mask_menu);
        assert!(keys.key(Some(LEFT_OPTION), false, false, 0.6).mask_menu);
    }

    #[test]
    fn an_alt_win_hold_masks_both_releases() {
        let mut keys = KeyTracker::default();
        keys.key(Some(LEFT_OPTION), true, false, 0.0);
        keys.key(Some(LEFT_COMMAND), true, false, 0.0);
        assert!(keys.key(Some(LEFT_COMMAND), false, false, 0.5).mask_menu);
        assert!(keys.key(Some(LEFT_OPTION), false, false, 0.6).mask_menu);
    }

    #[test]
    fn a_lone_alt_tap_still_opens_the_menu() {
        let mut keys = KeyTracker::default();
        keys.key(Some(LEFT_OPTION), true, false, 0.0);
        assert!(!keys.key(Some(LEFT_OPTION), false, false, 0.1).mask_menu);
    }

    #[test]
    fn a_lone_alt_held_past_a_tap_is_masked() {
        let mut keys = KeyTracker::default();
        keys.key(Some(RIGHT_OPTION), true, false, 0.0);
        assert!(keys.key(Some(RIGHT_OPTION), false, false, 0.6).mask_menu);
    }

    #[test]
    fn shift_alt_still_switches_the_input_language() {
        let mut keys = KeyTracker::default();
        keys.key(Some(LEFT_SHIFT), true, false, 0.0);
        keys.key(Some(LEFT_OPTION), true, false, 0.0);
        assert!(!keys.key(Some(LEFT_OPTION), false, false, 0.6).mask_menu);
    }

    #[test]
    fn a_chord_with_a_key_is_left_to_the_system() {
        let mut keys = KeyTracker::default();
        keys.key(Some(LEFT_CONTROL), true, false, 0.0);
        keys.key(Some(LEFT_OPTION), true, false, 0.0);
        keys.key(Some(A), true, false, 0.1);
        keys.key(Some(A), false, false, 0.2);
        assert!(!keys.key(Some(LEFT_OPTION), false, false, 0.3).mask_menu);
    }

    #[test]
    fn alt_with_a_swallowed_key_is_masked() {
        let mut keys = KeyTracker::default();
        keys.key(Some(LEFT_OPTION), true, false, 0.0);
        keys.key(Some(A), true, true, 0.1);
        assert!(keys.key(Some(LEFT_OPTION), false, false, 0.3).mask_menu);
    }

    #[test]
    fn reset_forgets_held_keys_but_keeps_caps_lock() {
        let mut keys = KeyTracker::default();
        keys.set_caps_lock(true);
        keys.key(Some(LEFT_CONTROL), true, false, 0.0);
        keys.reset();
        assert_eq!(keys.flags(), CAPS_LOCK);
    }

    #[test]
    fn only_the_altgr_scan_code_marks_a_fake_control() {
        assert!(is_altgr_control(0xA2, 0x21D));
        assert!(!is_altgr_control(0xA2, 0x1D));
        assert!(!is_altgr_control(0xA3, 0x21D));
    }

    #[test]
    fn clicks_count_within_time_and_distance() {
        let mut clicks = ClickCounter::default();
        let at = Point::new(10.0, 10.0);
        assert_eq!(clicks.press(1, at, 0.0, 0.5, 4.0), 1);
        assert_eq!(clicks.press(1, Point::new(12.0, 11.0), 0.3, 0.5, 4.0), 2);
        assert_eq!(clicks.press(1, at, 0.9, 0.5, 4.0), 1);
        assert_eq!(clicks.press(3, at, 1.0, 0.5, 4.0), 1);
        assert_eq!(clicks.press(3, Point::new(30.0, 10.0), 1.1, 0.5, 4.0), 1);
    }
}
