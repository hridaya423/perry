//! `BackgroundTaskRecoveryNotice`: why a task must not be resumed.

use perry_guide::task_record::{TaskRecord, TaskRecoveryDisposition};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundTaskRecoveryNotice {
    RestoredBackup,
    UnverifiedAction,
}

impl BackgroundTaskRecoveryNotice {
    pub fn new(record: &TaskRecord, is_running: bool) -> Option<Self> {
        if record.recovery_disposition == TaskRecoveryDisposition::RestoredBackup {
            Some(Self::RestoredBackup)
        } else if record.checkpoint.has_uncertain_side_effect() && !is_running {
            Some(Self::UnverifiedAction)
        } else {
            None
        }
    }

    pub fn title(self) -> &'static str {
        "Check the last step"
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::RestoredBackup => "I can’t tell which steps finished. Check the app, then start a new task.",
            Self::UnverifiedAction => {
                "I couldn’t confirm the last step, and repeating it could change your work twice. Check the app, then start a new task."
            }
        }
    }
}
