//! The `connectors` slice: `CustomConnectors`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

/// `CustomConnector.Endpoint`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Endpoint {
    Command { line: String },
    Url { url: String },
}

/// `CustomConnector.Secret`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectorSecret {
    Environment { name: String },
    Bearer,
    Oauth,
}

/// `CustomConnector` with its `summary`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ConnectorRow {
    pub id: Uuid,
    pub name: String,
    pub endpoint: Endpoint,
    pub secret: Option<ConnectorSecret>,
    pub summary: String,
}

/// `CustomConnectors.Status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectorStatus {
    Connecting,
    Ready { tool_count: i64 },
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct ConnectorsSlice {
    pub connectors: Vec<ConnectorRow>,
    pub status: BTreeMap<Uuid, ConnectorStatus>,
    pub sign_in_not_saved: Vec<Uuid>,
    /// The Apps page's built-in services (`RemoteIntegrationCatalog.all`).
    #[serde(default)]
    pub integrations: Vec<IntegrationRow>,
}

/// One built-in service on the Apps page.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct IntegrationRow {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub connecting: bool,
    /// Perry has its own sign-in client for this service.
    pub can_sign_in: bool,
    /// `IntegrationRow.signInExpired`: an operation found the sign-in expired; Reconnect clears it.
    #[serde(default)]
    pub sign_in_expired: bool,
    /// `RemoteIntegrationPermissionStore.writesEnabled(for:)`.
    #[serde(default)]
    pub writes_enabled: bool,
    /// The row's Preview menu (`RemoteIntegrationDefinition.quickActions`).
    #[serde(default)]
    pub quick_actions: Vec<IntegrationQuickAction>,
    /// The line under the row (`IntegrationOperationState`); `None` when idle.
    #[serde(default)]
    pub operation: Option<IntegrationOperation>,
    /// A sign-in is open; the line offers Cancel (`cancel_authorization`).
    #[serde(default)]
    pub authorizing: bool,
    /// `RemoteIntegrationDefinition.connectionHint`.
    #[serde(default)]
    pub hint: String,
    /// `redirectInstructions`, for "Use your own setup".
    #[serde(default)]
    pub redirect_instructions: String,
    /// The callback URL to register, when `showsCallbackURL`.
    #[serde(default)]
    pub callback_url: Option<String>,
    #[serde(default)]
    pub requires_client_secret: bool,
    #[serde(default)]
    pub writes_enabled_by_default: bool,
    /// The service has write paths, so the row shows "Let Perry make changes".
    #[serde(default)]
    pub can_write: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct IntegrationQuickAction {
    pub id: String,
    pub title: String,
}

/// `IntegrationOperationState` with a message; `needsReconnect` is `sign_in_expired` instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IntegrationOperation {
    Working { message: String },
    Succeeded { message: String },
    Failed { message: String },
}
