//! The `guide_controls` slice: `GuideControlsState`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct GuideControlsSlice {
    pub step_position: i64,
    pub target_label: Option<String>,
    pub marker_captions: Vec<String>,
    pub pending_prompt: Option<String>,
    pub pending_choices: Vec<String>,
    pub has_postcondition: bool,
    pub can_go_back: bool,
    pub map_is_presented: bool,
    pub input_is_pending: bool,
}

impl Default for GuideControlsSlice {
    fn default() -> Self {
        Self {
            step_position: 1,
            target_label: None,
            marker_captions: Vec::new(),
            pending_prompt: None,
            pending_choices: Vec::new(),
            has_postcondition: false,
            can_go_back: false,
            map_is_presented: false,
            input_is_pending: false,
        }
    }
}
