use std::fmt;

use crate::swift_text::debug_string;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutablePlanError {
    Invalid(String),
}

impl ExecutablePlanError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }

    pub fn message(&self) -> &str {
        let Self::Invalid(message) = self;
        message
    }
}

impl fmt::Display for ExecutablePlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid({})", debug_string(self.message()))
    }
}

impl std::error::Error for ExecutablePlanError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExecutionApprovalError {
    GrantRequired,
    Revoked,
    Expired,
    Future,
    InvalidDuration,
    PlanMismatch,
    ActionMissing,
    ScopeMismatch,
    MalformedGrant,
}

impl fmt::Display for ExecutionApprovalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::GrantRequired => "grantRequired",
            Self::Revoked => "revoked",
            Self::Expired => "expired",
            Self::Future => "future",
            Self::InvalidDuration => "invalidDuration",
            Self::PlanMismatch => "planMismatch",
            Self::ActionMissing => "actionMissing",
            Self::ScopeMismatch => "scopeMismatch",
            Self::MalformedGrant => "malformedGrant",
        })
    }
}

impl std::error::Error for ExecutionApprovalError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanError {
    pub message: String,
}

impl PlanError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "plan error: {}", self.message)
    }
}

impl std::error::Error for PlanError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionError {
    pub message: String,
}

impl ExecutionError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl fmt::Display for ExecutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "execution error: {}", self.message)
    }
}

impl std::error::Error for ExecutionError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliUnavailableError {
    pub searched_paths: Vec<String>,
}

impl fmt::Display for CliUnavailableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let searched: Vec<String> = self.searched_paths.iter().map(|path| format!("  {path}")).collect();
        write!(f, "no coding-agent CLI found. Searched:\n{}", searched.join("\n"))
    }
}

impl std::error::Error for CliUnavailableError {}

/// A JSON value that does not have the shape a type requires: Swift's `DecodingError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodingError {
    /// `dataCorrupted` or `typeMismatch`.
    Corrupt(String),
    /// `keyNotFound` or `valueNotFound`.
    Missing(String),
}

impl fmt::Display for DecodingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt(detail) => write!(f, "dataCorrupted({detail})"),
            Self::Missing(key) => write!(f, "keyNotFound({key})"),
        }
    }
}

impl std::error::Error for DecodingError {}

/// Every error the runtime code can throw. `Display` matches Swift's `"\(error)"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeError {
    Cancelled,
    Plan(PlanError),
    ExecutablePlan(ExecutablePlanError),
    Execution(ExecutionError),
    Approval(ExecutionApprovalError),
    CliUnavailable(CliUnavailableError),
    Decoding(DecodingError),
}

impl RuntimeError {
    pub fn execution(message: impl Into<String>) -> Self {
        Self::Execution(ExecutionError::new(message))
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::ExecutablePlan(ExecutablePlanError::invalid(message))
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("CancellationError()"),
            Self::Plan(error) => error.fmt(f),
            Self::ExecutablePlan(error) => error.fmt(f),
            Self::Execution(error) => error.fmt(f),
            Self::Approval(error) => error.fmt(f),
            Self::CliUnavailable(error) => error.fmt(f),
            Self::Decoding(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<PlanError> for RuntimeError {
    fn from(error: PlanError) -> Self {
        Self::Plan(error)
    }
}

impl From<ExecutablePlanError> for RuntimeError {
    fn from(error: ExecutablePlanError) -> Self {
        Self::ExecutablePlan(error)
    }
}

impl From<ExecutionError> for RuntimeError {
    fn from(error: ExecutionError) -> Self {
        Self::Execution(error)
    }
}

impl From<ExecutionApprovalError> for RuntimeError {
    fn from(error: ExecutionApprovalError) -> Self {
        Self::Approval(error)
    }
}

impl From<CliUnavailableError> for RuntimeError {
    fn from(error: CliUnavailableError) -> Self {
        Self::CliUnavailable(error)
    }
}

impl From<DecodingError> for RuntimeError {
    fn from(error: DecodingError) -> Self {
        Self::Decoding(error)
    }
}
