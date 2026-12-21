//! `GuideControlsState`, the `guide_controls` slice.

use perry_contract::state::guide_controls::GuideControlsSlice;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideControlsState {
    pub step_position: i64,
    pub target_label: Option<String>,
    pub marker_captions: Vec<String>,
    pub pending_prompt: Option<String>,
    pub pending_choices: Vec<String>,
    pub has_postcondition: bool,
    pub can_go_back: bool,
}

impl Default for GuideControlsState {
    fn default() -> Self {
        Self {
            step_position: 1,
            target_label: None,
            marker_captions: Vec::new(),
            pending_prompt: None,
            pending_choices: Vec::new(),
            has_postcondition: false,
            can_go_back: false,
        }
    }
}

impl GuideControlsState {
    pub fn map_is_presented(&self) -> bool {
        !self.marker_captions.is_empty()
    }

    pub fn input_is_pending(&self) -> bool {
        self.pending_prompt.is_some()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn slice(&self) -> GuideControlsSlice {
        GuideControlsSlice {
            step_position: self.step_position,
            target_label: self.target_label.clone(),
            marker_captions: self.marker_captions.clone(),
            pending_prompt: self.pending_prompt.clone(),
            pending_choices: self.pending_choices.clone(),
            has_postcondition: self.has_postcondition,
            can_go_back: self.can_go_back,
            map_is_presented: self.map_is_presented(),
            input_is_pending: self.input_is_pending(),
        }
    }
}
