//! `RemoteIntegrationClient.swift`: reads and approved writes against a provider's API, with the
//! signed-in user's token.

use std::collections::BTreeSet;
use std::fmt;

use perry_brain::http::{HttpRequest, HttpResponse};
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_core::date::Date;
use perry_core::keychain_store::KeychainStore;
use perry_core::network_endpoint_policy::require_safe;
use url::Url;

use super::catalog::{
    RelativeReference, RemoteIntegrationDefinition, RemoteIntegrationPermissionStore, RemoteIntegrationQuickAction,
};
use super::oauth::{HttpTransport, OAuthEndpointBuilder, url_session_transport};
use super::oauth_credentials::{IntegrationError, OAuthCredentialStore, OAuthError, StoredOAuthCredential};
use super::writes::{RemoteIntegrationApproval, RemoteIntegrationWriteRequest};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteIntegrationError {
    MissingIntegration,
    AuthenticationRequired,
    MalformedRequest,
    CapabilityDenied,
    ScopeDenied,
    WritesDisabled,
    ProviderReturned(String),
}

impl fmt::Display for RemoteIntegrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingIntegration => "That remote integration is not available.",
            Self::AuthenticationRequired => "Connect this remote integration again before asking Perry to use it.",
            Self::MalformedRequest => "The remote integration request was incomplete.",
            Self::CapabilityDenied => {
                "Perry blocked that remote operation because it is outside the integration's approved capability."
            }
            Self::ScopeDenied => "Perry blocked that remote write because the OAuth grant lacks its required scope.",
            Self::WritesDisabled => {
                "Remote writes are disabled for this integration. Enable them in Settings before approving a write."
            }
            Self::ProviderReturned(message) => message,
        })
    }
}

const REDACTED_KEY_PARTS: [&str; 5] = ["token", "secret", "password", "authorization", "cookie"];

pub struct RemoteIntegrationClient {
    credential_store: OAuthCredentialStore,
    transport: HttpTransport,
    permission_store: RemoteIntegrationPermissionStore,
}

impl RemoteIntegrationClient {
    pub fn new(
        keychain: KeychainStore,
        transport: Option<HttpTransport>,
        permission_store: RemoteIntegrationPermissionStore,
    ) -> Self {
        Self {
            credential_store: OAuthCredentialStore::new(keychain),
            transport: transport.unwrap_or_else(url_session_transport),
            permission_store,
        }
    }

    pub async fn test_connection(&self, definition: &RemoteIntegrationDefinition) -> Result<String, IntegrationError> {
        let data = self.read(definition, &definition.connection_test).await?;
        Ok(Self::connection_summary(definition, &data))
    }

    pub async fn preview(
        &self,
        definition: &RemoteIntegrationDefinition,
        action: &RemoteIntegrationQuickAction,
    ) -> Result<String, IntegrationError> {
        let data = self.read(definition, action).await?;
        Ok(Self::summarized_response(definition, &data))
    }

    /// Sends an approved write. Every check runs before anything reaches the provider.
    pub async fn request(
        &self,
        definition: &RemoteIntegrationDefinition,
        write: &RemoteIntegrationWriteRequest,
        approval: Option<&RemoteIntegrationApproval>,
    ) -> Result<Vec<u8>, IntegrationError> {
        definition.require_safe_endpoints()?;
        if !definition.allows_remote_write(write) {
            return Err(RemoteIntegrationError::CapabilityDenied.into());
        }
        make_url(&definition.base_url, &write.path())?;
        if !self.permission_store.writes_enabled(definition) {
            return Err(RemoteIntegrationError::WritesDisabled.into());
        }
        let Some(stored) = self.credential_store.load(definition).await? else {
            return Err(RemoteIntegrationError::AuthenticationRequired.into());
        };
        if !write.required_scopes().is_subset(&stored.granted_scopes) {
            return Err(RemoteIntegrationError::ScopeDenied.into());
        }
        if !approval.is_some_and(|approval| approval.matches(None, definition, write)) {
            return Err(RemoteIntegrationError::CapabilityDenied.into());
        }
        let credential = self.valid_credential(definition).await?;
        if !write.required_scopes().is_subset(&credential.granted_scopes) {
            return Err(RemoteIntegrationError::ScopeDenied.into());
        }
        self.send(
            definition,
            &write.path(),
            write.method(),
            Some(write.body().to_vec()),
            credential,
            &write.required_scopes(),
            true,
        )
        .await
    }

