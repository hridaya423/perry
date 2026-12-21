use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use url::Url;

use super::connector::McpHttpPerforming;
use super::oauth_session::token_endpoint_request;
use crate::error::BrainError;
use crate::http::{HttpRequest, ReqwestLineStreaming, urls};
use crate::json_value::{JsonLookup, JsonValue};
use crate::oauth::{form_encode, pkce};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct McpAuthChallenge {
    pub resource_metadata: Option<Url>,
    pub scope: Option<String>,
}

impl McpAuthChallenge {
    pub fn new(resource_metadata: Option<Url>, scope: Option<String>) -> Self {
        Self { resource_metadata, scope }
    }

    /// Reads `resource_metadata` and `scope` from a `WWW-Authenticate` Bearer challenge.
    pub fn parse(header: Option<&str>) -> Self {
        static FIELD: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r#"([A-Za-z_][A-Za-z0-9_-]*)\s*=\s*(?:"((?:[^"\\]|\\.)*)"|([^\s,"]+))"#)
                .expect("valid pattern")
        });
        let Some(header) = header else { return Self::default() };
        let Some(start) = header.to_ascii_lowercase().find("bearer") else { return Self::default() };
        let mut fields = std::collections::HashMap::new();
        for captures in FIELD.captures_iter(&header[start + "bearer".len()..]) {
            let value = captures.get(2).or_else(|| captures.get(3)).map(|m| m.as_str()).unwrap_or("");
            fields.insert(captures[1].to_lowercase(), value.to_owned());
        }
        Self {
            resource_metadata: fields.get("resource_metadata").and_then(|raw| Url::parse(raw).ok()),
            scope: fields.get("scope").cloned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpUnauthorized {
    pub challenge: McpAuthChallenge,
}

impl McpUnauthorized {
    pub fn new(challenge: McpAuthChallenge) -> Self {
        Self { challenge }
    }
}

impl std::fmt::Display for McpUnauthorized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The server needs you to sign in.")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpAuthError {
    DiscoveryFailed,
    PkceUnsupported,
    NoClientRegistration,
    RegistrationFailed,
    StateMismatch,
    IssuerMismatch,
    Denied,
    TokenExchangeFailed,
    SignInRequired,
    CredentialNotSaved,
    BrowserUnavailable,
    TimedOut,
}

impl McpAuthError {
    pub const ALL: [McpAuthError; 12] = [
        Self::DiscoveryFailed,
        Self::PkceUnsupported,
        Self::NoClientRegistration,
        Self::RegistrationFailed,
        Self::StateMismatch,
        Self::IssuerMismatch,
        Self::Denied,
        Self::TokenExchangeFailed,
        Self::SignInRequired,
        Self::CredentialNotSaved,
        Self::BrowserUnavailable,
        Self::TimedOut,
    ];

    pub fn error_description(self) -> &'static str {
        match self {
            Self::DiscoveryFailed => "I couldn’t find how to sign in to this server.",
            Self::PkceUnsupported => "This server’s sign-in lacks a protection I require.",
            Self::NoClientRegistration => "This server doesn’t let me register myself, so I can’t sign in.",
            Self::RegistrationFailed => "The server refused to register me.",
            Self::StateMismatch | Self::IssuerMismatch => "The sign-in reply didn’t match my request, so I ignored it.",
            Self::Denied => "Sign-in was cancelled.",
            Self::TokenExchangeFailed => "The server didn’t accept the sign-in.",
            Self::SignInRequired => "Sign in again to keep using this server.",
            Self::CredentialNotSaved if cfg!(target_os = "macos") => {
                "I couldn’t save the refreshed sign-in to your Keychain. Reconnect this server to keep it."
            }
            Self::CredentialNotSaved if cfg!(windows) => {
                "I couldn’t save the refreshed sign-in to your Credential Manager. Reconnect this server to keep it."
            }
            Self::CredentialNotSaved => {
                "I couldn’t save the refreshed sign-in to your keyring. Reconnect this server to keep it."
            }
            Self::BrowserUnavailable => "I couldn’t open your browser.",
            Self::TimedOut => "Sign-in timed out.",
        }
    }
}

