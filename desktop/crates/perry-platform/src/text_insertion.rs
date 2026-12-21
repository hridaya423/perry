//! Typing dictated text into another app.
//!
//! Every implementation refuses a password field, a protected app
//! (`perry_core::protected_apps`) and an app other than `target` in front, and
//! puts the clipboard back after a paste. On Windows it also refuses a window
//! of a higher integrity level, which would drop the input silently (UIPI).

use crate::service::ServiceResult;
use crate::workspace::AppRef;

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(target_os = "linux")]
pub use linux::SystemTextInsertion;
#[cfg(windows)]
pub use windows::SystemTextInsertion;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertionMethod {
    Accessibility,
    Paste,
    Keystrokes,
}

pub trait TextInsertion: Send + Sync {
    fn insert(&self, text: &str, target: Option<&AppRef>) -> ServiceResult<InsertionMethod>;
}

pub const SECURE_FIELD: &str = "Perry does not type into password fields";
pub const PROTECTED_APP: &str = "Perry does not type into this app";
pub const TARGET_MOVED: &str = "The app you dictated into is no longer in front";
pub const ELEVATED_TARGET: &str =
    "This app is running as administrator, so Windows blocks typing from Perry. Paste the text yourself.";

/// Windows mandatory integrity RIDs (`SECURITY_MANDATORY_*_RID`).
pub const MEDIUM_INTEGRITY: u32 = 0x2000;
pub const HIGH_INTEGRITY: u32 = 0x3000;

/// Whether User Interface Privilege Isolation drops Perry's input to a process.
/// A target whose integrity level cannot be read counts as higher: elevated
/// processes refuse a medium-integrity caller exactly that query.
pub fn uipi_blocks(own_integrity: u32, target_integrity: Option<u32>) -> bool {
    target_integrity.is_none_or(|target| target > own_integrity)
}

/// One key press when typing text key by key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keystroke {
    /// A UTF-16 code unit sent as a Unicode character (`KEYEVENTF_UNICODE`), or a Unicode scalar on X11.
    Unit(u32),
    Enter,
    Tab,
}

/// `text` as key presses: line breaks (`\r\n`, `\r` or `\n`) become one Enter, tabs a Tab.
pub fn keystrokes(text: &str, utf16: bool) -> Vec<Keystroke> {
    let mut strokes = Vec::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' => {
                if characters.peek() == Some(&'\n') {
                    characters.next();
                }
                strokes.push(Keystroke::Enter);
            }
            '\n' => strokes.push(Keystroke::Enter),
            '\t' => strokes.push(Keystroke::Tab),
            character if utf16 => {
                let mut units = [0u16; 2];
                strokes.extend(character.encode_utf16(&mut units).iter().map(|&unit| Keystroke::Unit(u32::from(unit))));
            }
            character => strokes.push(Keystroke::Unit(u32::from(character))),
        }
    }
    strokes
}

/// Whether the clipboard may be put back after a paste: only while it still
/// holds what Perry put there, so a copy the person made meanwhile survives.
pub fn may_restore(change_count_after_set: u64, change_count_now: u64) -> bool {
    change_count_after_set == change_count_now
}
