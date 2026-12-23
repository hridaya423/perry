//! The `background_tasks` slice: `BackgroundTaskController`. E5 adds the
//! record fields its views read.

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

/// A `TaskRecord` with what `BackgroundTaskController` says about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TaskRow {
    pub id: String,
    /// `TaskRecord.goal`, the row's title.
    #[serde(default)]
    pub goal: String,
    pub revision: Uuid,
    pub is_running: bool,
    pub message: Option<String>,
    pub undoable_descriptions: Vec<String>,
    pub is_undoing: bool,
    pub can_resume: bool,
    /// `workspaceActionToApprove` when it creates a file: drives "Review file" and the "Create this file?" sheet.
    #[serde(default)]
    pub file_to_approve: Option<FileToApprove>,
    /// `record.state`: queued, ready, running, paused, completed, blocked or failed.
    #[serde(default)]
    pub state: String,
    /// "step N of M": the next step plus one, capped at the action count, and the action count. `None` for an agent plan, which shows the state alone.
    #[serde(default)]
    pub step: Option<(i64, i64)>,
    /// `plan.actionSummaries[nextStepIndex]` while the checkpoint awaits approval and no recovery notice shows.
    #[serde(default)]
    pub needs_ok: Option<String>,
    /// `BackgroundTaskRecoveryNotice`: when set, the row shows only Stop or Delete.
    #[serde(default)]
    pub recovery: Option<RecoveryNotice>,
}

/// Why a task must not be resumed, with the title and message `BackgroundTaskRecoveryNoticeView` shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RecoveryNotice {
    pub title: String,
    pub message: String,
}

/// The file a waiting task asks to create: the task folder joined with its path, and the UTF-8 contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FileToApprove {
    pub path: String,
    pub contents: String,
}

impl From<(String, String)> for FileToApprove {
    fn from((path, contents): (String, String)) -> Self {
        Self { path, contents }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct BackgroundTasksSlice {
    pub records: Vec<TaskRow>,
    pub persistence_error: Option<String>,
    pub running_count: i64,
    pub undoing_ids: Vec<String>,
}
