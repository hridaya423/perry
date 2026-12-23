//! The `talk` slice: `TalkSession`'s click-to-talk state.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// `TalkSession.ClickState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ClickState {
    #[default]
    Idle,
    RequestingPermission,
    Listening,
    Thinking,
    Speaking,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
pub struct TalkSlice {
    pub click_state: ClickState,
    pub transcript: String,
    pub answer: String,
    pub error: Option<String>,
    pub level: f64,
    pub end_progress: f64,
}
