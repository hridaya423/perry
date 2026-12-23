use futures::StreamExt;
use perry_core::Date;

use super::json_rpc::{JsonRpcConnection, JsonRpcEvent};
use super::process::CodexAppServerProcess;
use crate::error::BrainError;
use crate::http::{OwnedReceiver, generic_stream};
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{ModelProviderError, ModelProviderErrorKind, ProviderId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodexAccountStatus {
    SignedIn { email: String, plan: String },
    SignedOut,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CodexRateLimits {
    pub primary_used_percent: Option<f64>,
    pub secondary_used_percent: Option<f64>,
    pub primary_resets_at: Option<Date>,
    pub plan_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodexLoginEvent {
    Completed { success: bool, login_id: Option<String>, error: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInSession {
    pub id: String,
    pub url: url::Url,
}

/// `CodexAccount`: ChatGPT sign-in and rate limits through the app server.
#[derive(Clone)]
pub struct CodexAccount {
    process: CodexAppServerProcess,
}

impl CodexAccount {
    pub fn new(process: CodexAppServerProcess) -> Self {
        Self { process }
    }

    async fn connection(&self) -> Result<JsonRpcConnection, BrainError> {
        self.process.connection().await
    }

    pub async fn status(&self) -> CodexAccountStatus {
        let result = match self.connection().await {
            Ok(connection) => connection.request("account/read", JsonValue::empty_object()).await,
            Err(error) => Err(error),
        };
        let Ok(result) = result else { return CodexAccountStatus::Unknown };
        let Some(account) = result.get("account").filter(|account| **account != JsonValue::Null) else {
            return CodexAccountStatus::SignedOut;
        };
        let Some(kind) = account.at("type").str() else { return CodexAccountStatus::SignedOut };
        match kind {
            "chatgpt" => CodexAccountStatus::SignedIn {
                email: account.at("email").str().unwrap_or("").to_owned(),
                plan: account.at("planType").str().unwrap_or("unknown").to_owned(),
            },
            other => CodexAccountStatus::SignedIn { email: other.to_owned(), plan: other.to_owned() },
        }
    }

    pub async fn sign_in(&self) -> Result<SignInSession, BrainError> {
        let result = self
            .connection()
            .await?
            .request("account/login/start", JsonValue::object([("type", JsonValue::string("chatgpt"))]))
            .await?;
        let session =
            result.at("loginId").str().zip(result.at("authUrl").str().and_then(|raw| url::Url::parse(raw).ok()));
        let Some((id, url)) = session else {
            return Err(ModelProviderError::new(
                ModelProviderErrorKind::Unauthenticated,
                ProviderId::new(ProviderId::CODEX),
                "No sign-in link was returned. Try again.",
            )
            .into());
        };
        Ok(SignInSession { id: id.to_owned(), url })
    }

    pub async fn cancel_sign_in(&self, id: &str) -> Result<(), BrainError> {
        self.connection()
            .await?
            .request("account/login/cancel", JsonValue::object([("loginId", JsonValue::string(id))]))
            .await
            .map(drop)
    }

    pub async fn sign_out(&self) -> Result<(), BrainError> {
        self.connection().await?.request("account/logout", JsonValue::empty_object()).await.map(drop)
    }

    pub async fn rate_limits(&self) -> Result<Option<CodexRateLimits>, BrainError> {
        let result = self.connection().await?.request("account/rateLimits/read", JsonValue::empty_object()).await?;
        let Some(snapshot) = result.at("rateLimits").obj() else { return Ok(None) };
        let mut limits =
            CodexRateLimits { plan_type: snapshot.get("planType").str().map(str::to_owned), ..Default::default() };
        if let Some(primary) = snapshot.get("primary").obj() {
            limits.primary_used_percent = primary.get("usedPercent").num();
            limits.primary_resets_at = primary.get("resetsAt").num().map(Date::from_unix);
        }
        if let Some(secondary) = snapshot.get("secondary").obj() {
            limits.secondary_used_percent = secondary.get("usedPercent").num();
        }
        Ok(Some(limits))
    }

    pub async fn login_events(&self) -> Result<OwnedReceiver<CodexLoginEvent>, BrainError> {
        let mut events = self.connection().await?.events();
        Ok(generic_stream(move |sink| async move {
            while let Some(event) = events.next().await {
                let JsonRpcEvent::Notification(note) = event else { continue };
                if note.method != "account/login/completed" {
                    continue;
                }
                sink.send(CodexLoginEvent::Completed {
                    success: note.params.at("success").flag().unwrap_or(false),
                    login_id: note.params.at("loginId").str().map(str::to_owned),
                    error: note.params.at("error").str().map(str::to_owned),
                });
            }
            Ok(())
        }))
    }
}
