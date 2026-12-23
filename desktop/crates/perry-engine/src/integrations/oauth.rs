//! `OAuthCoordinator.swift`: signs in to a remote integration, stores the grant, and revokes it on
//! disconnect.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use perry_brain::cancel::{self, TaskHandle};
use perry_brain::error::BrainError;
use perry_brain::http::{HttpDataLoading, HttpRequest, HttpResponse, ReqwestLineStreaming, urls};
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::mcp::authorization::{AuthorizationUrlMaker, McpAuthorizationUserAgent};
use perry_brain::mcp::loopback_user_agent::LoopbackMcpAuthorizationUserAgent;
use perry_brain::oauth::{OAuthClientAuth, OAuthGrant, OAuthGrantError, form_encode, pkce, token_request};
use perry_core::date::Date;
use perry_core::network_endpoint_policy::require_safe;
use perry_platform::auth_session::AuthSession;
use perry_platform::url_opener::UrlOpener;
use url::Url;

use super::catalog::RemoteIntegrationDefinition;
use super::oauth_credentials::{
    IntegrationError, OAuthConfiguration, OAuthCredentialStore, OAuthError, OAuthToken, StoredOAuthCredential,
};
use super::sign_in::{DeviceCodePrompt, OAuthRedirectKind, OAuthRevocation, WebAuthenticationSessionUserAgent};

/// `OAuthTransport`: one HTTP exchange.
pub type HttpTransport =
    Arc<dyn Fn(HttpRequest) -> BoxFuture<'static, Result<(Vec<u8>, HttpResponse), BrainError>> + Send + Sync>;
pub type SessionAgentMaker = Arc<dyn Fn(Url) -> Arc<dyn McpAuthorizationUserAgent> + Send + Sync>;
pub type UrlOpen = Arc<dyn Fn(&Url) -> bool + Send + Sync>;
pub type Sleep = Arc<dyn Fn(Duration) -> BoxFuture<'static, Result<(), BrainError>> + Send + Sync>;
pub type DeviceCodePromptHandler = Arc<dyn Fn(DeviceCodePrompt) + Send + Sync>;
pub type SignInCompletion = Box<dyn FnOnce(Result<OAuthToken, IntegrationError>) + Send>;

/// `URLSession.shared.data(for:)`.
pub fn url_session_transport() -> HttpTransport {
    let client = ReqwestLineStreaming::shared();
    Arc::new(move |request| {
        let client = client.clone();
        Box::pin(async move {
            let (response, data) = HttpDataLoading::data(&client, request).await?;
            Ok((data, response))
        })
    })
}

/// `CustomConnectors.browserUserAgent`: the system browser and a loopback listener on 127.0.0.1.
pub fn browser_user_agent(opener: Arc<dyn UrlOpener>) -> Arc<dyn McpAuthorizationUserAgent> {
    Arc::new(LoopbackMcpAuthorizationUserAgent::new(
        Arc::new(move |url: Url| {
            let opened = opener.open(url.as_str()).is_ok();
            Box::pin(async move { opened })
        }),
        Duration::from_secs(300),
    ))
}

async fn cancellable<T>(work: impl Future<Output = Result<T, BrainError>>) -> Result<T, BrainError> {
    tokio::select! {
        outcome = work => outcome,
        _ = cancel::cancelled() => Err(BrainError::Cancelled),
    }
}

pub struct OAuthCoordinator {
    credential_store: OAuthCredentialStore,
    make_session_agent: SessionAgentMaker,
    loopback_agent: Arc<dyn McpAuthorizationUserAgent>,
    open_url: UrlOpen,
    transport: HttpTransport,
    sleep: Sleep,
    sign_in_task: Mutex<Option<TaskHandle<()>>>,
}

impl OAuthCoordinator {
    /// The Mac defaults: custom-scheme sign-in through `auth_session`, loopback sign-in and device
    /// codes in the browser `opener` opens, and real HTTP.
    pub fn new(
        credential_store: OAuthCredentialStore,
        auth_session: Arc<dyn AuthSession>,
        opener: Arc<dyn UrlOpener>,
    ) -> Self {
        let open_opener = opener.clone();
        Self {
            credential_store,
            make_session_agent: Arc::new(move |redirect| {
                Arc::new(WebAuthenticationSessionUserAgent::new(redirect, auth_session.clone()))
            }),
            loopback_agent: browser_user_agent(opener),
            open_url: Arc::new(move |url| open_opener.open(url.as_str()).is_ok()),
            transport: url_session_transport(),
            sleep: Arc::new(|duration| Box::pin(cancel::sleep(duration))),
            sign_in_task: Mutex::new(None),
        }
    }

