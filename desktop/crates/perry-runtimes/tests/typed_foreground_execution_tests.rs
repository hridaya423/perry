mod common;

use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_runtimes::agent_runtime::{ActionExecutionResult, ExecutableActionExecutor};
use perry_runtimes::execution_approval_grant::{ApprovedExecutableAction, ExecutionApprovalGrant, GrantScope};
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::{BoxFuture, CancellationToken, RuntimeError};

#[derive(Default)]
struct RecordingTypedExecutor {
    received: std::sync::Mutex<Option<ExecutableAction>>,
}

impl ExecutableActionExecutor for RecordingTypedExecutor {
    fn execute<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ActionExecutionResult, RuntimeError>> {
        Box::pin(async move {
            *self.received.lock().unwrap() = Some(approved_action.action.clone());
            Ok(ActionExecutionResult::new(&approved_action.action))
        })
    }
}

#[tokio::test]
async fn test_approved_action_reaches_the_executor_with_exact_identity_fields() {
    let workspace = FileUrl::from_path("/tmp/perry-typed-foreground", false);
    let action = ExecutableAction::new(
        "write-report",
        "Write report",
        ApprovalScope::Action,
        Operation::Transform {
            workspace,
            command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: "hello".into() },
        },
        Postcondition::FileContents("hello".into()),
    )
    .unwrap();
    let plan = ExecutionPlan::new(
        TaskId::new("typed-foreground-task"),
        "Write report",
        vec![action.clone()],
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap();
    let executor = RecordingTypedExecutor::default();

    let grant = ExecutionApprovalGrant::new(&plan, GrantScope::Action(action.id.clone())).unwrap();
    let approved = ApprovedExecutableAction::new(&plan, &action.id, grant).unwrap();
    let result = executor.execute(&approved, CancellationToken::new()).await.unwrap();
    let received = executor.received.lock().unwrap().clone();
    assert_eq!(received.as_ref().map(|r| &r.id), Some(&action.id));
    assert_eq!(received.as_ref().map(|r| &r.summary), Some(&action.summary));
    assert_eq!(received.as_ref().map(|r| r.timeout), Some(action.timeout));
    assert_eq!(received.as_ref().map(|r| r.approval_requirement), Some(action.approval_requirement));
    assert_eq!(received.as_ref().map(|r| &r.idempotency), Some(&action.idempotency));
    assert_eq!(received.as_ref().map(|r| &r.operation), Some(&action.operation));
    assert_eq!(received.as_ref().map(|r| &r.postcondition), Some(&action.postcondition));
    assert_eq!(result.action_id, action.id);
    assert_eq!(result.operation, action.operation);
}
