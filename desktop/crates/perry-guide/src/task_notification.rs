//! `TaskNotification.swift`.

use perry_core::task_id::TaskId;
use perry_runtimes::BoxFuture;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskNotificationKind {
    Completed,
    Stopped,
    NeedsConfirmation,
}

impl TaskNotificationKind {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Stopped => "stopped",
            Self::NeedsConfirmation => "needsConfirmation",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskNotification {
    pub kind: TaskNotificationKind,
    pub title: String,
    pub body: String,
    pub task_id: Option<TaskId>,
    pub action_id: Option<String>,
    pub task_revision: Option<Uuid>,
}

impl TaskNotification {
    pub fn new(kind: TaskNotificationKind, title: impl Into<String>, body: impl Into<String>) -> Self {
        Self { kind, title: title.into(), body: body.into(), task_id: None, action_id: None, task_revision: None }
    }
}

/// Delivers task notifications to the user.
pub trait Notifying: Send + Sync {
    fn deliver(&self, notification: TaskNotification) -> BoxFuture<'_, ()>;
}