    pub fn with_session_agent(mut self, make: SessionAgentMaker) -> Self {
        self.make_session_agent = make;
        self
    }

    pub fn with_loopback_agent(mut self, agent: Arc<dyn McpAuthorizationUserAgent>) -> Self {
        self.loopback_agent = agent;
        self
    }

    pub fn with_open_url(mut self, open_url: UrlOpen) -> Self {
        self.open_url = open_url;
        self
    }

    pub fn with_transport(mut self, transport: HttpTransport) -> Self {
        self.transport = transport;
        self
    }

    pub fn with_sleep(mut self, sleep: Sleep) -> Self {
        self.sleep = sleep;
        self
    }

    fn task_slot(&self) -> std::sync::MutexGuard<'_, Option<TaskHandle<()>>> {
        self.sign_in_task.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Starts a sign-in, cancelling the one before it. `completion` runs once it finishes, fails or is cancelled.
    pub fn authorize(
        self: &Arc<Self>,
        definition: RemoteIntegrationDefinition,
        configuration: OAuthConfiguration,
        device_code_prompt: Option<DeviceCodePromptHandler>,
        completion: SignInCompletion,
    ) {
        let this = self.clone();
        let task = cancel::spawn(async move {
            completion(this.sign_in(&definition, &configuration, device_code_prompt).await);
        });
        if let Some(previous) = self.task_slot().replace(task) {
            previous.cancel();
            previous.detach();
        }
    }

    pub fn cancel_authorization(&self) {
        if let Some(task) = self.task_slot().take() {
            task.cancel();
            task.detach();
        }
    }

    pub async fn sign_in(
        &self,
        definition: &RemoteIntegrationDefinition,
        configuration: &OAuthConfiguration,
        device_code_prompt: Option<DeviceCodePromptHandler>,
    ) -> Result<OAuthToken, IntegrationError> {
        definition.require_safe_endpoints()?;
        let client_id = perry_core::text::trim(&configuration.client_id).to_owned();
        if client_id.is_empty() {
            return Err(OAuthError::InvalidClient.into());
        }
        let client_secret =
            configuration.client_secret.as_deref().map(|secret| perry_core::text::trim(secret).to_owned());
        if definition.oauth_style.requires_client_secret() && client_secret.as_deref().is_none_or(str::is_empty) {
            return Err(OAuthError::InvalidClientSecret.into());
        }
        let token = match definition.redirect_kind {
            OAuthRedirectKind::DeviceFlow => {
                self.device_flow(definition, &client_id, &configuration.scopes, device_code_prompt).await?
            }
            OAuthRedirectKind::CustomScheme => {
                let agent = (self.make_session_agent)(configuration.redirect_uri.clone());
                self.redirect_flow(agent.as_ref(), definition, configuration, &client_id, client_secret.clone()).await?
            }
            OAuthRedirectKind::Loopback => {
                let agent = self.loopback_agent.clone();
                self.redirect_flow(agent.as_ref(), definition, configuration, &client_id, client_secret.clone()).await?
            }
        };
        let granted = if token.scopes.is_empty() {
            configuration.scopes.iter().cloned().collect::<BTreeSet<_>>()
        } else {
            token.scopes.clone()
        };
        self.credential_store
            .save(&StoredOAuthCredential::new(token.clone(), client_id, client_secret, Some(granted)), definition)
            .await?;
        Ok(token)
    }

    /// The stored token, unless it has expired.
    pub async fn token(
        &self,
        definition: &RemoteIntegrationDefinition,
    ) -> Result<Option<OAuthToken>, IntegrationError> {
        Ok(self
            .credential_store
            .load(definition)
            .await?
            .map(|credential| credential.token)
            .filter(|token| !token.is_expired()))
    }

    pub async fn stored_credential(
        &self,
        definition: &RemoteIntegrationDefinition,
    ) -> Result<Option<StoredOAuthCredential>, IntegrationError> {
        self.credential_store.load(definition).await
    }

    pub async fn has_credential(&self, definition: &RemoteIntegrationDefinition) -> Result<bool, IntegrationError> {
        Ok(self.credential_store.load(definition).await?.is_some())
    }

