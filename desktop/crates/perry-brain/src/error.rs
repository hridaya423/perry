use std::fmt;

use crate::codex::json_rpc::JsonRpcError;
use crate::conversation_context::ConversationContextError;
use crate::grounding::click_grounder::GroundingError;
use crate::mcp::authorization::{McpAuthError, McpUnauthorized};
use crate::mcp::connector::McpError;
use crate::model_types::{ModelContextError, ModelProviderError};
use crate::providers::acp_registry::AcpInstallError;
use crate::thread_store::ThreadStoreError;
use crate::tools::agent_loop::AgentFinish;
use crate::tools::file_tools::WorkspaceFileError;

/// Every failure the brain reports. `Display` is Swift's `localizedDescription`.
#[derive(Debug, Clone, PartialEq)]
pub enum BrainError {
    /// Swift's `CancellationError`.
    Cancelled,
    Provider(ModelProviderError),
    ModelContext(ModelContextError),
    ConversationContext(ConversationContextError),
    JsonRpc(JsonRpcError),
    Mcp(McpError),
    McpAuth(McpAuthError),
    McpUnauthorized(McpUnauthorized),
    ThreadStore(ThreadStoreError),
    Workspace(WorkspaceFileError),
    AcpInstall(AcpInstallError),
    Grounding(GroundingError),
    /// `AgentLoop.ToolExecutionStopped`: a tool call the loop refused, carried out of a provider's stream.
    ToolExecutionStopped(Box<AgentFinish>),
    Io {
        kind: std::io::ErrorKind,
        message: String,
    },
    Other(String),
}

impl BrainError {
    pub fn io(error: &std::io::Error) -> Self {
        Self::Io { kind: error.kind(), message: error.to_string() }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self::Other(message.into())
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }
}

impl fmt::Display for BrainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("The operation couldn’t be completed. (Swift.CancellationError error 1.)"),
            Self::Provider(error) => error.fmt(f),
            Self::ModelContext(error) => error.fmt(f),
            Self::ConversationContext(error) => error.fmt(f),
            Self::JsonRpc(error) => error.fmt(f),
            Self::Mcp(error) => error.fmt(f),
            Self::McpAuth(error) => error.fmt(f),
            Self::McpUnauthorized(error) => error.fmt(f),
            Self::ThreadStore(error) => error.fmt(f),
            Self::Workspace(error) => error.fmt(f),
            Self::AcpInstall(error) => error.fmt(f),
            Self::Grounding(error) => error.fmt(f),
            Self::ToolExecutionStopped(_) => {
                f.write_str("The operation couldn’t be completed. (PerryBrain.AgentLoop.ToolExecutionStopped error 1.)")
            }
            Self::Io { message, .. } => f.write_str(message),
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for BrainError {}

impl From<std::io::Error> for BrainError {
    fn from(error: std::io::Error) -> Self {
        Self::io(&error)
    }
}

macro_rules! wrap {
    ($($variant:ident($ty:ty)),+ $(,)?) => {
        $(impl From<$ty> for BrainError {
            fn from(error: $ty) -> Self {
                Self::$variant(error)
            }
        })+
    };
}

wrap!(
    Provider(ModelProviderError),
    ModelContext(ModelContextError),
    ConversationContext(ConversationContextError),
    JsonRpc(JsonRpcError),
    Mcp(McpError),
    McpAuth(McpAuthError),
    McpUnauthorized(McpUnauthorized),
    ThreadStore(ThreadStoreError),
    Workspace(WorkspaceFileError),
    AcpInstall(AcpInstallError),
    Grounding(GroundingError),
);

impl From<perry_core::network_endpoint_policy::NetworkEndpointError> for BrainError {
    fn from(error: perry_core::network_endpoint_policy::NetworkEndpointError) -> Self {
        Self::Other(error.to_string())
    }
}
