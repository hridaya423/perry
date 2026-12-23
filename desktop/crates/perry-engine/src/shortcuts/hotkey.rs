//! `HotkeyController`: the wake chord ("Open Perry") as a system-wide hotkey
//! through the platform's `GlobalHotkeys`, in place of Carbon's
//! `RegisterEventHotKey`. Modifiers are kept as Carbon bits, as on the Mac.

use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use perry_platform::defaults::Defaults;
use perry_platform::global_hotkeys::{Chord, GlobalHotkeys, HotkeyEvent};
use perry_platform::service::ServiceError;
use tokio::task::JoinHandle;

use super::gesture::{Gesture, ModifierSet};
use crate::preferences;

pub const CMD_KEY: u32 = 0x100;
pub const SHIFT_KEY: u32 = 0x200;
pub const OPTION_KEY: u32 = 0x800;
pub const CONTROL_KEY: u32 = 0x1000;
/// `kVK_ANSI_P`.
pub const KEY_P: u32 = 35;
/// Carbon's `eventHotKeyExistsErr`: another app holds the shortcut.
pub const HOT_KEY_EXISTS: i32 = -9878;
/// Carbon's `eventHotKeyInvalidErr`.
pub const HOT_KEY_INVALID: i32 = -9879;
pub const WAKE_HOTKEY_ID: &str = "perry.wake";
/// The dictation chord, grabbed on X11 only so the app in front never receives its key; the
/// raw key listener still sees the press and release.
pub const DICTATE_CHORD_ID: &str = "perry.dictate.chord";

/// `Gesture.carbonHotkey`: a chord's key code and Carbon modifiers, or `None`
/// for anything Carbon cannot register.
pub fn carbon_hotkey(gesture: Gesture) -> Option<(u32, u32)> {
    let Gesture::Chord(set, key) = gesture else { return None };
    let mut modifiers = 0;
    for (member, bit) in [
        (ModifierSet::CONTROL, CONTROL_KEY),
        (ModifierSet::OPTION, OPTION_KEY),
        (ModifierSet::SHIFT, SHIFT_KEY),
        (ModifierSet::COMMAND, CMD_KEY),
    ] {
        if set.contains(member) {
            modifiers |= bit;
        }
    }
    (modifiers != 0).then_some((u32::from(key), modifiers))
}

pub(crate) fn chord(modifiers: u32, key_code: u32) -> Chord {
    let mut flags = 0;
    for (bit, flag) in [
        (CONTROL_KEY, perry_platform::hotkeys::CONTROL),
        (OPTION_KEY, perry_platform::hotkeys::OPTION),
        (SHIFT_KEY, perry_platform::hotkeys::SHIFT),
        (CMD_KEY, perry_platform::hotkeys::COMMAND),
    ] {
        if modifiers & bit != 0 {
            flags |= flag as u64;
        }
    }
    Chord { key_code: key_code as u16, modifiers: flags }
}

const NEEDS_MODIFIER: &str = if cfg!(target_os = "macos") {
    "A shortcut needs ⌃, ⌥, ⇧ or ⌘ together with a key. Choose another shortcut."
} else if cfg!(windows) {
    "A shortcut needs Ctrl, Alt, Shift or Win together with a key. Choose another shortcut."
} else {
    "A shortcut needs Ctrl, Alt, Shift or Super together with a key. Choose another shortcut."
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyError {
    EventHandler(i32),
    Registration(i32),
    Restoration,
    NeedsModifier,
}

impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EventHandler(status) | Self::Registration(status) => {
                write!(f, "I couldn’t set that shortcut. Choose another shortcut.\nError code: {status}")
            }
            Self::Restoration => f.write_str("I couldn’t restore the old shortcut. Choose a new one to try again."),
            Self::NeedsModifier => f.write_str(NEEDS_MODIFIER),
        }
    }
}

impl std::error::Error for HotkeyError {}

fn status(error: &ServiceError) -> i32 {
    match error {
        ServiceError::Denied(_) => HOT_KEY_EXISTS,
        ServiceError::NotAvailable(_) | ServiceError::Failed(_) => HOT_KEY_INVALID,
    }
}

/// One registered hotkey. It is unregistered when dropped. Runs on the main actor.
pub struct HotkeyController {
    hotkeys: Arc<dyn GlobalHotkeys>,
    id: String,
    modifiers: u32,
    key_code: u32,
    listener: JoinHandle<()>,
}

impl HotkeyController {
    pub fn new(
        hotkeys: Arc<dyn GlobalHotkeys>,
        modifiers: u32,
        key_code: u32,
        id: &str,
        handler: impl Fn() + 'static,
    ) -> Result<Self, HotkeyError> {
        let mut events = hotkeys.events();
        hotkeys.register(id, chord(modifiers, key_code)).map_err(|error| HotkeyError::Registration(status(&error)))?;
        let handler = Rc::new(handler);
        let own = id.to_owned();
        let listener = tokio::task::spawn_local(async move {
            while let Some(event) = events.recv().await {
                if event == HotkeyEvent::Activated(own.clone()) {
                    handler();
                }
            }
        });
        Ok(Self { hotkeys, id: id.into(), modifiers, key_code, listener })
    }

    pub fn modifiers(&self) -> u32 {
        self.modifiers
    }

    pub fn key_code(&self) -> u32 {
        self.key_code
    }

    /// Swaps the registration, putting the old one back when the new one fails.
    pub fn update(&mut self, modifiers: u32, key_code: u32) -> Result<(), HotkeyError> {
        self.hotkeys.unregister(&self.id);
        match self.hotkeys.register(&self.id, chord(modifiers, key_code)) {
            Ok(()) => {
                self.modifiers = modifiers;
                self.key_code = key_code;
                Ok(())
            }
            Err(error) => {
                self.hotkeys
                    .register(&self.id, chord(self.modifiers, self.key_code))
                    .map_err(|_| HotkeyError::Restoration)?;
                Err(HotkeyError::Registration(status(&error)))
            }
        }
    }
}

impl Drop for HotkeyController {
    fn drop(&mut self) {
        self.listener.abort();
        self.hotkeys.unregister(&self.id);
    }
}

/// `AppController.updateWakeShortcut`: registers `gesture` as the wake
/// hotkey, then saves it. Returns the status line.
pub fn update_wake_shortcut(
    hotkey: &mut Option<HotkeyController>,
    hotkeys: Arc<dyn GlobalHotkeys>,
    defaults: &dyn Defaults,
    gesture: Gesture,
    handler: impl Fn() + 'static,
) -> Result<String, HotkeyError> {
    let (key_code, modifiers) = carbon_hotkey(gesture).ok_or(HotkeyError::NeedsModifier)?;
    match hotkey {
        Some(hotkey) => hotkey.update(modifiers, key_code)?,
        None => *hotkey = Some(HotkeyController::new(hotkeys, modifiers, key_code, WAKE_HOTKEY_ID, handler)?),
    }
    preferences::set_wake_gesture(defaults, gesture);
    Ok(format!("Wake shortcut changed to {}.", gesture.plain_keys()))
}