    /// `summarizedResponse(for:data:)`: the reply as sorted, pretty JSON with secret-looking values redacted.
    pub fn summarized_response(definition: &RemoteIntegrationDefinition, data: &[u8]) -> String {
        let value = serde_json::from_slice::<serde_json::Value>(data).ok().map(redacted);
        let Some(value @ (serde_json::Value::Object(_) | serde_json::Value::Array(_))) = value else {
            return format!("Read {}.", definition.display_name());
        };
        let formatted = perry_core::json::encode_value(&value, perry_core::json::Format::PRETTY_SORTED);
        let mut text = String::from_utf8(formatted).expect("JSON is UTF-8");
        if text.chars().count() > 6_000 {
            text = text.chars().take(6_000).collect::<String>() + "\n…";
        }
        format!("Read {}:\n{text}", definition.display_name())
    }

    async fn read(
        &self,
        definition: &RemoteIntegrationDefinition,
        action: &RemoteIntegrationQuickAction,
    ) -> Result<Vec<u8>, IntegrationError> {
        definition.require_safe_endpoints()?;
        let path = action.resolved_path(Date::now());
        if !definition.allows_read(&path) {
            return Err(RemoteIntegrationError::CapabilityDenied.into());
        }
        let credential = self.valid_credential(definition).await?;
        self.send(definition, &path, &action.method, action.body_data(), credential, &BTreeSet::new(), false).await
    }

    async fn valid_credential(
        &self,
        definition: &RemoteIntegrationDefinition,
    ) -> Result<StoredOAuthCredential, IntegrationError> {
        let Some(credential) = self.credential_store.load(definition).await? else {
            return Err(RemoteIntegrationError::AuthenticationRequired.into());
        };
        if !credential.token.needs_refresh() {
            return Ok(credential);
        }
        self.refresh_credential(&credential, definition).await
    }

    async fn refresh_credential(
        &self,
        credential: &StoredOAuthCredential,
        definition: &RemoteIntegrationDefinition,
    ) -> Result<StoredOAuthCredential, IntegrationError> {
        definition.require_safe_endpoints()?;
        let Some(refresh_token) = credential.token.refresh_token.as_deref().filter(|token| !token.is_empty()) else {
            return Err(RemoteIntegrationError::AuthenticationRequired.into());
        };
        if credential.client_id.is_empty() {
            return Err(RemoteIntegrationError::AuthenticationRequired.into());
        }
        let request = OAuthEndpointBuilder::token_request(
            definition,
            &credential.client_id,
            credential.client_secret.as_deref(),
            &[("grant_type", "refresh_token"), ("refresh_token", refresh_token)],
        )?;
        let (data, response) = (self.transport)(request).await?;
        if !(200..300).contains(&response.status) {
            return Err(OAuthError::RefreshFailed(response.status).into());
        }
        let token = OAuthEndpointBuilder::token(&data, Some(refresh_token))?;
        let granted_scopes =
            if token.scopes.is_empty() { credential.granted_scopes.clone() } else { token.scopes.clone() };
        let refreshed = StoredOAuthCredential::new(
            token,
            credential.client_id.clone(),
            credential.client_secret.clone(),
            Some(granted_scopes),
        );
        self.credential_store.save(&refreshed, definition).await?;
        Ok(refreshed)
    }

    #[allow(clippy::too_many_arguments)]
    async fn send(
        &self,
        definition: &RemoteIntegrationDefinition,
        path: &str,
        method: &str,
        body: Option<Vec<u8>>,
        credential: StoredOAuthCredential,
        required_scopes: &BTreeSet<String>,
        is_write: bool,
    ) -> Result<Vec<u8>, IntegrationError> {
        let (mut data, mut response) =
            self.perform(definition, path, method, body.clone(), &credential, is_write).await?;
        if response.status == 401 && credential.token.refresh_token.as_deref().is_some_and(|token| !token.is_empty()) {
            let refreshed = self.refresh_credential(&credential, definition).await?;
            if !required_scopes.is_subset(&refreshed.granted_scopes) {
                return Err(RemoteIntegrationError::ScopeDenied.into());
            }
            (data, response) = self.perform(definition, path, method, body, &refreshed, is_write).await?;
        }
        if !(200..300).contains(&response.status) {
            return Err(RemoteIntegrationError::ProviderReturned(format!(
                "That app didn’t answer correctly (error {}). Try again.",
                response.status
            ))
            .into());
        }
        validate_provider_response(&data, definition)?;
        Ok(data)
    }

