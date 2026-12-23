//! `OAuthCredentials.swift`: OAuth configuration, tokens as they are stored, the credential store
//! and the errors integrations report. Tokens live only in the system secret store.

use std::collections::BTreeSet;
use std::fmt;

use perry_brain::error::BrainError;
use perry_core::date::Date;
use perry_core::keychain_store::{KeychainError, KeychainStore};
use perry_core::network_endpoint_policy::NetworkEndpointError;
use serde::{Deserialize, Serialize};
use url::Url;

use super::catalog::RemoteIntegrationDefinition;
use super::client::RemoteIntegrationError;

pub const DEFAULT_REDIRECT_URI: &str = "dev.perry.perry:/oauth/callback";

/// The secret-store service the Mac app keeps integration sign-ins under.
pub const INTEGRATIONS_SERVICE: &str = "dev.perry.integrations";

#[derive(Debug, Clone, PartialEq)]
pub struct OAuthConfiguration {
    pub client_id: String,
    pub client_secret: Option<String>,
    pub redirect_uri: Url,
    pub scopes: Vec<String>,
}

impl OAuthConfiguration {
    pub fn new(client_id: impl Into<String>, scopes: Vec<String>) -> Self {
        Self { client_id: client_id.into(), client_secret: None, redirect_uri: default_redirect_uri(), scopes }
    }

    pub fn secret(mut self, client_secret: Option<String>) -> Self {
        self.client_secret = client_secret;
        self
    }
}

pub fn default_redirect_uri() -> Url {
    Url::parse(DEFAULT_REDIRECT_URI).expect("the registered redirect URI parses")
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct OAuthToken {
    #[serde(rename = "accessToken")]
    pub access_token: String,
    #[serde(rename = "refreshToken", default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(rename = "tokenType")]
    pub token_type: String,
    #[serde(rename = "expiresAt", default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Date>,
    #[serde(default)]
    pub scopes: BTreeSet<String>,
}

impl fmt::Debug for OAuthToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthToken")
            .field("access_token", &"[redacted]")
            .field("refresh_token", &self.refresh_token.as_ref().map(|_| "[redacted]"))
            .field("token_type", &self.token_type)
            .field("expires_at", &self.expires_at)
            .field("scopes", &self.scopes)
            .finish()
    }
}

impl OAuthToken {
    pub fn new(access_token: impl Into<String>) -> Self {
        Self {
            access_token: access_token.into(),
            refresh_token: None,
            token_type: "Bearer".into(),
            expires_at: None,
            scopes: BTreeSet::new(),
        }
    }

    pub fn refresh_token(mut self, refresh_token: impl Into<String>) -> Self {
        self.refresh_token = Some(refresh_token.into());
        self
    }

    pub fn token_type(mut self, token_type: impl Into<String>) -> Self {
        self.token_type = token_type.into();
        self
    }

    pub fn expires_at(mut self, expires_at: Date) -> Self {
        self.expires_at = Some(expires_at);
        self
    }

    pub fn scopes<I: IntoIterator<Item = S>, S: Into<String>>(mut self, scopes: I) -> Self {
        self.scopes = scopes.into_iter().map(Into::into).collect();
        self
    }

    pub fn is_expired(&self) -> bool {
        self.expires_at.is_some_and(|expires_at| expires_at.seconds_since(Date::now()) <= 0.0)
    }

    pub fn needs_refresh(&self) -> bool {
        self.expires_at.is_some_and(|expires_at| expires_at.seconds_since(Date::now().adding(60.0)) <= 0.0)
    }
}

#[derive(Clone, PartialEq, Serialize)]
pub struct StoredOAuthCredential {
    pub token: OAuthToken,
    #[serde(rename = "clientID")]
    pub client_id: String,
    #[serde(rename = "clientSecret", skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(rename = "grantedScopes")]
    pub granted_scopes: BTreeSet<String>,
}

impl fmt::Debug for StoredOAuthCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredOAuthCredential")
            .field("token", &self.token)
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "[redacted]"))
            .field("granted_scopes", &self.granted_scopes)
            .finish()
    }
}

impl StoredOAuthCredential {
    pub fn new(
        token: OAuthToken,
        client_id: impl Into<String>,
        client_secret: Option<String>,
        granted_scopes: Option<BTreeSet<String>>,
    ) -> Self {
        let granted_scopes = granted_scopes.unwrap_or_else(|| token.scopes.clone());
        Self { token, client_id: client_id.into(), client_secret, granted_scopes }
    }
}

#[derive(Deserialize)]
struct StoredOAuthCredentialFields {
    token: OAuthToken,
    #[serde(rename = "clientID")]
    client_id: String,
    #[serde(rename = "clientSecret", default)]
    client_secret: Option<String>,
    #[serde(rename = "grantedScopes", default)]
    granted_scopes: Option<BTreeSet<String>>,
}

impl<'de> Deserialize<'de> for StoredOAuthCredential {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fields = StoredOAuthCredentialFields::deserialize(deserializer)?;
        Ok(Self::new(fields.token, fields.client_id, fields.client_secret, fields.granted_scopes))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthCredentialStoreError {
    KeychainUnavailable(String),
    MalformedCredential(String),
}

impl fmt::Display for OAuthCredentialStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::KeychainUnavailable(account) => {
                write!(
                    f,
                    "I couldn’t read the saved sign-in for {account}. Check {} access and try again.",
                    perry_core::machine::CREDENTIAL_STORE
                )
            }
            Self::MalformedCredential(account) => {
                write!(f, "The saved credential for {account} is damaged. Disconnect and reconnect this integration.")
            }
        }
    }
}

