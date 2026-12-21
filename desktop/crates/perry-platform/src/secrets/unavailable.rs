use super::{SecretStore, SecretStoreError};

/// The store of a session that has none: every operation fails with
/// [`SecretStoreError::NOT_AVAILABLE`], so nothing ever looks saved that was not.
#[derive(Debug, Clone)]
pub struct UnavailableSecretStore {
    message: String,
}

impl UnavailableSecretStore {
    /// `cause` is why the system's store could not be reached.
    pub fn new(cause: impl std::fmt::Display) -> Self {
        let remedy = if cfg!(windows) {
            "Perry can’t reach Credential Manager. Sign in at the computer, then restart Perry."
        } else {
            "Perry can’t reach a keyring. Start GNOME Keyring or KWallet, then restart Perry."
        };
        Self { message: format!("{remedy} ({cause})") }
    }

    /// What is wrong and what the person can do about it.
    pub fn message(&self) -> &str {
        &self.message
    }

    fn refuse<T>(&self, operation: &str) -> Result<T, SecretStoreError> {
        eprintln!("perry: secret not {operation}: {}", self.message);
        Err(SecretStoreError::new(SecretStoreError::NOT_AVAILABLE))
    }
}

impl SecretStore for UnavailableSecretStore {
    fn save(&self, _service: &str, _account: &str, _secret: &[u8]) -> Result<(), SecretStoreError> {
        self.refuse("saved")
    }

    fn read(&self, _service: &str, _account: &str) -> Result<Option<Vec<u8>>, SecretStoreError> {
        self.refuse("read")
    }

    fn delete(&self, _service: &str, _account: &str) -> Result<(), SecretStoreError> {
        self.refuse("deleted")
    }

    fn accounts(&self, _service: &str) -> Result<Vec<String>, SecretStoreError> {
        self.refuse("listed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_saved_read_deleted_or_listed_and_every_failure_says_not_available() {
        let store = UnavailableSecretStore::new("no session bus");
        let unavailable = SecretStoreError::new(SecretStoreError::NOT_AVAILABLE);
        assert_eq!(store.save("dev.perry.keys", "openai", b"secret"), Err(unavailable));
        assert_eq!(store.read("dev.perry.keys", "openai"), Err(unavailable));
        assert_eq!(store.delete("dev.perry.keys", "openai"), Err(unavailable));
        assert_eq!(store.accounts("dev.perry.keys"), Err(unavailable));
        assert!(store.message().contains("restart Perry"));
        assert!(store.message().ends_with("(no session bus)"));
    }
}
