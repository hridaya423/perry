use ::windows::Win32::System::Registry::HKEY_CURRENT_USER;

use super::reserved::{WindowsHotkeyPolicy, windows_reserved};
use super::{SymbolicHotkey, SystemHotkeys};
use crate::permissions::windows::{registry_dword, registry_string};

const EXPLORER_POLICIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
const EXPLORER_ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";

/// The shortcuts Windows and Explorer reserve, less those the `NoWinKeys`
/// and `DisabledHotkeys` settings turn off. Read afresh on each call.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsSystemHotkeys;

impl SystemHotkeys for WindowsSystemHotkeys {
    fn reserved(&self) -> Vec<SymbolicHotkey> {
        let disabled = registry_string(HKEY_CURRENT_USER, EXPLORER_ADVANCED, "DisabledHotkeys").unwrap_or_default();
        windows_reserved(WindowsHotkeyPolicy {
            no_win_keys: registry_dword(HKEY_CURRENT_USER, EXPLORER_POLICIES, "NoWinKeys") == Some(1),
            disabled_hotkeys: &disabled,
        })
    }
}
