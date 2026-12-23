//! `OAuthSignIn.swift`: how each provider redirects back, which OAuth clients ship with Perry, and
//! the custom-scheme sign-in through the system browser (in place of `ASWebAuthenticationSession`).

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_brain::mcp::authorization::{AuthorizationUrlMaker, McpAuthError, McpAuthorizationUserAgent};
use perry_platform::auth_session::{AuthCallback, AuthSession};
use perry_platform::service::ServiceError;
use url::Url;

use super::catalog::RemoteIntegrationDefinition;
use super::oauth_credentials::OAuthError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthRedirectKind {
    CustomScheme,
    Loopback,
    DeviceFlow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthRevocation {
    TokenForm { url: Url, sends_type_hint: bool },
    BearerHeader(Url),
    BasicJson(Url),
}

impl OAuthRevocation {
    pub fn url(&self) -> &Url {
        match self {
            Self::TokenForm { url, .. } | Self::BearerHeader(url) | Self::BasicJson(url) => url,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundledClientKeys {
    pub client_id_key: String,
    pub client_secret_key: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct OAuthClientCredentials {
    pub client_id: String,
    pub client_secret: Option<String>,
}

impl std::fmt::Debug for OAuthClientCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthClientCredentials")
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

impl OAuthClientCredentials {
    pub fn new(client_id: impl Into<String>, client_secret: Option<&str>) -> Self {
        Self { client_id: client_id.into(), client_secret: client_secret.map(str::to_owned) }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCodePrompt {
    pub user_code: String,
    pub verification_url: Url,
}

/// The build settings the Mac app's `Info.plist` maps to these keys, read when this crate is built.
const BUILD_SETTINGS: [(&str, Option<&str>); 8] = [
    ("PerryOAuthGitHubClientID", option_env!("PERRY_OAUTH_GITHUB_CLIENT_ID")),
    ("PerryOAuthGoogleClientID", option_env!("PERRY_OAUTH_GOOGLE_CLIENT_ID")),
    ("PerryOAuthGoogleClientSecret", option_env!("PERRY_OAUTH_GOOGLE_CLIENT_SECRET")),
    ("PerryOAuthLinearClientID", option_env!("PERRY_OAUTH_LINEAR_CLIENT_ID")),
    ("PerryOAuthMicrosoftClientID", option_env!("PERRY_OAUTH_MICROSOFT_CLIENT_ID")),
    ("PerryOAuthNotionClientID", option_env!("PERRY_OAUTH_NOTION_CLIENT_ID")),
    ("PerryOAuthNotionClientSecret", option_env!("PERRY_OAUTH_NOTION_CLIENT_SECRET")),
    ("PerryOAuthSlackClientID", option_env!("PERRY_OAUTH_SLACK_CLIENT_ID")),
];

/// `BundledOAuthClients`: the OAuth clients Perry ships, keyed as the Mac app's `Info.plist` keys them.
#[derive(Clone, Default)]
pub struct BundledOAuthClients {
    values: BTreeMap<String, String>,
}

impl BundledOAuthClients {
    pub fn new(info: Option<BTreeMap<String, String>>) -> Self {
        Self { values: info.unwrap_or_default() }
    }

    /// The clients this build carries (`BundledOAuthClients.main`).
    pub fn main() -> Self {
        Self::new(Some(Self::build_settings()))
    }

    pub fn build_settings() -> BTreeMap<String, String> {
        BUILD_SETTINGS
            .iter()
            .filter_map(|(key, value)| value.map(|value| ((*key).to_owned(), value.to_owned())))
            .collect()
    }

    pub fn client(&self, definition: &RemoteIntegrationDefinition) -> Option<OAuthClientCredentials> {
        let keys = definition.bundled_client_keys.as_ref()?;
        let client_id = self.value(&keys.client_id_key)?;
        Some(OAuthClientCredentials {
            client_id,
            client_secret: keys.client_secret_key.as_deref().and_then(|key| self.value(key)),
        })
    }

    fn value(&self, key: &str) -> Option<String> {
        let raw = perry_core::text::trim(self.values.get(key)?);
        (!raw.is_empty() && !raw.starts_with("$(")).then(|| raw.to_owned())
    }
}

/// What the Mac app configures on its `ASWebAuthenticationSession`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebAuthenticationSessionRequest {
    pub url: Url,
    pub callback: AuthCallback,
    pub prefers_ephemeral_web_browser_session: bool,
}

/// `WebAuthenticationSessionUserAgent`: sign-in in the person's own browser, returning through
/// Perry's registered URL scheme.
pub struct WebAuthenticationSessionUserAgent {
    redirect_uri: Url,
    session: Arc<dyn AuthSession>,
}

impl WebAuthenticationSessionUserAgent {
    pub fn new(redirect_uri: Url, session: Arc<dyn AuthSession>) -> Self {
        Self { redirect_uri, session }
    }

    pub fn make_session(&self, url: Url) -> WebAuthenticationSessionRequest {
        WebAuthenticationSessionRequest {
            url,
            callback: AuthCallback::Scheme(self.redirect_uri.scheme().to_owned()),
            prefers_ephemeral_web_browser_session: false,
        }
    }

    /// `normalized(_:)`: the person closing the window is a cancellation.
    pub fn normalized(error: ServiceError) -> BrainError {
        match error {
            ServiceError::Denied(_) => BrainError::Cancelled,
            ServiceError::NotAvailable(_) => BrainError::McpAuth(McpAuthError::BrowserUnavailable),
            ServiceError::Failed(message) => BrainError::Other(message),
        }
    }
}

#[async_trait]
impl McpAuthorizationUserAgent for WebAuthenticationSessionUserAgent {
    async fn authorize(&self, make_authorization_url: AuthorizationUrlMaker) -> Result<Url, BrainError> {
        let url = make_authorization_url(self.redirect_uri.clone()).await?;
        if cancel::is_cancelled() {
            return Err(BrainError::Cancelled);
        }
        let request = self.make_session(url);
        let callback = tokio::select! {
            callback = self.session.authorize(request.url.as_str(), request.callback) => callback,
            _ = cancel::cancelled() => return Err(BrainError::Cancelled),
        };
        let callback = callback.map_err(Self::normalized)?;
        Url::parse(&callback).map_err(|_| BrainError::other(OAuthError::InvalidCallback.to_string()))
    }
}
