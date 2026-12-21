use std::sync::Arc;

use crate::error::BrainError;
use crate::mcp::server::McpBridge;

/// `MCPScope`: a socket (or named pipe) and token that let one agent turn reach Perry's tools.
#[derive(Clone)]
pub struct McpScope {
    pub socket_path: String,
    pub token: String,
    close: Arc<dyn Fn() + Send + Sync>,
}

impl McpScope {
    pub fn new(
        socket_path: impl Into<String>,
        token: impl Into<String>,
        close: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self { socket_path: socket_path.into(), token: token.into(), close: Arc::new(close) }
    }

    pub fn close(&self) {
        (self.close)()
    }
}

impl std::fmt::Debug for McpScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpScope").field("socket_path", &self.socket_path).finish()
    }
}

/// `MCPScopeHost`.
pub trait McpScopeHost: Send + Sync {
    fn open_scope(&self, bridge: Arc<dyn McpBridge>) -> Result<McpScope, BrainError>;
}
