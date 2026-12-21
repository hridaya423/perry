//! Global keyboard and pointer events, in place of `CGEventTap` and
//! `NSEvent.addGlobalMonitorForEvents`.

#[cfg(any(windows, target_os = "linux"))]
use std::sync::OnceLock;
#[cfg(any(windows, target_os = "linux"))]
use std::time::Instant;

use crate::geometry::Point;
use crate::service::{Events, ServiceResult};

#[cfg(target_os = "linux")]
mod linux;
pub(crate) mod tracker;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::SystemInputMonitor;
#[cfg(windows)]
pub use windows::SystemInputMonitor;

/// The key code of a key that has no macOS twin in
/// [`crate::hotkeys::keymap`]. It still goes down, so it still cancels a hold.
pub const UNKNOWN_KEY: u16 = u16::MAX;

/// Seconds since the first input event of this process, the clock of every
/// event's `timestamp`.
#[cfg(any(windows, target_os = "linux"))]
pub(crate) fn monotonic() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyEventKind {
    Down,
    Up,
    /// A modifier key changed; `modifiers` holds the new set.
    FlagsChanged,
}

/// A key event with a macOS virtual key code and `NSEvent` modifier bits,
/// the convention of [`crate::SymbolicHotkey`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyEvent {
    pub kind: KeyEventKind,
    pub key_code: u16,
    pub modifiers: u64,
    pub is_repeat: bool,
    /// Seconds on a monotonic clock.
    pub timestamp: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerEventKind {
    Moved,
    LeftDown,
    LeftUp,
    LeftDragged,
    RightDown,
    RightUp,
    Scroll,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerEvent {
    pub kind: PointerEventKind,
    pub location: Point,
    pub modifiers: u64,
    pub click_count: u32,
    pub timestamp: f64,
    /// A press, release or scroll that lands on one of this process's own windows. The Mac's
    /// global monitors never see those, so recorders and guides skip them. Always false for moves.
    pub on_own_window: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputKind {
    Keys,
    Pointer,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputEvent {
    Key(KeyEvent),
    Pointer(PointerEvent),
}

/// Observes input everywhere on the desktop. Implementations run their
/// hook on a thread of their own and never block it on a subscriber.
pub trait InputMonitor: Send + Sync {
    fn subscribe(&self, kind: InputKind) -> ServiceResult<Events<InputEvent>>;
    fn pointer_location(&self) -> Option<Point>;
    /// While on, key events are delivered and swallowed, for the shortcut recorder.
    fn capture_keys(&self, capture: bool) -> ServiceResult<()>;
}
