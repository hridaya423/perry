use std::path::Path;

use perry_core::action_policy::{ActionId, ApprovalScope};
use perry_core::task_id::TaskId;
use perry_engine::tasks::verifier::CompositeActionVerifier;
use perry_runtimes::CancellationToken;
use perry_runtimes::agent_runtime::{ActionExecutionEvidence, ActionExecutionResult};
use perry_runtimes::execution_approval_grant::{ApprovedExecutableAction, GrantScope};
use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
use perry_runtimes::execution_plan::{
    ComputerCommand, ExecutableAction, ExecutableIdentity, ExecutionPlan, FileTransform, IntegrationCommand, Operation,
    Postcondition, SandboxConfinement, SandboxedCommand, Selector, WindowIdentity,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::runtime_types::{ScreenContext, TypedActionVerifier, VerificationStatus};
use perry_runtimes::workspace_file_runtime::WorkspaceFileRuntime;

fn approve(action: &ExecutableAction) -> ApprovedExecutableAction {
    let plan =
        ExecutionPlan::new(TaskId::new("task"), "goal", vec![action.clone()], action.operation.required_scopes())
            .unwrap();
    let scope = if action.approval_requirement == ApprovalScope::Plan {
        GrantScope::Plan
    } else {
        GrantScope::Action(action.id.clone())
    };
    let grant = ExecutionApprovalRegistry::new().issue(&plan, scope).unwrap();
    ApprovedExecutableAction::new(&plan, &action.id, grant).unwrap()
}

fn url(workspace: &Path) -> FileUrl {
    FileUrl::from_native(workspace, true)
}

fn transform(workspace: &Path) -> ExecutableAction {
    ExecutableAction::new(
        "write",
        "Create a file",
        ApprovalScope::Plan,
        Operation::Transform {
            workspace: url(workspace),
            command: FileTransform::CreateUtf8File { path: "out.txt".into(), contents: "hello".into() },
        },
        Postcondition::FileContents("hello".into()),
    )
    .unwrap()
}

fn shell_action(workspace: &Path) -> ExecutableAction {
    ExecutableAction::new(
        "shell",
        "Run a coding task",
        ApprovalScope::Plan,
        Operation::Shell {
            workspace: url(workspace),
            executable: ExecutableIdentity::new(FileUrl::from_path("/usr/bin/true", false), "1", "b".repeat(64)),
            confinement: SandboxConfinement::WorkspaceReadWrite,
            command: SandboxedCommand::CodingTask {
                runtime_id: "test-runtime".into(),
                prompt: "write result.txt".into(),
            },
        },
        Postcondition::WorkspaceFileContents { path: "result.txt".into(), contents: "expected".into() },
    )
    .unwrap()
}

fn integration_action() -> ExecutableAction {
    ExecutableAction::new(
        "send",
        "Send a message",
        ApprovalScope::Action,
        Operation::Integration {
            account_id: "slack".into(),
            command: IntegrationCommand::SlackSendMessage { channel_id: "C1".into(), text: "hello channel".into() },
        },
        Postcondition::IntegrationResource { identifier: "C1".into(), expected_text: "hello channel".into() },
    )
    .unwrap()
}

async fn verify(
    workspace: &Path,
    approved: &ApprovedExecutableAction,
    result: &ActionExecutionResult,
) -> VerificationStatus {
    CompositeActionVerifier::new(workspace, None)
        .verify(approved, result, &ScreenContext::empty(), CancellationToken::new())
        .await
}

fn verified(status: &VerificationStatus) -> bool {
    matches!(status, VerificationStatus::Verified { .. })
}

fn unverified(status: &VerificationStatus) -> bool {
    matches!(status, VerificationStatus::Unverified { .. })
}

#[tokio::test]
async fn test_transform_verifies_through_workspace_read_back() {
    let workspace = tempfile::tempdir().unwrap();
    let action = transform(workspace.path());
    let approved = approve(&action);
    let result = WorkspaceFileRuntime::new(&url(workspace.path()))
        .execute_approved(&approved, &CancellationToken::new())
        .await
        .unwrap();

    let status = verify(workspace.path(), &approved, &result).await;
    assert!(verified(&status), "transform should verify, got {status:?}");
}

#[tokio::test]
async fn test_transform_without_receipt_is_unverified() {
    let workspace = tempfile::tempdir().unwrap();
    let action = transform(workspace.path());
    let approved = approve(&action);
    std::fs::write(workspace.path().join("out.txt"), "hello").unwrap();

    let status = verify(workspace.path(), &approved, &ActionExecutionResult::new(&action)).await;
    assert!(unverified(&status), "a transform without a bound receipt must not verify, got {status:?}");
}

#[tokio::test]
async fn test_shell_verifies_declared_workspace_result() {
    let workspace = tempfile::tempdir().unwrap();
    let action = shell_action(workspace.path());
    let approved = approve(&action);
    std::fs::write(workspace.path().join("result.txt"), "expected").unwrap();

    let status = verify(workspace.path(), &approved, &ActionExecutionResult::new(&action)).await;
    assert!(verified(&status), "shell postcondition should verify from the workspace, got {status:?}");
}

#[tokio::test]
async fn test_shell_without_produced_file_is_unverified() {
    let workspace = tempfile::tempdir().unwrap();
    let action = shell_action(workspace.path());
    let approved = approve(&action);

    let status = verify(workspace.path(), &approved, &ActionExecutionResult::new(&action)).await;
    assert!(unverified(&status), "process exit alone must not verify a shell action, got {status:?}");
}

#[tokio::test]
async fn test_computer_action_without_worker_is_unverified() {
    let workspace = tempfile::tempdir().unwrap();
    let action = ExecutableAction::new(
        "click",
        "Click a control",
        ApprovalScope::Plan,
        Operation::Computer {
            window: WindowIdentity::new("com.example.Editor", 4242, 1001, 7),
            command: ComputerCommand::Click(Selector::WindowPixels { x: 10.0, y: 10.0 }),
        },
        Postcondition::VisualChange { baseline_sha256: "a".repeat(64) },
    )
    .unwrap();
    let approved = approve(&action);

    let status = verify(workspace.path(), &approved, &ActionExecutionResult::new(&action)).await;
    assert!(unverified(&status), "a computer action with no window reader must not verify, got {status:?}");
}

#[tokio::test]
async fn test_integration_verifies_when_response_echoes_written_content() {
    let workspace = tempfile::tempdir().unwrap();
    let action = integration_action();
    let approved = approve(&action);
    let result = ActionExecutionResult::with_evidence(
        &action,
        Some(ActionExecutionEvidence::IntegrationResponse(br#"{"ok":true,"text":"hello channel"}"#.to_vec())),
        false,
    );

    let status = verify(workspace.path(), &approved, &result).await;
    assert!(verified(&status), "an echoed integration write should verify, got {status:?}");
}

#[tokio::test]
async fn test_integration_without_response_or_echo_is_unverified() {
    let workspace = tempfile::tempdir().unwrap();
    let action = integration_action();
    let approved = approve(&action);

    for result in [
        ActionExecutionResult::new(&action),
        ActionExecutionResult::with_evidence(
            &action,
            Some(ActionExecutionEvidence::IntegrationResponse(br#"{"ok":true}"#.to_vec())),
            false,
        ),
    ] {
        let status = verify(workspace.path(), &approved, &result).await;
        assert!(unverified(&status), "provider acceptance without an echoed write must not verify, got {status:?}");
    }
}

#[tokio::test]
async fn test_ask_user_answer_is_its_own_evidence() {
    let workspace = tempfile::tempdir().unwrap();
    let action = ExecutableAction::new(
        "ask",
        "Ask the user",
        ApprovalScope::Action,
        Operation::AskUser { prompt: "Continue?".into(), choices: vec!["Yes".into(), "No".into()] },
        Postcondition::Answered,
    )
    .unwrap();
    let approved = approve(&action);

    let status = verify(workspace.path(), &approved, &ActionExecutionResult::new(&action)).await;
    assert!(verified(&status), "an answered question should verify, got {status:?}");
}

#[tokio::test]
async fn test_mismatched_result_is_unverified() {
    let workspace = tempfile::tempdir().unwrap();
    let action = integration_action();
    let approved = approve(&action);
    let result = ActionExecutionResult::from_parts(ActionId::new("someone-else"), action.operation.clone());

    let status = verify(workspace.path(), &approved, &result).await;
    assert!(unverified(&status), "a result for another action must not verify, got {status:?}");
}
