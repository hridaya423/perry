//! `IntegrationConnections.swift`: what the integrations settings page does with a provider, plus
//! the row's progress state (`IntegrationOperationState`, `IntegrationRow.swift:4-51`).

use std::collections::BTreeSet;
use std::sync::Arc;

use super::catalog::{RemoteIntegrationDefinition, RemoteIntegrationPermissionStore, RemoteIntegrationQuickAction};
use super::client::{RemoteIntegrationClient, RemoteIntegrationError};
use super::oauth::{DeviceCodePromptHandler, OAuthCoordinator, SignInCompletion};
use super::oauth_credentials::{IntegrationError, OAuthConfiguration, OAuthError};
use super::sign_in::{BundledOAuthClients, OAuthClientCredentials};

pub type Completion<T> = Box<dyn FnOnce(Result<T, IntegrationError>) + Send>;

#[derive(Clone)]
pub struct IntegrationConnections {
    oauth: Arc<OAuthCoordinator>,
    client: Arc<RemoteIntegrationClient>,
    permissions: RemoteIntegrationPermissionStore,
    bundled: BundledOAuthClients,
}

impl IntegrationConnections {
    pub fn new(
        oauth: Arc<OAuthCoordinator>,
        client: Arc<RemoteIntegrationClient>,
        permissions: RemoteIntegrationPermissionStore,
        bundled: BundledOAuthClients,
    ) -> Self {
        Self { oauth, client, permissions, bundled }
    }

    pub async fn is_connected(&self, definition: &RemoteIntegrationDefinition) -> Result<bool, IntegrationError> {
        self.oauth.has_credential(definition).await
    }

    pub fn writes_enabled(&self, definition: &RemoteIntegrationDefinition) -> bool {
        self.permissions.writes_enabled(definition)
    }

    pub fn has_bundled_client(&self, definition: &RemoteIntegrationDefinition) -> bool {
        self.bundled.client(definition).is_some()
    }

    /// Signs in with the person's own client when they entered one, otherwise with the bundled one.
    pub fn connect(
        &self,
        definition: &RemoteIntegrationDefinition,
        client_id: &str,
        client_secret: Option<&str>,
        device_code_prompt: Option<DeviceCodePromptHandler>,
        completion: Completion<()>,
    ) {
        let own = perry_core::text::trim(client_id);
        let client = if own.is_empty() {
            self.bundled.client(definition)
        } else {
            Some(OAuthClientCredentials::new(own, client_secret))
        };
        self.authorize(
            definition,
            client,
            definition.scopes.clone(),
            device_code_prompt,
            Box::new(move |result| completion(result.map(|_| ()))),
        );
    }

    pub fn cancel(&self) {
        self.oauth.cancel_authorization();
    }

    /// Turns writes on or off. Turning them on asks for the write scopes first unless the grant has them.
    pub fn set_writes(
        &self,
        enabled: bool,
        definition: &RemoteIntegrationDefinition,
        device_code_prompt: Option<DeviceCodePromptHandler>,
        completion: Completion<bool>,
    ) {
        if !enabled {
            self.permissions.set_writes_enabled(false, definition);
            completion(Ok(false));
            return;
        }
        let this = self.clone();
        let definition = definition.clone();
        tokio::spawn(async move {
            let stored = match this.oauth.stored_credential(&definition).await {
                Ok(stored) => stored,
                Err(error) => return completion(Err(error)),
            };
            let granted = stored.as_ref().map(|stored| stored.granted_scopes.clone()).unwrap_or_default();
            let missing: BTreeSet<&String> =
                definition.write_scopes.iter().filter(|scope| !granted.contains(*scope)).collect();
            if missing.is_empty() {
                this.permissions.set_writes_enabled(true, &definition);
                return completion(Ok(true));
            }
            let client = stored
                .filter(|stored| !stored.client_id.is_empty())
                .map(|stored| OAuthClientCredentials {
                    client_id: stored.client_id,
                    client_secret: stored.client_secret,
                })
                .or_else(|| this.bundled.client(&definition));
            let scopes = definition.scopes.iter().chain(&definition.write_scopes).cloned().collect();
            let permissions = this.permissions.clone();
            let enabled_definition = definition.clone();
            this.authorize(
                &definition,
                client,
                scopes,
                device_code_prompt,
                Box::new(move |result| match result {
                    Ok(_) => {
                        permissions.set_writes_enabled(true, &enabled_definition);
                        completion(Ok(true));
                    }
                    Err(error) => completion(Err(error)),
                }),
            );
        });
    }

    /// Revokes and forgets the grant, and turns writes off. `Ok(true)` when the provider confirmed the revocation.
    pub async fn disconnect(&self, definition: &RemoteIntegrationDefinition) -> Result<bool, IntegrationError> {
        let revoked = self.oauth.disconnect(definition).await?;
        self.permissions.set_writes_enabled(false, definition);
        Ok(revoked)
    }

    fn authorize(
        &self,
        definition: &RemoteIntegrationDefinition,
        client: Option<OAuthClientCredentials>,
        scopes: Vec<String>,
        device_code_prompt: Option<DeviceCodePromptHandler>,
        completion: SignInCompletion,
    ) {
        let Some(client) = client else {
            return completion(Err(OAuthError::InvalidClient.into()));
        };
        self.oauth.authorize(
            definition.clone(),
            OAuthConfiguration::new(client.client_id, scopes).secret(client.client_secret),
            device_code_prompt,
            completion,
        );
    }

    pub async fn test(&self, definition: &RemoteIntegrationDefinition) -> Result<String, IntegrationError> {
        self.client.test_connection(definition).await
    }

    pub async fn preview(
        &self,
        definition: &RemoteIntegrationDefinition,
        action: &RemoteIntegrationQuickAction,
    ) -> Result<String, IntegrationError> {
        self.client.preview(definition, action).await
    }
}

/// `IntegrationOperationState`: what an integration row shows while it works and after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntegrationOperationState {
    Idle,
    Working(String),
    Succeeded(String),
    Failed(String),
    NeedsReconnect,
}

impl IntegrationOperationState {
    pub fn resulting(error: &IntegrationError) -> Self {
        match error {
            error if error.is_cancelled() => Self::Idle,
            IntegrationError::OAuth(OAuthError::RefreshFailed(_))
            | IntegrationError::Remote(RemoteIntegrationError::AuthenticationRequired) => Self::NeedsReconnect,
            error => Self::Failed(error.to_string()),
        }
    }

    pub fn message(&self) -> Option<&str> {
        match self {
            Self::Idle | Self::NeedsReconnect => None,
            Self::Working(message) | Self::Succeeded(message) | Self::Failed(message) => Some(message),
        }
    }

    pub fn is_working(&self) -> bool {
        matches!(self, Self::Working(_))
    }

    pub fn accessibility_label(&self) -> Option<String> {
        match self {
            Self::Idle => None,
            Self::Working(message) => Some(format!("In progress: {message}")),
            Self::Succeeded(message) => Some(format!("Succeeded: {message}")),
            Self::Failed(message) => Some(format!("Failed: {message}")),
            Self::NeedsReconnect => Some("Sign-in expired. Reconnect to keep using it.".into()),
        }
    }
}
