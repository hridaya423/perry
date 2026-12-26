//! `NotchExpansion`: how far the notch is open.

use perry_contract::state::notch::NotchSlice;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct NotchExpansion {
    pub open: bool,
    pub content_shown: bool,
    pub peeking: bool,
    pub onboarding_height: Option<f64>,
    pub peek_height: Option<f64>,
    pub workspace: perry_overlay::notch_layout::Workspace,
    pub peek_thread: Option<Uuid>,
}

impl NotchExpansion {
    pub fn write_slice(&self, slice: &mut NotchSlice) {
        slice.open = self.open;
        slice.content_shown = self.content_shown;
        slice.peeking = self.peeking;
        slice.onboarding_height = self.onboarding_height;
        slice.peek_height = self.peek_height;
        slice.peek_thread = self.peek_thread;
    }
}
