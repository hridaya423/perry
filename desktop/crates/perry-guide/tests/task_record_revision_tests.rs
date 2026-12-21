use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_guide::task_coordinator::{TaskCoordinator, TaskCoordinatorError};
use perry_guide::task_error::TaskError;
use perry_guide::task_record::TaskLifecycleState;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use tokio_util::sync::CancellationToken;

fn make_plan(task_id: &str) -> ExecutionPlan {
    let workspace = FileUrl::from_native(&std::env::temp_dir(), true);
    let action = ExecutableAction::new(
        "write",
        "Write report",
        ApprovalScope::Action,
        Operation::Transform {
            workspace,
            command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: "original".into() },
        },
        Postcondition::FileContents("original".into()),
    )
    .unwrap();
    ExecutionPlan::new(
        TaskId::new(task_id),
        "Write the original report",
        vec![action],
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap()
}

fn is_invalid_transition(error: &TaskError) -> bool {
    matches!(error, TaskError::Coordinator(TaskCoordinatorError::InvalidTransition { .. }))
}

#[tokio::test]
async fn test_reused_task_id_does_not_accept_an_old_launch_request() {
    let coordinator = TaskCoordinator::new(TaskCoordinator::DEFAULT_MAXIMUM_TASKS, None);
    let original = coordinator.enqueue_executable(make_plan("same-id")).unwrap();
    coordinator.cancel(&original.id, "user cancelled the task").unwrap();
    let replacement = coordinator.enqueue_executable(make_plan("same-id")).unwrap();

    assert_ne!(original.revision, replacement.revision);
    let error = coordinator
        .approve_workspace_action(&original.id, original.revision, &CancellationToken::new())
        .await
        .expect_err("A stale revision must not approve a replaced task");
    assert!(is_invalid_transition(&error), "expected invalidTransition, got {error:?}");
    let retained = coordinator.record(&original.id).unwrap();
    assert_eq!(retained.revision, replacement.revision);
    assert_eq!(retained.state, TaskLifecycleState::Queued);
}

#[tokio::test]
async fn test_mutation_identity_survives_relaunch_and_changes_on_pause() {
    let directory = tempfile::Builder::new().prefix("perry-task-revision-").tempdir().unwrap();
    let coordinator = TaskCoordinator::in_directory(directory.path());
    let queued = coordinator.enqueue_executable(make_plan("task")).unwrap();
    let approved =
        coordinator.approve_workspace_action(&queued.id, queued.revision, &CancellationToken::new()).await.unwrap();
    assert_ne!(queued.revision, approved.revision);

    let restored = TaskCoordinator::in_directory(directory.path());
    let persisted = restored.record(&queued.id).unwrap();
    assert_eq!(persisted.revision, approved.revision);
    let paused = restored.pause(&queued.id, Some(approved.revision)).unwrap();
    assert_ne!(paused.revision, approved.revision);
    let error =
        restored.pause(&queued.id, Some(approved.revision)).expect_err("A stale revision must not mutate the record");
    assert!(is_invalid_transition(&error), "expected invalidTransition, got {error:?}");
}
