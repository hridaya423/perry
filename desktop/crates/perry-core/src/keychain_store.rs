use std::collections::BTreeSet;
use std::sync::Arc;

use perry_platform::SecretStore;

/// `errSecDecode`, which the Swift code reports for undecodable items.
pub const ERR_SEC_DECODE: i32 = -26275;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeychainError {
    Unhandled(i32),
}

impl std::fmt::Display for KeychainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self::Unhandled(status) = self;
        write!(f, "unhandled secret store status {status}")
    }
}

impl std::error::Error for KeychainError {}

impl From<perry_platform::SecretStoreError> for KeychainError {
    fn from(error: perry_platform::SecretStoreError) -> Self {
        Self::Unhandled(error.status)
    }
}

pub const DEFAULT_SERVICE: &str = "dev.perry.keys";

#[derive(Clone)]
pub struct KeychainStore {
    service: String,
    store: Arc<dyn SecretStore>,
}

impl KeychainStore {
    pub fn new(service: impl Into<String>, store: Arc<dyn SecretStore>) -> Self {
        Self { service: service.into(), store }
    }

    pub fn save(&self, secret: &str, account: &str) -> Result<(), KeychainError> {
        Ok(self.store.save(&self.service, account, secret.as_bytes())?)
    }

    pub fn read_checked(&self, account: &str) -> Result<Option<String>, KeychainError> {
        match self.store.read(&self.service, account)? {
            None => Ok(None),
            Some(data) => String::from_utf8(data).map(Some).map_err(|_| KeychainError::Unhandled(ERR_SEC_DECODE)),
        }
    }

    pub fn delete_checked(&self, account: &str) -> Result<(), KeychainError> {
        Ok(self.store.delete(&self.service, account)?)
    }

    /// Every account under this service, deduplicated and sorted.
    pub fn accounts(&self) -> Result<Vec<String>, KeychainError> {
        let accounts = self.store.accounts(&self.service)?;
        if accounts.iter().any(String::is_empty) {
            return Err(KeychainError::Unhandled(ERR_SEC_DECODE));
        }
        Ok(accounts.into_iter().collect::<BTreeSet<_>>().into_iter().collect())
    }
}
