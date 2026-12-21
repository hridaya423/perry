use perry_core::action_policy::ActionId;
use tokio_util::sync::CancellationToken;

use crate::BoxFuture;
use crate::errors::RuntimeError;
use crate::execution_approval_grant::ApprovedExecutableAction;
use crate::execution_plan::{ExecutableAction, Operation};
use crate::workspace_file_runtime::WorkspaceFileExecutionReceipt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionExecutionEvidence {
    WorkspaceFile(WorkspaceFileExecutionReceipt),
    IntegrationResponse(Vec<u8>),
    WindowBaseline(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionExecutionResult {
    pub action_id: ActionId,
    pub operation: Operation,
    pub evidence: Option<ActionExecutionEvidence>,
    pub journaled: bool,
}

impl ActionExecutionResult {
    pub fn new(action: &ExecutableAction) -> Self {
        Self::with_evidence(action, None, false)
    }

    pub fn with_evidence(
        action: &ExecutableAction,
        evidence: Option<ActionExecutionEvidence>,
        journaled: bool,
    ) -> Self {
        Self { action_id: action.id.clone(), operation: action.operation.clone(), evidence, journaled }
    }

    pub fn from_parts(action_id: ActionId, operation: Operation) -> Self {
        Self { action_id, operation, evidence: None, journaled: false }
    }
}

/// Runs one approved action. `cancel` fires when the supervisor stops or the action times
/// out; an executor that honors it returns [`RuntimeError::Cancelled`].
pub trait ExecutableActionExecutor: Send + Sync {
    fn execute<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ActionExecutionResult, RuntimeError>>;
}