    /// Revokes the grant at the provider where it offers that, then forgets it. `Ok(true)` only when
    /// the provider confirmed the revocation; the credential is forgotten either way.
    pub async fn disconnect(&self, definition: &RemoteIntegrationDefinition) -> Result<bool, IntegrationError> {
        let mut revoked = false;
        if let Ok(Some(credential)) = self.credential_store.load(definition).await
            && let Some(request) = OAuthEndpointBuilder::revoke_request(definition, &credential)
            && definition.require_safe_endpoints().is_ok()
            && let Ok((data, response)) = (self.transport)(request).await
        {
            revoked = (200..300).contains(&response.status) && Self::provider_accepted(&data);
        }
        self.credential_store.delete(definition).await?;
        Ok(revoked)
    }

    fn provider_accepted(data: &[u8]) -> bool {
        match JsonValue::parse(data) {
            Ok(object @ JsonValue::Object(_)) => object.get("ok").flag().unwrap_or(true),
            _ => true,
        }
    }

    async fn redirect_flow(
        &self,
        agent: &dyn McpAuthorizationUserAgent,
        definition: &RemoteIntegrationDefinition,
        configuration: &OAuthConfiguration,
        client_id: &str,
        client_secret: Option<String>,
    ) -> Result<OAuthToken, IntegrationError> {
        let verifier = (definition.oauth_style == OAuthClientAuth::Pkce).then(|| pkce::random_token(32));
        let state = pkce::random_token(32);
        let redirect: Arc<Mutex<Option<Url>>> = Arc::new(Mutex::new(None));
        let maker: AuthorizationUrlMaker = {
            let redirect = redirect.clone();
            let definition = definition.clone();
            let client_id = client_id.to_owned();
            let scopes = configuration.scopes.clone();
            let state = state.clone();
            let verifier = verifier.clone();
            Box::new(move |redirect_uri: Url| {
                *redirect.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(redirect_uri.clone());
                let url = Self::authorization_url(
                    &definition,
                    &client_id,
                    &redirect_uri,
                    &scopes,
                    &state,
                    verifier.as_deref(),
                );
                Box::pin(async move { Ok(url) })
            })
        };
        let callback = agent.authorize(maker).await?;
        let Some(redirect_uri) = redirect.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() else {
            return Err(OAuthError::InvalidCallback.into());
        };
        let configuration = OAuthConfiguration {
            client_id: client_id.to_owned(),
            client_secret,
            redirect_uri,
            scopes: configuration.scopes.clone(),
        };
        self.exchange(&callback, definition, &configuration, verifier.as_deref(), &state).await
    }

    /// The provider's authorization URL for this sign-in.
    pub fn authorization_url(
        definition: &RemoteIntegrationDefinition,
        client_id: &str,
        redirect_uri: &Url,
        scopes: &[String],
        state: &str,
        verifier: Option<&str>,
    ) -> Url {
        let mut items: Vec<(String, String)> = vec![
            ("client_id".into(), client_id.into()),
            ("redirect_uri".into(), redirect_uri.as_str().into()),
            ("response_type".into(), "code".into()),
            ("state".into(), state.into()),
        ];
        if definition.authorization_scope_parameter == "user_scope" {
            items.push(("scope".into(), String::new()));
        }
        if !scopes.is_empty() {
            items.push((
                definition.authorization_scope_parameter.clone(),
                scopes.join(&definition.authorization_scope_separator),
            ));
        }
        items.extend(definition.authorization_parameters.iter().map(|(key, value)| (key.clone(), value.clone())));
        if let Some(verifier) = verifier {
            items.push(("code_challenge".into(), pkce::challenge(verifier)));
            items.push(("code_challenge_method".into(), "S256".into()));
        }
        let query = items
            .iter()
            .map(|(name, value)| format!("{}={}", query_encode(name), query_encode(value)))
            .collect::<Vec<_>>()
            .join("&");
        let mut url = definition.authorization_url.clone();
        url.set_query(Some(&query));
        url
    }

