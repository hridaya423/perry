//! Errors of the task side, with the texts Swift's `localizedDescription` and `"\(error)"` give.

use std::fmt;

use perry_runtimes::RuntimeError;
use perry_runtimes::errors::DecodingError as RuntimeDecodingError;

use crate::codable::DecodeError;
use crate::task_coordinator::TaskCoordinatorError;
use crate::task_store::TaskStoreError;
use crate::workspace_journal::WorkspaceExecutionJournalError;

/// `localizedDescription` of a Swift error that is not a `LocalizedError`.
pub fn generic_description(domain: &str, code: usize) -> String {
    format!("The operation couldn’t be completed. ({domain} error {code}.)")
}

/// `localizedDescription` of an error thrown by PerryRuntimes.
pub fn runtime_description(error: &RuntimeError) -> String {
    match error {
        RuntimeError::Cancelled => generic_description("Swift.CancellationError", 1),
        RuntimeError::Plan(error) => error.to_string(),
        RuntimeError::ExecutablePlan(error) => error.message().to_owned(),
        RuntimeError::Execution(error) => error.to_string(),
        RuntimeError::Approval(error) => {
            let code = [
                "grantRequired",
                "revoked",
                "expired",
                "future",
                "invalidDuration",
                "planMismatch",
                "actionMissing",
                "scopeMismatch",
                "malformedGrant",
            ]
            .iter()
            .position(|name| *name == error.to_string())
            .unwrap_or(0);
            generic_description("PerryRuntimes.ExecutionApprovalError", code)
        }
        RuntimeError::CliUnavailable(error) => error.to_string(),
        RuntimeError::Decoding(error) => decode_error(error).to_string(),
    }
}

pub fn decode_error(error: &RuntimeDecodingError) -> DecodeError {
    match error {
        RuntimeDecodingError::Corrupt(detail) => DecodeError::Corrupt(detail.clone()),
        RuntimeDecodingError::Missing(key) => DecodeError::Missing(key.clone()),
    }
}

/// A failure to read a task record or journal from JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskDecodeError {
    Decoding(DecodeError),
    Runtime(RuntimeError),
    Journal(WorkspaceExecutionJournalError),
    Store(TaskStoreError),
}

impl TaskDecodeError {
    pub fn localized_description(&self) -> String {
        match self {
            Self::Decoding(error) => error.to_string(),
            Self::Runtime(error) => runtime_description(error),
            Self::Journal(error) => error.localized_description(),
            Self::Store(error) => error.to_string(),
        }
    }
}

impl fmt::Display for TaskDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.localized_description())
    }
}

impl std::error::Error for TaskDecodeError {}

impl From<DecodeError> for TaskDecodeError {
    fn from(error: DecodeError) -> Self {
        Self::Decoding(error)
    }
}

impl From<RuntimeError> for TaskDecodeError {
    fn from(error: RuntimeError) -> Self {
        match error {
            RuntimeError::Decoding(error) => Self::Decoding(decode_error(&error)),
            other => Self::Runtime(other),
        }
    }
}

impl From<WorkspaceExecutionJournalError> for TaskDecodeError {
    fn from(error: WorkspaceExecutionJournalError) -> Self {
        Self::Journal(error)
    }
}

impl From<TaskStoreError> for TaskDecodeError {
    fn from(error: TaskStoreError) -> Self {
        Self::Store(error)
    }
}

/// Any error the task coordinator, run journal and runner throw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskError {
    Coordinator(TaskCoordinatorError),
    Journal(WorkspaceExecutionJournalError),
    Runtime(RuntimeError),
}

impl TaskError {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Runtime(RuntimeError::Cancelled))
    }

    pub fn coordinator(&self) -> Option<&TaskCoordinatorError> {
        match self {
            Self::Coordinator(error) => Some(error),
            _ => None,
        }
    }

    pub fn localized_description(&self) -> String {
        match self {
            Self::Coordinator(error) => error.to_string(),
            Self::Journal(error) => error.localized_description(),
            Self::Runtime(error) => runtime_description(error),
        }
    }

    /// `"\(error)"`.
    pub fn swift_description(&self) -> String {
        match self {
            Self::Coordinator(error) => error.swift_description(),
            Self::Journal(error) => error.to_string(),
            Self::Runtime(error) => error.to_string(),
        }
    }
}

impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.localized_description())
    }
}

impl std::error::Error for TaskError {}

impl From<TaskCoordinatorError> for TaskError {
    fn from(error: TaskCoordinatorError) -> Self {
        Self::Coordinator(error)
    }
}

impl From<WorkspaceExecutionJournalError> for TaskError {
    fn from(error: WorkspaceExecutionJournalError) -> Self {
        Self::Journal(error)
    }
}

impl From<RuntimeError> for TaskError {
    fn from(error: RuntimeError) -> Self {
        Self::Runtime(error)
    }
}

impl From<perry_runtimes::ExecutionApprovalError> for TaskError {
    fn from(error: perry_runtimes::ExecutionApprovalError) -> Self {
        Self::Runtime(RuntimeError::Approval(error))
    }
}

impl From<perry_runtimes::ExecutionError> for TaskError {
    fn from(error: perry_runtimes::ExecutionError) -> Self {
        Self::Runtime(RuntimeError::Execution(error))
    }
}
