//! `NotchStatusController`: the pill under the notch that says what runs while the conversation is closed.

use perry_contract::state::home::Selection;
use perry_contract::state::notch::{StatusLine, StatusPill};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusPillState {
    pub line: Option<(StatusLine, Selection)>,
    pub is_recording: bool,
    pub background_count: usize,
    pub awaiting_approval: usize,
    pub conversation_visible: bool,
    pub listening_for_wake: bool,
}

impl StatusPillState {
    /// `NotchStatusController.shouldPresent`.
    pub fn should_present(&self) -> bool {
        self.line.is_some()
            || self.listening_for_wake
            || self.is_recording
            || self.background_count > 0
            || self.awaiting_approval > 0
    }

    /// The pill the shell shows, or `None` when it hides.
    pub fn pill(&self) -> Option<StatusPill> {
        if self.conversation_visible || !self.should_present() {
            return None;
        }
        let tasks = self.background_count;
        let reviews = self.awaiting_approval;
        let mut parts = Vec::new();
        if let Some((line, _)) = &self.line {
            parts.push(line.text.clone());
        } else if self.listening_for_wake {
            parts.push("Listening for Hey Perry".to_owned());
        }
        if self.is_recording {
            parts.push("Recording a demonstration".to_owned());
        }
        if tasks > 0 {
            parts.push(format!("{tasks} background {}", if tasks == 1 { "task" } else { "tasks" }));
        }
        if reviews > 0 {
            parts.push(format!("{reviews} awaiting approval"));
        }
        Some(StatusPill {
            line: self.line.as_ref().map(|(line, _)| line.clone()),
            listening_for_wake: self.listening_for_wake,
            is_recording: self.is_recording,
            background_count: tasks as i64,
            awaiting_approval: reviews as i64,
            count_label: (tasks > 0).then(|| if tasks == 1 { "1 task".to_owned() } else { format!("{tasks} tasks") }),
            review_label: (reviews > 0)
                .then(|| if reviews == 1 { "1 needs review".to_owned() } else { format!("{reviews} need review") }),
            accessibility_label: parts.join(", "),
        })
    }
}