    async fn device_flow(
        &self,
        definition: &RemoteIntegrationDefinition,
        client_id: &str,
        scopes: &[String],
        prompt: Option<DeviceCodePromptHandler>,
    ) -> Result<OAuthToken, IntegrationError> {
        let Some(code_url) = &definition.device_authorization_url else {
            return Err(OAuthError::InvalidClient.into());
        };
        let request = OAuthEndpointBuilder::device_code_request(
            code_url,
            client_id,
            &scopes.join(&definition.authorization_scope_separator),
        );
        let (code_data, code_response) = cancellable((self.transport)(request)).await?;
        if !(200..300).contains(&code_response.status) {
            return Err(OAuthError::TokenExchangeFailed(code_response.status).into());
        }
        let object = JsonValue::parse(&code_data).map_err(|_| OAuthError::TokenResponseInvalid)?;
        let (Some(device_code), Some(user_code), Some(verification)) = (
            object.get("device_code").str().map(str::to_owned),
            object.get("user_code").str().map(str::to_owned),
            object.get("verification_uri").str(),
        ) else {
            return Err(OAuthError::TokenResponseInvalid.into());
        };
        let Some(verification_url) = Url::parse(verification).ok().filter(|url| require_safe(url.as_str()).is_ok())
        else {
            return Err(OAuthError::TokenResponseInvalid.into());
        };
        let mut interval = whole_number(object.get("interval")).unwrap_or(5);
        let lifetime = whole_number(object.get("expires_in")).unwrap_or(900);
        if let Some(prompt) = &prompt {
            prompt(DeviceCodePrompt { user_code, verification_url: verification_url.clone() });
        }
        (self.open_url)(&verification_url);

        let mut waited = 0;
        while waited < lifetime {
            (self.sleep)(Duration::from_secs(interval.max(0) as u64)).await?;
            cancel::check()?;
            waited += interval;
            let request = OAuthEndpointBuilder::device_token_request(definition, client_id, &device_code);
            let (data, response) = cancellable((self.transport)(request)).await?;
            if let Ok(polled @ JsonValue::Object(_)) = JsonValue::parse(&data)
                && let Some(error) = polled.get("error").str()
            {
                match error {
                    "authorization_pending" => continue,
                    "slow_down" => {
                        interval = whole_number(polled.get("interval")).unwrap_or(interval + 5);
                        continue;
                    }
                    "expired_token" => return Err(OAuthError::DeviceCodeExpired.into()),
                    "access_denied" => return Err(OAuthError::Cancelled.into()),
                    _ => {
                        let message = polled.get("error_description").str().unwrap_or(error).to_owned();
                        return Err(OAuthError::ProviderReturned(message).into());
                    }
                }
            }
            if !(200..300).contains(&response.status) {
                return Err(OAuthError::TokenExchangeFailed(response.status).into());
            }
            return OAuthEndpointBuilder::token(&data, None);
        }
        Err(OAuthError::DeviceCodeExpired.into())
    }

    async fn exchange(
        &self,
        callback: &Url,
        definition: &RemoteIntegrationDefinition,
        configuration: &OAuthConfiguration,
        verifier: Option<&str>,
        expected_state: &str,
    ) -> Result<OAuthToken, IntegrationError> {
        definition.require_safe_endpoints()?;
        if !same_redirect(callback, &configuration.redirect_uri) {
            return Err(OAuthError::InvalidCallback.into());
        }
        let mut items = urls::query_items(callback);
        if let Some(fragment) = callback.fragment() {
            items.extend(query_pairs(fragment));
        }
        let first = |name: &str| items.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone());
        if let Some(Some(provider_error)) = first("error") {
            let message = match first("error_description").flatten() {
                Some(description) => format!("{provider_error}: {description}"),
                None => provider_error,
            };
            return Err(OAuthError::ProviderReturned(message).into());
        }
        let Some(Some(code)) = first("code") else {
            return Err(OAuthError::CallbackMissingCode.into());
        };
        if first("state").flatten().as_deref() != Some(expected_state) {
            return Err(OAuthError::StateMismatch.into());
        }
        let mut fields = vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", configuration.redirect_uri.as_str()),
        ];
        if let Some(verifier) = verifier {
            fields.push(("code_verifier", verifier));
        }
        let request = OAuthEndpointBuilder::token_request(
            definition,
            &configuration.client_id,
            configuration.client_secret.as_deref(),
            &fields,
        )?;
        let (data, response) = cancellable((self.transport)(request)).await?;
        if !(200..300).contains(&response.status) {
            return Err(OAuthError::TokenExchangeFailed(response.status).into());
        }
        OAuthEndpointBuilder::token(&data, None)
    }
}

/// `URL.scheme`, `host`, `path` and `port` compared as `exchange` does: scheme and host without case.
fn same_redirect(callback: &Url, redirect: &Url) -> bool {
    callback.scheme().eq_ignore_ascii_case(redirect.scheme())
        && callback.host_str().map(str::to_lowercase) == redirect.host_str().map(str::to_lowercase)
        && urls::path(callback) == urls::path(redirect)
        && callback.port() == redirect.port()
}

/// `URLComponents(string: "?" + text).queryItems`.
fn query_pairs(text: &str) -> Vec<(String, Option<String>)> {
    text.split('&')
        .map(|pair| match pair.split_once('=') {
            Some((name, value)) => (urls::percent_decode(name), Some(urls::percent_decode(value))),
            None => (urls::percent_decode(pair), None),
        })
        .collect()
}