/// `OAuthCredentialStore`: one JSON credential per integration in the secret store. Every
/// secret-store call runs on a blocking thread, never on the caller's (the Swift actor's hop).
#[derive(Clone)]
pub struct OAuthCredentialStore {
    keychain: KeychainStore,
}

impl OAuthCredentialStore {
    pub fn new(keychain: KeychainStore) -> Self {
        Self { keychain }
    }

    async fn off_thread<T: Send + 'static>(
        &self,
        work: impl FnOnce(KeychainStore) -> Result<T, KeychainError> + Send + 'static,
    ) -> Result<T, KeychainError> {
        let keychain = self.keychain.clone();
        tokio::task::spawn_blocking(move || work(keychain)).await.expect("the secret store call returned")
    }

    pub async fn load(
        &self,
        definition: &RemoteIntegrationDefinition,
    ) -> Result<Option<StoredOAuthCredential>, IntegrationError> {
        let account = definition.credential_account();
        let read_account = account.clone();
        let encoded = self
            .off_thread(move |keychain| keychain.read_checked(&read_account))
            .await
            .map_err(|_| OAuthCredentialStoreError::KeychainUnavailable(account.clone()))?;
        let Some(encoded) = encoded else { return Ok(None) };
        if let Ok(credential) = serde_json::from_str::<StoredOAuthCredential>(&encoded) {
            return Ok(Some(credential));
        }
        if let Ok(token) = serde_json::from_str::<OAuthToken>(&encoded) {
            return Ok(Some(StoredOAuthCredential::new(token, "", None, None)));
        }
        Err(OAuthCredentialStoreError::MalformedCredential(account).into())
    }

    pub async fn save(
        &self,
        credential: &StoredOAuthCredential,
        definition: &RemoteIntegrationDefinition,
    ) -> Result<(), IntegrationError> {
        let encoded = perry_core::json::encode(credential, perry_core::json::Format::COMPACT)
            .expect("a credential always encodes");
        let encoded = String::from_utf8(encoded).expect("JSON is UTF-8");
        let account = definition.credential_account();
        Ok(self.off_thread(move |keychain| keychain.save(&encoded, &account)).await?)
    }

    pub async fn delete(&self, definition: &RemoteIntegrationDefinition) -> Result<(), IntegrationError> {
        let account = definition.credential_account();
        let delete_account = account.clone();
        self.off_thread(move |keychain| keychain.delete_checked(&delete_account))
            .await
            .map_err(|_| OAuthCredentialStoreError::KeychainUnavailable(account).into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthError {
    InvalidClient,
    InvalidClientSecret,
    Cancelled,
    InvalidCallback,
    CallbackMissingCode,
    ProviderReturned(String),
    StateMismatch,
    TokenExchangeFailed(u16),
    TokenResponseInvalid,
    RefreshFailed(u16),
    DeviceCodeExpired,
}

impl fmt::Display for OAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidClient => f.write_str("OAuth client ID is missing."),
            Self::InvalidClientSecret => f.write_str("This provider requires an OAuth client secret."),
            Self::Cancelled => f.write_str("OAuth authorization was cancelled."),
            Self::InvalidCallback => f.write_str("OAuth returned to an unexpected callback URL."),
            Self::CallbackMissingCode => f.write_str("OAuth callback did not include an authorization code."),
            Self::ProviderReturned(message) => f.write_str(message),
            Self::StateMismatch => f.write_str("OAuth state did not match the request."),
            Self::TokenExchangeFailed(status) => {
                write!(f, "Sign-in didn’t finish (error {status}). Try connecting again.")
            }
            Self::TokenResponseInvalid => f.write_str("OAuth token response was invalid."),
            Self::RefreshFailed(status) => write!(f, "Your sign-in expired (error {status}). Connect the app again."),
            Self::DeviceCodeExpired => {
                f.write_str("The sign-in code expired before it was approved. Try connecting again.")
            }
        }
    }
}

/// Every error an integration operation reports. `Display` is Swift's `localizedDescription`.
#[derive(Debug, Clone)]
pub enum IntegrationError {
    OAuth(OAuthError),
    CredentialStore(OAuthCredentialStoreError),
    Remote(RemoteIntegrationError),
    Endpoint(NetworkEndpointError),
    Keychain(KeychainError),
    Brain(BrainError),
}

impl IntegrationError {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::OAuth(OAuthError::Cancelled) | Self::Brain(BrainError::Cancelled))
    }
}

impl fmt::Display for IntegrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OAuth(error) => error.fmt(f),
            Self::CredentialStore(error) => error.fmt(f),
            Self::Remote(error) => error.fmt(f),
            Self::Endpoint(error) => error.fmt(f),
            Self::Keychain(error) => error.fmt(f),
            Self::Brain(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for IntegrationError {}

impl From<OAuthError> for IntegrationError {
    fn from(error: OAuthError) -> Self {
        Self::OAuth(error)
    }
}

impl From<OAuthCredentialStoreError> for IntegrationError {
    fn from(error: OAuthCredentialStoreError) -> Self {
        Self::CredentialStore(error)
    }
}

impl From<RemoteIntegrationError> for IntegrationError {
    fn from(error: RemoteIntegrationError) -> Self {
        Self::Remote(error)
    }
}

impl From<NetworkEndpointError> for IntegrationError {
    fn from(error: NetworkEndpointError) -> Self {
        Self::Endpoint(error)
    }
}

impl From<KeychainError> for IntegrationError {
    fn from(error: KeychainError) -> Self {
        Self::Keychain(error)
    }
}

impl From<BrainError> for IntegrationError {
    fn from(error: BrainError) -> Self {
        match error {
            BrainError::Cancelled => Self::OAuth(OAuthError::Cancelled),
            other => Self::Brain(other),
        }
    }
}
