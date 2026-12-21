//! The screens, in place of `NSScreen`.
//!
//! Every frame is in logical points of one desktop with a top-left origin;
//! [`layout::DesktopLayout`] defines how system pixels map to it.

use crate::geometry::{Point, Rect};
use crate::service::Events;

pub mod layout;
#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(target_os = "linux")]
pub use linux::SystemDisplays;
#[cfg(windows)]
pub use windows::SystemDisplays;

#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub id: String,
    pub frame: Rect,
    /// The frame less task bars, docks and panels.
    pub visible_frame: Rect,
    pub scale: f64,
    /// Always false on Windows and Linux; kept so notch logic ports unchanged.
    pub has_notch: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayEvent {
    Changed,
}

pub trait Displays: Send + Sync {
    fn list(&self) -> Vec<Display>;
    fn screen_at(&self, point: Point) -> Option<Display>;
    fn events(&self) -> Events<DisplayEvent>;
}
