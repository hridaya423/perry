use std::sync::{Arc, Mutex};

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use url::Url;

use super::authorization::{Clock, McpAuthError, McpOAuthCredential};
use super::connector::McpHttpPerforming;
use crate::error::BrainError;
use crate::http::ReqwestLineStreaming;
use crate::oauth::{OAuthClientAuth, OAuthGrant, token_request};

/// `MCPTokenEndpoint.request`: one PKCE token request; a 4xx is reported as `rejection`.
pub(crate) async fn token_endpoint_request(
    fields: &[(&str, &str)],
    client_id: &str,
    endpoint: &Url,
    rejection: McpAuthError,
    performer: &dyn McpHttpPerforming,
    now: perry_core::Date,
) -> Result<OAuthGrant, BrainError> {
    perry_core::network_endpoint_policy::require_safe(endpoint.as_str())?;
    let request = token_request(endpoint, OAuthClientAuth::Pkce, client_id, None, fields);
    let (response, data) = performer.data(request).await?;
    match response.status {
        200 => {
            let grant =
                OAuthGrant::parse(&data, now).map_err(|_| BrainError::McpAuth(McpAuthError::TokenExchangeFailed))?;
            if grant.token_type.as_deref().is_some_and(|kind| kind.eq_ignore_ascii_case("bearer")) {
                Ok(grant)
            } else {
                Err(BrainError::McpAuth(McpAuthError::TokenExchangeFailed))
            }
        }
        400..=499 => Err(BrainError::McpAuth(rejection)),
        _ => Err(BrainError::McpAuth(McpAuthError::TokenExchangeFailed)),
    }
}

type Refresh = Shared<BoxFuture<'static, Result<McpOAuthCredential, BrainError>>>;
pub type Persist = Arc<dyn Fn(&McpOAuthCredential) -> Result<(), BrainError> + Send + Sync>;

struct State {
    credential: McpOAuthCredential,
    refreshing: Option<Refresh>,
    reported_save_failure: bool,
}

/// `MCPOAuthSession`: the current access token, refreshed once per rejection however many callers ask.
pub struct McpOAuthSession {
    state: Mutex<State>,
    performer: Arc<dyn McpHttpPerforming>,
    now: Clock,
    persist: Persist,
    on_save_failure: Arc<dyn Fn() + Send + Sync>,
}

impl McpOAuthSession {
    pub fn new(
        credential: McpOAuthCredential,
        performer: Arc<dyn McpHttpPerforming>,
        now: Clock,
        persist: Persist,
        on_save_failure: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            state: Mutex::new(State { credential, refreshing: None, reported_save_failure: false }),
            performer,
            now,
            persist,
            on_save_failure,
        }
    }

    pub fn with_defaults(credential: McpOAuthCredential) -> Self {
        Self::new(
            credential,
            Arc::new(ReqwestLineStreaming::shared()),
            Arc::new(perry_core::Date::now),
            Arc::new(|_| Ok(())),
            Arc::new(|| {}),
        )
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn current_access_token(&self) -> String {
        self.lock().credential.access_token.clone()
    }

    pub async fn access_token(&self) -> Result<String, BrainError> {
        let (expiring, token) = {
            let state = self.lock();
            let credential = &state.credential;
            let expiring = credential.refresh_token.is_some()
                && credential.expires_at.is_some_and(|expires_at| expires_at.seconds_since((self.now)()) < 60.0);
            (expiring, credential.access_token.clone())
        };
        if expiring { self.refreshed(&token).await } else { Ok(token) }
    }

    pub async fn refreshed(&self, rejected: &str) -> Result<String, BrainError> {
        let task = {
            let mut state = self.lock();
            if state.credential.access_token != rejected {
                return Ok(state.credential.access_token.clone());
            }
            match &state.refreshing {
                Some(task) => task.clone(),
                None => {
                    let current = state.credential.clone();
                    let performer = self.performer.clone();
                    let now = (self.now)();
                    let task: BoxFuture<'static, Result<McpOAuthCredential, BrainError>> =
                        Box::pin(async move { Self::refresh(current, performer, now).await });
                    let shared = task.shared();
                    state.refreshing = Some(shared.clone());
                    shared
                }
            }
        };
        let outcome = task.await;
        let mut state = self.lock();
        state.refreshing = None;
        let updated = outcome?;
        if state.credential.access_token == rejected {
            state.credential = updated.clone();
            if (self.persist)(&updated).is_err() && !state.reported_save_failure {
                state.reported_save_failure = true;
                drop(state);
                (self.on_save_failure)();
            }
        }
        Ok(updated.access_token)
    }

    async fn refresh(
        credential: McpOAuthCredential,
        performer: Arc<dyn McpHttpPerforming>,
        now: perry_core::Date,
    ) -> Result<McpOAuthCredential, BrainError> {
        let Some(refresh_token) = credential.refresh_token.clone() else {
            return Err(BrainError::McpAuth(McpAuthError::SignInRequired));
        };
        let grant = token_endpoint_request(
            &[("grant_type", "refresh_token"), ("refresh_token", &refresh_token), ("resource", &credential.resource)],
            &credential.client_id,
            &credential.token_endpoint,
            McpAuthError::SignInRequired,
            performer.as_ref(),
            now,
        )
        .await?;
        let mut updated = credential.clone();
        updated.access_token = grant.access_token;
        updated.refresh_token = grant.refresh_token.or(Some(refresh_token));
        updated.expires_at = grant.expires_at;
        updated.scope = grant.scope.or(credential.scope);
        Ok(updated)
    }
}
