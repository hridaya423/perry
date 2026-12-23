use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersistenceError {
    RecoveredCorruptFile { path: String, quarantine_path: String, reason: String },
    QuarantineFailed { path: String, reason: String },
    ReadFailed { path: String, reason: String },
    CreateDirectoryFailed { path: String, reason: String },
    EncodeFailed { path: String, reason: String },
    WriteFailed { path: String, reason: String },
    RemoveFailed { path: String, reason: String },
}

impl fmt::Display for PersistenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RecoveredCorruptFile { path, quarantine_path, reason } => {
                write!(f, "Recovered corrupt persistence file {path} as {quarantine_path}: {reason}")
            }
            Self::QuarantineFailed { path, reason } => {
                write!(f, "Could not quarantine persistence file {path}: {reason}")
            }
            Self::ReadFailed { path, reason } => write!(f, "Could not read persistence file {path}: {reason}"),
            Self::CreateDirectoryFailed { path, reason } => {
                write!(f, "Could not create persistence directory {path}: {reason}")
            }
            Self::EncodeFailed { path, reason } => write!(f, "Could not encode persistence file {path}: {reason}"),
            Self::WriteFailed { path, reason } => write!(f, "Could not write persistence file {path}: {reason}"),
            Self::RemoveFailed { path, reason } => write!(f, "Could not remove persistence file {path}: {reason}"),
        }
    }
}

impl std::error::Error for PersistenceError {}
