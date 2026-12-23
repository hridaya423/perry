//! How user-facing copy names the computer Perry runs on and its store for saved sign-ins.

/// "Mac" on macOS and "computer" elsewhere, as in "on this computer".
pub const COMPUTER: &str = if cfg!(target_os = "macos") { "Mac" } else { "computer" };

/// The system's store for saved sign-ins: Keychain on macOS, Credential Manager on Windows, the keyring on Linux.
pub const CREDENTIAL_STORE: &str = if cfg!(target_os = "macos") {
    "Keychain"
} else if cfg!(windows) {
    "Credential Manager"
} else {
    "keyring"
};