    async fn perform(
        &self,
        definition: &RemoteIntegrationDefinition,
        path: &str,
        method: &str,
        body: Option<Vec<u8>>,
        credential: &StoredOAuthCredential,
        is_write: bool,
    ) -> Result<(Vec<u8>, HttpResponse), IntegrationError> {
        let mut request = HttpRequest::new(make_url(&definition.base_url, path)?);
        request.method = method.into();
        request.set_header("Authorization", definition.authorization_header(&credential.token));
        request.set_header("Accept", "application/json");
        for (header, value) in &definition.default_headers {
            request.set_header(header, value.clone());
        }
        if body.is_some() {
            request.set_header("Content-Type", "application/json");
        }
        request.body = body;
        if is_write && !self.permission_store.writes_enabled(definition) {
            return Err(RemoteIntegrationError::WritesDisabled.into());
        }
        Ok((self.transport)(request).await?)
    }

    fn connection_summary(definition: &RemoteIntegrationDefinition, data: &[u8]) -> String {
        let reply = JsonValue::parse(data).ok();
        let label = definition.connection_label_paths.iter().find_map(|path| {
            path.split('.')
                .try_fold(reply.as_ref(), |value, key| Some(value?.get(key)))
                .flatten()
                .and_then(JsonValue::as_str)
                .filter(|label| !label.is_empty())
        });
        match label {
            Some(label) => format!("Connected to {} · {label}.", definition.display_name()),
            None => format!("Connected to {}.", definition.display_name()),
        }
    }
}

/// `makeURL(baseURL:path:)`: `path` below the provider's base URL, or `MalformedRequest`.
fn make_url(base_url: &Url, path: &str) -> Result<Url, IntegrationError> {
    require_safe(base_url.as_str())?;
    let normalized = perry_core::text::trim(path);
    let malformed = || IntegrationError::Remote(RemoteIntegrationError::MalformedRequest);
    if !normalized.starts_with('/')
        || normalized.contains("://")
        || normalized.contains("..")
        || normalized.contains('\\')
    {
        return Err(malformed());
    }
    let relative = RelativeReference::parse(normalized).ok_or_else(malformed)?;
    if !relative.is_path_only() || !relative.path.starts_with('/') {
        return Err(malformed());
    }
    let base_path = base_url.path().trim_matches('/');
    let relative_path = relative.path.trim_matches('/');
    let joined =
        [base_path, relative_path].iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join("/");
    let mut url = base_url.clone();
    url.set_path(&format!("/{}", path_encode(&joined)));
    url.set_query(relative.percent_encoded_query.as_deref());
    url.set_fragment(None);
    require_safe(url.as_str())?;
    Ok(url)
}

/// `URLComponents.path`'s setter: percent-encodes what `urlPathAllowed` excludes.
fn path_encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn validate_provider_response(data: &[u8], definition: &RemoteIntegrationDefinition) -> Result<(), IntegrationError> {
    let Ok(reply) = JsonValue::parse(data) else { return Ok(()) };
    let failure = if reply.get("ok").flag() == Some(false) {
        Some(reply.get("error").str().unwrap_or("unknown error").to_owned())
    } else {
        reply
            .get("errors")
            .arr()
            .and_then(|errors| errors.first())
            .and_then(|error| error.get("message"))
            .str()
            .map(str::to_owned)
    };
    match failure {
        Some(failure) => Err(RemoteIntegrationError::ProviderReturned(format!(
            "{} rejected the request: {failure}.",
            definition.display_name()
        ))
        .into()),
        None => Ok(()),
    }
}

fn redacted(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(key, value)| {
                    let lowered = key.to_lowercase();
                    let secret = REDACTED_KEY_PARTS.iter().any(|part| lowered.contains(part));
                    let value = if secret { serde_json::Value::String("[redacted]".into()) } else { redacted(value) };
                    (key, value)
                })
                .collect(),
        ),
        serde_json::Value::Array(items) => serde_json::Value::Array(items.into_iter().map(redacted).collect()),
        other => other,
    }
}
