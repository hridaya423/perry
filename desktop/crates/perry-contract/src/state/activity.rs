//! The `activity` slice: `AgentActivityStripState`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::wire::Tier;

/// `AgentActivityPhase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ActivityPhase {
    #[default]
    Idle,
    Starting,
    Working,
    Paused,
    Confirming,
    Verifying,
    Reporting,
    Failed,
}

/// `AgentActivityStep`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ActivityStep {
    pub id: String,
    pub summary: String,
    pub tier: Tier,
    pub reversible: bool,
    pub timestamp: f64,
    pub verification: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ActivitySlice {
    pub phase: ActivityPhase,
    pub title: String,
    pub detail: String,
    pub progress: Option<f64>,
    pub tier: Option<Tier>,
    pub verification: Option<String>,
    pub steps: Vec<ActivityStep>,
    pub started_at: Option<f64>,
    pub is_expanded: bool,
    pub can_retry: bool,
    pub handed_to_human: bool,
    pub steering_available: bool,
    pub take_over_available: bool,
    pub stop_available: bool,
    pub retry_available: bool,
}

impl Default for ActivitySlice {
    fn default() -> Self {
        Self {
            phase: ActivityPhase::Idle,
            title: "Perry is ready".into(),
            detail: String::new(),
            progress: None,
            tier: None,
            verification: None,
            steps: Vec::new(),
            started_at: None,
            is_expanded: false,
            can_retry: false,
            handed_to_human: false,
            steering_available: false,
            take_over_available: false,
            stop_available: false,
            retry_available: false,
        }
    }
}
