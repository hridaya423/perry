use std::fmt;

mod encrypted_file;
#[cfg(target_os = "linux")]
mod linux;
mod naming;
mod unavailable;
#[cfg(windows)]
mod windows;

pub use encrypted_file::{EncryptedFileSecretStore, KdfCost};
#[cfg(target_os = "linux")]
pub use linux::SecretServiceStore;
pub use naming::{
    credential_account, credential_filter, credential_target, secret_service_attributes, secret_service_label,
};
pub use unavailable::UnavailableSecretStore;
#[cfg(windows)]
pub use windows::CredentialManagerStore;

/// A failure from the platform secret store.
///
/// `status` uses the macOS Security framework's `OSStatus` values wherever a
/// Windows or Linux failure has a Keychain equivalent, so the app can show one
/// message per status on every system. A Windows error with no equivalent is
/// passed through as its positive Win32 code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretStoreError {
    pub status: i32,
}

impl SecretStoreError {
    /// `errSecNotAvailable`: no secret store can be reached. On Linux, no Secret
    /// Service is running on the session bus; on Windows, the logon session has
    /// no credentials (a service or SSH session).
    pub const NOT_AVAILABLE: i32 = -25291;
    /// `errSecInteractionNotAllowed`: the store is locked and cannot prompt.
    pub const INTERACTION_NOT_ALLOWED: i32 = -25308;
    /// `errSecUserCanceled`: the user dismissed the unlock prompt.
    pub const USER_CANCELED: i32 = -128;
    /// `errSecAuthFailed`: the passphrase of an encrypted secrets file is wrong.
    pub const AUTH_FAILED: i32 = -25293;
    /// `errSecDecode`: stored data is malformed.
    pub const DECODE: i32 = -26275;
    /// `errSecParam`: a service or account name the store cannot hold.
    pub const PARAM: i32 = -50;
    /// `errSecIO`: a file read or write failed.
    pub const IO: i32 = -36;
    /// `errSecInternalComponent`: the store failed in a way with no closer status.
    pub const INTERNAL: i32 = -2070;

    pub const fn new(status: i32) -> Self {
        Self { status }
    }

    /// True when no secret store exists here, which the app shows as a setup
    /// problem rather than a failure of one secret.
    pub fn is_unavailable(self) -> bool {
        self.status == Self::NOT_AVAILABLE
    }
}

impl fmt::Display for SecretStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self.status {
            Self::NOT_AVAILABLE => "no secret store is available in this session",
            Self::INTERACTION_NOT_ALLOWED => "the secret store is locked",
            Self::USER_CANCELED => "the unlock prompt was dismissed",
            Self::AUTH_FAILED => "the passphrase is wrong",
            Self::DECODE => "stored secret data is malformed",
            Self::PARAM => "the service or account name is not valid here",
            Self::IO => "reading or writing secret storage failed",
            _ => return write!(f, "secret store status {}", self.status),
        };
        write!(f, "{reason} (status {})", self.status)
    }
}

impl std::error::Error for SecretStoreError {}

/// Generic passwords keyed by service and account: the macOS Keychain's model.
pub trait SecretStore: Send + Sync {
    /// Creates the item or replaces its secret.
    fn save(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), SecretStoreError>;
    /// `Ok(None)` when no item exists.
    fn read(&self, service: &str, account: &str) -> Result<Option<Vec<u8>>, SecretStoreError>;
    /// Succeeds when no item exists.
    fn delete(&self, service: &str, account: &str) -> Result<(), SecretStoreError>;
    /// Every account name stored under `service`, as stored, in any order.
    fn accounts(&self, service: &str) -> Result<Vec<String>, SecretStoreError>;
}
