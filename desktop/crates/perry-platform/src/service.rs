//! The error every operating-system service trait returns.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    /// This system has no such service, or it is not running in this session.
    NotAvailable(String),
    /// The person or a policy refused access.
    Denied(String),
    Failed(String),
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAvailable(message) | Self::Denied(message) | Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ServiceError {}

pub type ServiceResult<T> = Result<T, ServiceError>;

/// Events a service delivers from its own thread, in order.
pub type Events<T> = tokio::sync::mpsc::UnboundedReceiver<T>;