/// `object[key] as? Int` on a `JSONSerialization` value.
fn whole_number(value: Option<&JsonValue>) -> Option<i64> {
    value.num().filter(|number| number.fract() == 0.0 && number.abs() < 9.0e15).map(|number| number as i64)
}

/// `URLComponents.queryItems` encoding, plus `&`, `=` and `+`, which a provider would otherwise split on or read as a space.
fn query_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~!$'()*,;:@/?".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `OAuthEndpointBuilder`.
pub struct OAuthEndpointBuilder;

impl OAuthEndpointBuilder {
    pub fn token_request(
        definition: &RemoteIntegrationDefinition,
        client_id: &str,
        client_secret: Option<&str>,
        fields: &[(&str, &str)],
    ) -> Result<HttpRequest, IntegrationError> {
        let client_id = perry_core::text::trim(client_id);
        let client_secret = client_secret.map(perry_core::text::trim);
        if definition.oauth_style == OAuthClientAuth::BasicSecret && client_secret.is_none_or(str::is_empty) {
            return Err(OAuthError::InvalidClientSecret.into());
        }
        Ok(token_request(&definition.token_url, definition.oauth_style, client_id, client_secret, fields))
    }

    pub fn device_code_request(url: &Url, client_id: &str, scopes: &str) -> HttpRequest {
        let mut fields = vec![("client_id", client_id)];
        if !scopes.is_empty() {
            fields.push(("scope", scopes));
        }
        Self::form_request(url, &fields)
    }

    pub fn device_token_request(
        definition: &RemoteIntegrationDefinition,
        client_id: &str,
        device_code: &str,
    ) -> HttpRequest {
        Self::form_request(
            &definition.token_url,
            &[
                ("client_id", client_id),
                ("device_code", device_code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ],
        )
    }

    pub fn revoke_request(
        definition: &RemoteIntegrationDefinition,
        credential: &StoredOAuthCredential,
    ) -> Option<HttpRequest> {
        let revocation = definition.revocation.as_ref()?;
        let refresh_token = credential.token.refresh_token.as_deref().filter(|token| !token.is_empty());
        let token = refresh_token.unwrap_or(&credential.token.access_token);
        match revocation {
            OAuthRevocation::TokenForm { url, sends_type_hint } => {
                let mut fields = vec![("token", token)];
                if *sends_type_hint {
                    fields.push((
                        "token_type_hint",
                        if refresh_token.is_none() { "access_token" } else { "refresh_token" },
                    ));
                }
                Some(Self::form_request(url, &fields))
            }
            OAuthRevocation::BearerHeader(url) => {
                let mut request = HttpRequest::new(url.clone());
                request.method = "POST".into();
                request.set_header("Authorization", format!("Bearer {}", credential.token.access_token));
                Some(request)
            }
            OAuthRevocation::BasicJson(url) => {
                let secret = credential.client_secret.as_deref().filter(|secret| !secret.is_empty())?;
                if credential.client_id.is_empty() {
                    return None;
                }
                let mut request = token_request(
                    url,
                    OAuthClientAuth::BasicSecret,
                    &credential.client_id,
                    Some(secret),
                    &[("token", &credential.token.access_token)],
                );
                for (header, value) in &definition.default_headers {
                    request.set_header(header, value.clone());
                }
                Some(request)
            }
        }
    }

    pub fn token(data: &[u8], fallback_refresh_token: Option<&str>) -> Result<OAuthToken, IntegrationError> {
        let grant = OAuthGrant::parse(data, Date::now()).map_err(|error| match error {
            OAuthGrantError::Provider(message) => OAuthError::ProviderReturned(message),
            OAuthGrantError::Invalid => OAuthError::TokenResponseInvalid,
        })?;
        Ok(OAuthToken {
            scopes: grant.scopes(),
            access_token: grant.access_token,
            refresh_token: grant.refresh_token.or_else(|| fallback_refresh_token.map(str::to_owned)),
            token_type: grant.token_type.unwrap_or_else(|| "Bearer".into()),
            expires_at: grant.expires_at,
        })
    }

    fn form_request(url: &Url, fields: &[(&str, &str)]) -> HttpRequest {
        let mut request = HttpRequest::new(url.clone());
        request.method = "POST".into();
        request.set_header("Content-Type", "application/x-www-form-urlencoded");
        request.set_header("Accept", "application/json");
        request.body = Some(form_encode(fields).into_bytes());
        request
    }
}