impl std::fmt::Display for McpAuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.error_description())
    }
}

/// Builds the authorization URL once the user agent knows its redirect URI.
pub type AuthorizationUrlMaker = Box<dyn FnOnce(Url) -> BoxFuture<'static, Result<Url, BrainError>> + Send>;

#[async_trait]
pub trait McpAuthorizationUserAgent: Send + Sync {
    async fn authorize(&self, make_authorization_url: AuthorizationUrlMaker) -> Result<Url, BrainError>;
}

/// `MCPOAuthCredential`, stored as Swift's synthesized `Codable` writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpOAuthCredential {
    #[serde(rename = "accessToken")]
    pub access_token: String,
    #[serde(rename = "refreshToken", default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(rename = "expiresAt", default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<perry_core::Date>,
    #[serde(rename = "clientID")]
    pub client_id: String,
    pub issuer: String,
    #[serde(rename = "tokenEndpoint", with = "url_string")]
    pub token_endpoint: Url,
    pub resource: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

mod url_string {
    use serde::{Deserialize, Deserializer, Serializer};
    use url::Url;

    pub fn serialize<S: Serializer>(url: &Url, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(url.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Url, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Url::parse(&raw).map_err(serde::de::Error::custom)
    }
}

struct ProtectedResourceMetadata {
    resource: String,
    authorization_servers: Vec<String>,
    scopes_supported: Option<Vec<String>>,
}

struct AuthorizationServerMetadata {
    issuer: String,
    authorization_endpoint: Url,
    token_endpoint: Url,
    registration_endpoint: Option<Url>,
    scopes_supported: Option<Vec<String>>,
    code_challenge_methods_supported: Option<Vec<String>>,
    client_id_metadata_document_supported: Option<bool>,
    authorization_response_iss_parameter_supported: Option<bool>,
}

fn strings(value: Option<&JsonValue>) -> Result<Option<Vec<String>>, ()> {
    match value {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Array(items)) => {
            items.iter().map(|item| item.as_str().map(str::to_owned).ok_or(())).collect::<Result<_, _>>().map(Some)
        }
        Some(_) => Err(()),
    }
}

fn optional_flag(value: Option<&JsonValue>) -> Result<Option<bool>, ()> {
    match value {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Bool(flag)) => Ok(Some(*flag)),
        Some(_) => Err(()),
    }
}

fn url_field(value: Option<&JsonValue>) -> Option<Url> {
    value.str().and_then(|raw| Url::parse(raw).ok())
}

impl ProtectedResourceMetadata {
    fn decode(value: &JsonValue) -> Option<Self> {
        Some(Self {
            resource: value.at("resource").str()?.to_owned(),
            authorization_servers: strings(value.get("authorization_servers")).ok()??,
            scopes_supported: strings(value.get("scopes_supported")).ok()?,
        })
    }
}

impl AuthorizationServerMetadata {
    fn decode(value: &JsonValue) -> Option<Self> {
        let registration_endpoint = match value.get("registration_endpoint") {
            None | Some(JsonValue::Null) => None,
            Some(other) => Some(url_field(Some(other))?),
        };
        Some(Self {
            issuer: value.at("issuer").str()?.to_owned(),
            authorization_endpoint: url_field(value.get("authorization_endpoint"))?,
            token_endpoint: url_field(value.get("token_endpoint"))?,
            registration_endpoint,
            scopes_supported: strings(value.get("scopes_supported")).ok()?,
            code_challenge_methods_supported: strings(value.get("code_challenge_methods_supported")).ok()?,
            client_id_metadata_document_supported: optional_flag(value.get("client_id_metadata_document_supported"))
                .ok()?,
            authorization_response_iss_parameter_supported: optional_flag(
                value.get("authorization_response_iss_parameter_supported"),
            )
            .ok()?,
        })
    }

    fn endpoints(&self) -> Vec<&Url> {
        let mut endpoints = vec![&self.authorization_endpoint, &self.token_endpoint];
        endpoints.extend(self.registration_endpoint.as_ref());
        endpoints
    }
}

