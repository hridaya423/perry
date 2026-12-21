//! Apps and system surfaces Perry must never read, on every system the port runs on.
//!
//! An app identifier is what `WindowContext::app_bundle_id` holds:
//!
//! - macOS: the bundle identifier, as Swift's `TrustGuard` uses it.
//! - Windows: the file name of the window's process image, such as `1Password.exe`. A full path is
//!   reduced to its file name before matching. Surfaces with no executable of their own, such as
//!   Credential Manager inside the Control Panel, are matched by window title instead.
//! - Linux: any one of the window's desktop file ID (`1password.desktop`), its X11 `WM_CLASS`
//!   instance or class, its Wayland `app_id`, or its AT-SPI application name. Each table entry lists
//!   every value the app is known to use, so whichever one the caller has will match. Surfaces drawn
//!   by the shell itself, such as GNOME's polkit dialog, are matched by window title.
//!
//! Matching ignores case. An entry ending in `*` matches every identifier that starts with the rest
//! of the entry; it marks a name not yet confirmed on an installed copy.

use std::sync::Arc;

use perry_platform::workspace::{ProtectedCheck, WindowIdentity};

use crate::trust_guard::{TrustGuard, WindowContext};

/// One protected app across the three systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtectedApp {
    pub macos: Option<&'static str>,
    pub windows: &'static [&'static str],
    pub linux: &'static [&'static str],
}

const fn app(
    macos: Option<&'static str>,
    windows: &'static [&'static str],
    linux: &'static [&'static str],
) -> ProtectedApp {
    ProtectedApp { macos, windows, linux }
}

/// Every protected app. The macOS column holds `TrustGuard`'s seven defaults.
pub const PROTECTED_APPS: [ProtectedApp; 17] = [
    app(
        Some("com.apple.KeychainAccess"),
        &[],
        &[
            "org.gnome.Seahorse.desktop",
            "org.gnome.Seahorse",
            "org.gnome.seahorse.Application.desktop",
            "org.gnome.seahorse.Application",
            "seahorse",
        ],
    ),
    app(
        Some("com.agilebits.onepassword-osx"),
        &["1Password.exe"],
        &["1password.desktop", "1password", "com.onepassword.OnePassword.desktop", "com.onepassword.OnePassword"],
    ),
    app(Some("com.agilebits.onepassword7"), &["1Password.exe"], &[]),
    app(Some("com.lastpass.LastPass"), &["lastpass*"], &[]),
    app(
        Some("com.bitwarden.desktop"),
        &["Bitwarden.exe"],
        &[
            "bitwarden.desktop",
            "bitwarden",
            "com.bitwarden.desktop.desktop",
            "com.bitwarden.desktop",
            "bitwarden_bitwarden.desktop",
            "bitwarden_bitwarden",
        ],
    ),
    app(Some("com.dashlane.dashlanephonehome"), &[], &[]),
    app(Some("com.keepersecurity.KeeperDesktop"), &["keeperpasswordmanager.exe", "keeper*"], &["keeper*"]),
    app(None, &["CredentialUIBroker.exe"], &[]),
    app(None, &["consent.exe"], &[]),
    app(None, &["SecHealthUI.exe"], &[]),
    app(None, &[], &["org.kde.kwalletmanager.desktop", "org.kde.kwalletmanager", "kwalletmanager5-kwalletd.desktop"]),
    app(None, &[], &["org.kde.kwalletmanager5.desktop", "org.kde.kwalletmanager5", "kwalletmanager5"]),
    app(None, &[], &["kwalletd5", "kwalletd6"]),
    app(None, &[], &["gcr-prompter.desktop", "gcr-prompter"]),
    app(
        None,
        &[],
        &[
            "org.kde.polkit-kde-authentication-agent-1.desktop",
            "org.kde.polkit-kde-authentication-agent-1",
            "polkit-kde-authentication-agent-1.desktop",
            "polkit-kde-authentication-agent-1",
        ],
    ),
    app(None, &["KeePass.exe"], &["keepass2.desktop", "keepass2"]),
    app(
        None,
        &["KeePassXC.exe"],
        &["org.keepassxc.KeePassXC.desktop", "org.keepassxc.KeePassXC", "keepassxc.desktop", "keepassxc"],
    ),
];

/// Window-title phrases that mark a protected surface on Windows, matched anywhere in the title.
pub const WINDOWS_PROTECTED_TITLES: [&str; 1] = ["credential manager"];

/// Window-title phrases that mark a protected surface on Linux, matched anywhere in the title.
/// GNOME Shell titles its polkit dialog "Authentication Required" and shows a keyring prompt's
/// message, "Authentication required", as its title; `gcr-prompter` titles the window
/// "Unlock Keyring" or "Unlock Login Keyring".
pub const LINUX_PROTECTED_TITLES: [&str; 3] = ["authentication required", "unlock keyring", "unlock login keyring"];

impl ProtectedApp {
    /// The identifiers on the system this build runs on: the bundle identifier on macOS.
    pub fn current(&self) -> Vec<&'static str> {
        if cfg!(windows) {
            self.windows.to_vec()
        } else if cfg!(target_os = "linux") {
            self.linux.to_vec()
        } else {
            self.macos.into_iter().collect()
        }
    }
}

/// The protected identifiers and patterns for the system this build runs on.
pub fn current_protected_app_ids() -> Vec<&'static str> {
    PROTECTED_APPS.iter().flat_map(ProtectedApp::current).collect()
}

/// The protected window-title phrases for the system this build runs on.
pub fn current_protected_titles() -> &'static [&'static str] {
    if cfg!(windows) {
        &WINDOWS_PROTECTED_TITLES
    } else if cfg!(target_os = "linux") {
        &LINUX_PROTECTED_TITLES
    } else {
        &[]
    }
}

/// The check every platform reader, capture and insertion path takes: the
/// protected apps and titles of this system, without `TrustGuard`'s
/// sensitive-title keywords, asked once per identifier a window has. A window
/// with no identifier is judged by its title alone.
pub fn protected_check() -> ProtectedCheck {
    protected_check_adding(&[])
}

/// [`protected_check`] with more identifiers, for a test that needs a protected app it can start.
pub fn protected_check_adding(extra: &[&str]) -> ProtectedCheck {
    let guard = TrustGuard::new(
        current_protected_app_ids().into_iter().chain(extra.iter().copied()),
        current_protected_titles().iter().copied(),
    );
    Arc::new(move |identity: &WindowIdentity| {
        if identity.app_ids.is_empty() {
            return guard.is_window_blocked(Some(&WindowContext::new("", &identity.title)));
        }
        identity.app_ids.iter().any(|id| guard.is_window_blocked(Some(&WindowContext::new(id, &identity.title))))
    })
}

/// The identifier `TrustGuard` compares: lower-cased and, on Windows, reduced to its file name.
pub fn normalized_app_id(app_id: &str) -> String {
    let app_id = if cfg!(windows) { app_id.rsplit(['\\', '/']).next().unwrap_or(app_id) } else { app_id };
    app_id.to_lowercase()
}
