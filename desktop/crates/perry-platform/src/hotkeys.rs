pub mod keymap;
#[cfg(target_os = "linux")]
mod linux;
pub mod reserved;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::LinuxSystemHotkeys;
#[cfg(windows)]
pub use windows::WindowsSystemHotkeys;

/// A shortcut as macOS stores it: a macOS virtual key code and `NSEvent`
/// modifier flags. On Windows and Linux the Windows or Super key is
/// [`COMMAND`], as macOS treats it on a PC keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SymbolicHotkey {
    pub key_code: i64,
    pub modifiers: i64,
}

pub const SHIFT: i64 = 0x20000;
pub const CONTROL: i64 = 0x40000;
pub const OPTION: i64 = 0x80000;
pub const COMMAND: i64 = 0x100000;

/// Keyboard shortcuts the operating system reserves, so Perry can avoid them.
pub trait SystemHotkeys: Send + Sync {
    fn reserved(&self) -> Vec<SymbolicHotkey>;
}
