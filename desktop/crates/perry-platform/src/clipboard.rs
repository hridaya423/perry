//! The system clipboard, in place of `NSPasteboard`.

pub mod formats;
#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(target_os = "linux")]
pub use linux::SystemClipboard;
#[cfg(windows)]
pub use windows::SystemClipboard;

pub trait Clipboard: Send + Sync {
    fn get_text(&self) -> Option<String>;
    fn set_text(&self, text: &str) -> bool;
    /// Increases whenever the clipboard changes, as `NSPasteboard.changeCount`.
    fn change_count(&self) -> u64;
}
