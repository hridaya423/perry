//! Small leaf types shared by several slices.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// `TrustTier`, as `perry_core::trust_guard::TrustTier` writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Green,
    Yellow,
    Orange,
    Red,
}

/// `PerryThread.WaitingInput`: a request saved before it could run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct WaitingInput {
    pub id: uuid::Uuid,
    pub text: String,
    pub received_at: f64,
}

/// `ScreenTargetHint`: the window a request is about.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct TargetHint {
    pub bundle_id: Option<String>,
    pub process_id: Option<i32>,
    pub window_id: Option<i64>,
    pub window_title: Option<String>,
}

/// `PerryPermissionStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PermissionState {
    Granted,
    Denied,
    NotDetermined,
}