pub type Clock = Arc<dyn Fn() -> perry_core::Date + Send + Sync>;

/// `MCPAuthorizer`: OAuth 2.1 sign-in for a remote MCP server, as the MCP authorization spec lays out.
#[derive(Clone)]
pub struct McpAuthorizer {
    user_agent: Arc<dyn McpAuthorizationUserAgent>,
    performer: Arc<dyn McpHttpPerforming>,
    client_name: String,
    client_metadata_url: Option<Url>,
    now: Clock,
}

fn auth_error(error: McpAuthError) -> BrainError {
    BrainError::McpAuth(error)
}

impl McpAuthorizer {
    pub fn new(
        user_agent: Arc<dyn McpAuthorizationUserAgent>,
        performer: Arc<dyn McpHttpPerforming>,
        client_name: impl Into<String>,
        client_metadata_url: Option<Url>,
        now: Clock,
    ) -> Self {
        Self { user_agent, performer, client_name: client_name.into(), client_metadata_url, now }
    }

    pub fn with_defaults(user_agent: Arc<dyn McpAuthorizationUserAgent>) -> Self {
        Self::new(user_agent, Arc::new(ReqwestLineStreaming::shared()), "Perry", None, Arc::new(perry_core::Date::now))
    }

    pub async fn sign_in(
        &self,
        resource: &Url,
        challenge: &McpAuthChallenge,
    ) -> Result<McpOAuthCredential, BrainError> {
        let protected_resource = self.discover_protected_resource(resource, challenge).await?;
        let server = self.discover_authorization_server(&protected_resource).await?;
        if !server.code_challenge_methods_supported.as_ref().is_some_and(|methods| methods.iter().any(|m| m == "S256"))
        {
            return Err(auth_error(McpAuthError::PkceUnsupported));
        }
        let uses_metadata_document =
            self.client_metadata_url.is_some() && server.client_id_metadata_document_supported == Some(true);
        if !uses_metadata_document && server.registration_endpoint.is_none() {
            return Err(auth_error(McpAuthError::NoClientRegistration));
        }

        let verifier = pkce::random_token(32);
        let state = pkce::random_token(24);
        let scope = Self::scope(challenge, &protected_resource, &server);
        let registration: Arc<Mutex<Option<(String, Url)>>> = Arc::new(Mutex::new(None));

        let maker: AuthorizationUrlMaker = {
            let registration = registration.clone();
            let this = self.clone();
            let metadata_url = self.client_metadata_url.clone();
            let registration_endpoint = server.registration_endpoint.clone();
            let authorization_endpoint = server.authorization_endpoint.clone();
            let challenge = pkce::challenge(&verifier);
            let state = state.clone();
            let resource = protected_resource.resource.clone();
            let scope = scope.clone();
            Box::new(move |redirect_uri: Url| {
                Box::pin(async move {
                    let client_id = match (uses_metadata_document, metadata_url, registration_endpoint) {
                        (true, Some(metadata), _) => metadata.as_str().to_owned(),
                        (_, _, Some(endpoint)) => this.register(&endpoint, &redirect_uri).await?,
                        _ => return Err(auth_error(McpAuthError::NoClientRegistration)),
                    };
                    *registration.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
                        Some((client_id.clone(), redirect_uri.clone()));
                    let mut items: Vec<(&str, &str)> = vec![
                        ("response_type", "code"),
                        ("client_id", &client_id),
                        ("redirect_uri", redirect_uri.as_str()),
                        ("code_challenge", &challenge),
                        ("code_challenge_method", "S256"),
                        ("state", &state),
                        ("resource", &resource),
                    ];
                    if let Some(scope) = &scope {
                        items.push(("scope", scope));
                    }
                    let mut url = authorization_endpoint;
                    let query = [url.query().map(str::to_owned), Some(form_encode(&items))]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join("&");
                    url.set_query(Some(&query));
                    Ok(url)
                })
            })
        };
        let callback = self.user_agent.authorize(maker).await?;

        let Some((client_id, redirect_uri)) =
            registration.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
        else {
            return Err(auth_error(McpAuthError::BrowserUnavailable));
        };
        let code = Self::authorization_code(
            &callback,
            &state,
            &server.issuer,
            server.authorization_response_iss_parameter_supported == Some(true),
        )?;
        let grant = token_endpoint_request(
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", redirect_uri.as_str()),
                ("code_verifier", &verifier),
                ("resource", &protected_resource.resource),
            ],
            &client_id,
            &server.token_endpoint,
            McpAuthError::TokenExchangeFailed,
            self.performer.as_ref(),
            (self.now)(),
        )
        .await?;
        Ok(McpOAuthCredential {
            access_token: grant.access_token,
            refresh_token: grant.refresh_token,
            expires_at: grant.expires_at,
            client_id,
            issuer: server.issuer,
            token_endpoint: server.token_endpoint,
            resource: protected_resource.resource,
            scope: grant.scope.or(scope),
        })
    }

    async fn discover_protected_resource(
        &self,
        resource: &Url,
        challenge: &McpAuthChallenge,
    ) -> Result<ProtectedResourceMetadata, BrainError> {
        for url in Self::protected_resource_urls(resource, challenge) {
            if let Some(metadata) = self.get(&url).await.as_ref().and_then(ProtectedResourceMetadata::decode)
                && let Ok(claimed) = Url::parse(&metadata.resource)
                && let Some(claimed_key) = Self::canonical(&claimed)
                && Some(claimed_key) == Self::canonical(resource)
            {
                return Ok(metadata);
            }
        }
        Err(auth_error(McpAuthError::DiscoveryFailed))
    }

    async fn discover_authorization_server(
        &self,
        resource: &ProtectedResourceMetadata,
    ) -> Result<AuthorizationServerMetadata, BrainError> {
        for identifier in &resource.authorization_servers {
            let Ok(issuer) = Url::parse(identifier) else { continue };
            if issuer.host_str().is_none_or(str::is_empty) || issuer.query().is_some() || issuer.fragment().is_some() {
                continue;
            }
            for url in Self::metadata_urls(&issuer) {
                if let Some(metadata) = self.get(&url).await.as_ref().and_then(AuthorizationServerMetadata::decode)
                    && metadata.issuer == *identifier
                    && metadata
                        .endpoints()
                        .iter()
                        .all(|endpoint| perry_core::network_endpoint_policy::require_safe(endpoint.as_str()).is_ok())
                {
                    return Ok(metadata);
                }
            }
        }
        Err(auth_error(McpAuthError::DiscoveryFailed))
    }

    async fn get(&self, url: &Url) -> Option<JsonValue> {
        perry_core::network_endpoint_policy::require_safe(url.as_str()).ok()?;
        let mut request = HttpRequest::new(url.clone());
        request.set_header("Accept", "application/json");
        request.timeout = Duration::from_secs(20);
        let (response, data) = self.performer.data(request).await.ok()?;
        if response.status != 200 {
            return None;
        }
        JsonValue::parse(&data).ok()
    }

    async fn register(&self, endpoint: &Url, redirect_uri: &Url) -> Result<String, BrainError> {
        let mut request = HttpRequest::new(endpoint.clone());
        request.method = "POST".into();
        request.set_header("Content-Type", "application/json");
        request.set_header("Accept", "application/json");
        request.timeout = Duration::from_secs(20);
        request.body = Some(
            JsonValue::object([
                ("client_name", JsonValue::string(&self.client_name)),
                ("redirect_uris", JsonValue::Array(vec![JsonValue::string(redirect_uri.as_str())])),
                (
                    "grant_types",
                    JsonValue::Array(vec![JsonValue::string("authorization_code"), JsonValue::string("refresh_token")]),
                ),
                ("response_types", JsonValue::Array(vec![JsonValue::string("code")])),
                ("token_endpoint_auth_method", JsonValue::string("none")),
                ("application_type", JsonValue::string("native")),
            ])
            .data(),
        );
        let (response, data) = self.performer.data(request).await?;
        let reply = JsonValue::parse(&data).ok();
        let client_id = reply.as_ref().and_then(|reply| reply.at("client_id").str()).filter(|id| !id.is_empty());
        let method_ok =
            reply.as_ref().and_then(|reply| reply.at("token_endpoint_auth_method").str()).unwrap_or("none") == "none";
        match client_id {
            Some(client_id) if (200..300).contains(&response.status) && method_ok => Ok(client_id.to_owned()),
            _ => Err(auth_error(McpAuthError::RegistrationFailed)),
        }
    }

    fn scope(
        challenge: &McpAuthChallenge,
        resource: &ProtectedResourceMetadata,
        server: &AuthorizationServerMetadata,
    ) -> Option<String> {
        let joined =
            challenge.scope.clone().or_else(|| resource.scopes_supported.as_ref().map(|scopes| scopes.join(" ")));
        let mut scopes: Vec<String> = joined
            .map(|text| text.split(' ').filter(|part| !part.is_empty()).map(str::to_owned).collect())
            .unwrap_or_default();
        if !scopes.is_empty()
            && !scopes.iter().any(|scope| scope == "offline_access")
            && server
                .scopes_supported
                .as_ref()
                .is_some_and(|supported| supported.iter().any(|scope| scope == "offline_access"))
        {
            scopes.push("offline_access".into());
        }
        (!scopes.is_empty()).then(|| scopes.join(" "))
    }

    fn authorization_code(
        callback: &Url,
        state: &str,
        issuer: &str,
        issuer_required: bool,
    ) -> Result<String, BrainError> {
        let items = urls::query_items(callback);
        let value = |name: &str| items.iter().find(|(key, _)| key == name).and_then(|(_, value)| value.clone());
        if value("state").as_deref() != Some(state) {
            return Err(auth_error(McpAuthError::StateMismatch));
        }
        match value("iss") {
            Some(reported) if reported != issuer => return Err(auth_error(McpAuthError::IssuerMismatch)),
            None if issuer_required => return Err(auth_error(McpAuthError::IssuerMismatch)),
            _ => {}
        }
        if value("error").is_some() {
            return Err(auth_error(McpAuthError::Denied));
        }
        value("code").filter(|code| !code.is_empty()).ok_or_else(|| auth_error(McpAuthError::TokenExchangeFailed))
    }

    fn trimmed_path(url: &Url) -> String {
        urls::path(url).trim_end_matches('/').to_owned()
    }

    fn protected_resource_urls(resource: &Url, challenge: &McpAuthChallenge) -> Vec<Url> {
        let mut urls: Vec<Url> = challenge.resource_metadata.iter().cloned().collect();
        let Some(origin) = Self::origin(resource) else { return urls };
        let path = Self::trimmed_path(resource);
        let well_known = format!("{origin}/.well-known/oauth-protected-resource");
        let candidates =
            if path.is_empty() { vec![well_known] } else { vec![format!("{well_known}{path}"), well_known] };
        urls.extend(candidates.iter().filter_map(|raw| Url::parse(raw).ok()));
        urls
    }

    fn metadata_urls(issuer: &Url) -> Vec<Url> {
        let Some(origin) = Self::origin(issuer) else { return Vec::new() };
        let path = Self::trimmed_path(issuer);
        let candidates = if path.is_empty() {
            vec![
                format!("{origin}/.well-known/oauth-authorization-server"),
                format!("{origin}/.well-known/openid-configuration"),
            ]
        } else {
            vec![
                format!("{origin}/.well-known/oauth-authorization-server{path}"),
                format!("{origin}/.well-known/openid-configuration{path}"),
                format!("{origin}{path}/.well-known/openid-configuration"),
            ]
        };
        candidates.iter().filter_map(|raw| Url::parse(raw).ok()).collect()
    }

    fn origin(url: &Url) -> Option<String> {
        let host = url.host_str()?.to_lowercase();
        Some(format!(
            "{}://{host}{}",
            url.scheme().to_lowercase(),
            url.port().map(|port| format!(":{port}")).unwrap_or_default()
        ))
    }

    fn canonical(url: &Url) -> Option<String> {
        if url.query().is_some() || url.fragment().is_some() {
            return None;
        }
        Some(Self::origin(url)? + &Self::trimmed_path(url))
    }
}
