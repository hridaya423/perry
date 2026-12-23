use std::path::{Path, PathBuf};
use std::sync::Arc;

use perry_core::PersistenceError;
use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_guide::codable::{compact, parse, pretty_sorted};
use perry_guide::task_coordinator::{TaskCoordinator, TaskCoordinatorError};
use perry_guide::task_error::TaskError;
use perry_guide::task_plan::TaskPlan;
use perry_guide::task_record::{TaskIntent, TaskLifecycleState, TaskRecord, TaskRecoveryDisposition};
use perry_guide::workspace_journal::{Attempt, CurrentAction};
use perry_platform::StdFileSystem;
use perry_platform::identity::{AnchoredFileSystem, SystemAnchoredFileSystem};
use perry_runtimes::do_supervisor::DoOutcome;
use perry_runtimes::execution_approval_grant::GrantScope;
use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
use perry_runtimes::execution_plan::{
    ComputerCommand, ExecutableAction, ExecutableIdentity, ExecutionPlan, ExecutionScope, FileTransform,
    IntegrationCommand, Operation, Postcondition, SandboxConfinement, SandboxedCommand, Selector, WindowIdentity,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::WorkspaceFileRuntime;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct Fixture {
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self { directory: tempfile::Builder::new().prefix("perry-task-coordinator-journal-").tempdir().unwrap() }
    }

    fn path(&self) -> &Path {
        self.directory.path()
    }

    fn subdirectory(&self, name: &str) -> PathBuf {
        let path = self.path().join(name);
        std::fs::create_dir(&path).unwrap();
        path
    }

    fn plan(&self) -> ExecutionPlan {
        make_plan(self.path(), 1, "coordinator-workspace-task")
    }
}

fn url(path: &Path) -> FileUrl {
    FileUrl::from_native(path, true)
}

fn runtime(path: &Path) -> WorkspaceFileRuntime {
    WorkspaceFileRuntime::new(&url(path))
}

fn make_plan(workspace: &Path, action_count: usize, task_id: &str) -> ExecutionPlan {
    let actions = (0..action_count)
        .map(|index| {
            let name = if index == 0 { "report".to_string() } else { format!("report-{index}") };
            ExecutableAction::new(
                if index == 0 { "write".to_string() } else { format!("write-{index}") },
                format!("Create {name}.txt"),
                ApprovalScope::Action,
                Operation::Transform {
                    workspace: url(workspace),
                    command: FileTransform::CreateUtf8File { path: format!("{name}.txt"), contents: name.clone() },
                },
                Postcondition::FileContents(name),
            )
            .unwrap()
        })
        .collect();
    ExecutionPlan::new(TaskId::new(task_id), "Create workspace reports", actions, [ExecutionScope::WorkspaceWrite])
        .unwrap()
}

fn make_action(
    id: &str,
    operation: Operation,
    postcondition: Postcondition,
    approval: ApprovalScope,
) -> ExecutableAction {
    ExecutableAction::new(id, format!("Test {id}"), approval, operation, postcondition).unwrap()
}

fn make_typed_plan(task_id: &str, action: ExecutableAction) -> ExecutionPlan {
    let scopes = action.operation.required_scopes();
    ExecutionPlan::new(TaskId::new(task_id), "Test typed action", vec![action], scopes).unwrap()
}

fn file_coordinator(file: &Path) -> TaskCoordinator {
    TaskCoordinator::with_file_system(
        TaskCoordinator::DEFAULT_MAXIMUM_TASKS,
        Some(file.to_path_buf()),
        Arc::new(StdFileSystem),
    )
}

fn cancel() -> CancellationToken {
    CancellationToken::new()
}

async fn approve(coordinator: &TaskCoordinator, id: &TaskId, revision: Uuid) -> Result<TaskRecord, TaskError> {
    coordinator.approve_workspace_action(id, revision, &cancel()).await
}

fn is_invalid_transition<T: std::fmt::Debug>(result: Result<T, TaskError>) -> bool {
    matches!(result, Err(TaskError::Coordinator(TaskCoordinatorError::InvalidTransition { .. })))
}

fn current_grant_id(record: &TaskRecord) -> Option<Uuid> {
    record.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).map(|c| c.attempt().grant.id)
}

fn is_prepared(record: &TaskRecord) -> bool {
    matches!(record.workspace_journal.as_ref().and_then(|j| j.current.as_ref()), Some(CurrentAction::Prepared(_)))
}

fn completed_count(record: Option<&TaskRecord>) -> Option<usize> {
    record.and_then(|r| r.workspace_journal.as_ref()).map(|j| j.completed.len())
}

fn edit_stored_grant(
    source: &Path,
    target: &Path,
    phase: &str,
    edit: impl FnOnce(&mut serde_json::Map<String, Value>),
) {
    let mut envelope = parse(&std::fs::read(source).unwrap()).unwrap();
    let grant = envelope["tasks"][0]["workspaceJournal"]["current"][phase]["_0"]["grant"].as_object_mut().unwrap();
    edit(grant);
    std::fs::write(target, pretty_sorted(&envelope)).unwrap();
}

fn identity(path: &Path) -> (u64, u64) {
    let identity = SystemAnchoredFileSystem.identity(path).unwrap();
    (identity.device, identity.inode)
}

#[tokio::test]
async fn test_cancellation_rejects_stale_revision_before_clearing_prepared_action() {
    let fixture = Fixture::new();
    let coordinator = TaskCoordinator::in_directory(fixture.path());
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued.id, queued.revision).await.unwrap();

    assert!(
        is_invalid_transition(coordinator.request_cancellation(&queued.id, Some(queued.revision))),
        "A stale cancellation notification was accepted"
    );

    let unchanged = coordinator.record(&queued.id).unwrap();
    assert_eq!(unchanged.revision, prepared.revision);
    assert!(!unchanged.cancellation_requested());
    assert!(unchanged.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_some());

    let cancelled = coordinator.request_cancellation(&queued.id, Some(prepared.revision)).unwrap();
    assert!(cancelled.cancellation_requested());
    assert!(cancelled.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_none());
    assert!(cancelled.workspace_journal.as_ref().is_some_and(|j| j.completed.is_empty()));
    assert!(!cancelled.can_report_workspace_task());
}

#[tokio::test]
async fn test_legacy_prepared_grant_without_expiry_requires_reapproval_before_dispatch() {
    let fixture = Fixture::new();
    let file = fixture.path().join("tasks.json");
    let source = file_coordinator(&file);
    let plan = fixture.plan();
    let queued = source.enqueue_executable(plan.clone()).unwrap();
    let prepared = approve(&source, &queued.id, queued.revision).await.unwrap();

    edit_stored_grant(&file, &file, "prepared", |grant| {
        grant.remove("expiresAt");
        grant.insert("issuedAt".into(), json!(0));
    });

    let restored = file_coordinator(&file);
    let stale = restored.record(plan.task_id()).unwrap();
    assert_eq!(stale.recovery_disposition, TaskRecoveryDisposition::StaleLegacyApproval);
    assert!(stale.requires_reconciliation());
    assert!(!stale.can_resume_workspace_task());
    assert!(stale.workspace_action_to_approve().is_some());

    assert!(
        is_invalid_transition(restored.begin_workspace_dispatch(plan.task_id(), stale.revision)),
        "A stale legacy grant was dispatched"
    );

    let reapproved = approve(&restored, plan.task_id(), stale.revision).await.unwrap();
    assert_eq!(reapproved.recovery_disposition, TaskRecoveryDisposition::Current);
    assert!(!reapproved.requires_reconciliation());
    assert!(reapproved.can_resume_workspace_task());
    assert_ne!(current_grant_id(&reapproved), current_grant_id(&prepared));
}

#[tokio::test]
async fn test_expired_modern_prepared_grant_cannot_dispatch_or_call_executor_before_reapproval() {
    let fixture = Fixture::new();
    let file = fixture.path().join("tasks.json");
    let workspace = fixture.subdirectory("workspace");
    let source = file_coordinator(&file);
    let plan = make_plan(&workspace, 1, "expired-modern-grant");
    let queued = source.enqueue_executable(plan.clone()).unwrap();
    let prepared = approve(&source, &queued.id, queued.revision).await.unwrap();

    edit_stored_grant(&file, &file, "prepared", |grant| {
        grant.insert("issuedAt".into(), json!(0));
        grant.insert("expiresAt".into(), json!(60));
    });

    let restored = file_coordinator(&file);
    let stale = restored.record(plan.task_id()).unwrap();
    assert_eq!(stale.recovery_disposition, TaskRecoveryDisposition::StaleLegacyApproval);
    assert!(stale.requires_reconciliation());
    assert!(stale.workspace_action_to_approve().is_some());

    assert!(
        is_invalid_transition(
            restored.execute_workspace_action(plan.task_id(), stale.revision, &runtime(&workspace), &cancel()).await
        ),
        "An expired modern grant was dispatched"
    );

    let retained = restored.record(plan.task_id()).unwrap();
    assert!(is_prepared(&retained), "Expired grant changed the journal to a dispatched phase");
    assert!(!workspace.join("report.txt").exists());
    let reapproved = approve(&restored, plan.task_id(), retained.revision).await.unwrap();
    assert_eq!(reapproved.recovery_disposition, TaskRecoveryDisposition::Current);
    assert!(!reapproved.requires_reconciliation());
    assert_ne!(current_grant_id(&reapproved), current_grant_id(&prepared));
}

#[tokio::test]
async fn test_restored_backup_dominates_expired_grant_until_explicit_reconciliation() {
    let fixture = Fixture::new();
    let file = fixture.path().join("tasks.json");
    let source = file_coordinator(&file);
    let plan = make_plan(fixture.path(), 1, "backup-expired-grant");
    let queued = source.enqueue_executable(plan.clone()).unwrap();
    let prepared = approve(&source, &queued.id, queued.revision).await.unwrap();
    source.pause(&queued.id, Some(prepared.revision)).unwrap();
    std::fs::write(&file, "corrupt-primary").unwrap();

    let restored = file_coordinator(&file);
    let restored_record = restored.record(plan.task_id()).unwrap();
    assert_eq!(restored_record.recovery_disposition, TaskRecoveryDisposition::RestoredBackup);

    edit_stored_grant(&file, &file, "prepared", |grant| {
        grant.insert("issuedAt".into(), json!(0));
        grant.insert("expiresAt".into(), json!(60));
    });

    let reloaded = file_coordinator(&file);
    let blocked = reloaded.record(plan.task_id()).unwrap();
    assert_eq!(blocked.recovery_disposition, TaskRecoveryDisposition::RestoredBackup);
    assert!(blocked.requires_reconciliation());
    assert!(blocked.workspace_action_to_approve().is_none());

    assert!(
        is_invalid_transition(approve(&reloaded, plan.task_id(), blocked.revision).await),
        "Reapproval cleared a backup recovery barrier"
    );
    assert!(
        is_invalid_transition(reloaded.begin_workspace_dispatch(plan.task_id(), blocked.revision)),
        "A backup-recovered action was dispatched"
    );
    let retained = reloaded.record(plan.task_id()).unwrap();
    assert_eq!(retained.recovery_disposition, TaskRecoveryDisposition::RestoredBackup);
    assert!(is_prepared(&retained), "Backup recovery changed the prepared journal before reconciliation");

    let reconciled = reloaded.reconcile_workspace_action(plan.task_id(), blocked.revision).unwrap();
    assert_eq!(reconciled.recovery_disposition, TaskRecoveryDisposition::Current);
    assert!(!reconciled.requires_reconciliation());
    assert!(reconciled.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_none());
    assert!(reconciled.workspace_action_to_approve().is_some());

    let reapproved = approve(&reloaded, plan.task_id(), reconciled.revision).await.unwrap();
    assert_eq!(reapproved.recovery_disposition, TaskRecoveryDisposition::Current);
    assert!(reapproved.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_some());
}

#[tokio::test]
async fn test_partial_cancellation_reports_prefix_then_removes_only_after_finish() {
    let fixture = Fixture::new();
    let workspace = fixture.subdirectory("workspace");
    let plan = make_plan(&workspace, 2, "coordinator-workspace-task");
    let coordinator = TaskCoordinator::in_directory(fixture.path());
    let queued = coordinator.enqueue_executable(plan).unwrap();
    let first_prepared = approve(&coordinator, &queued.id, queued.revision).await.unwrap();
    let partial = coordinator
        .execute_workspace_action(&queued.id, first_prepared.revision, &runtime(&workspace), &cancel())
        .await
        .unwrap();
    let second_prepared = approve(&coordinator, &queued.id, partial.revision).await.unwrap();
    let cancelled = coordinator.request_cancellation(&queued.id, Some(second_prepared.revision)).unwrap();

    assert_eq!(completed_count(Some(&cancelled)), Some(1));
    assert!(cancelled.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_none());
    assert!(cancelled.can_report_workspace_task());
    assert!(cancelled.can_resume_workspace_task());

    let outcome = coordinator.workspace_report_outcome(&queued.id, cancelled.revision).unwrap();
    assert_eq!(outcome, DoOutcome::Blocked { reason: "user cancelled the task".into() });
    assert!(coordinator.record(&queued.id).is_some());

    let finished = coordinator.finish_workspace_task(&queued.id, cancelled.revision).unwrap();
    assert_eq!(finished, outcome);
    let terminal = coordinator.record(&queued.id);
    assert_eq!(terminal.as_ref().map(|r| r.state), Some(TaskLifecycleState::Blocked));
    assert!(terminal.as_ref().is_some_and(TaskRecord::is_terminal));
    assert_eq!(completed_count(terminal.as_ref()), Some(1));
    let reloaded = TaskCoordinator::in_directory(fixture.path());
    let persisted = reloaded.record(&queued.id);
    assert_eq!(persisted.as_ref().map(|r| r.state), Some(TaskLifecycleState::Blocked));
    assert_eq!(completed_count(persisted.as_ref()), Some(1));
    reloaded.remove(&queued.id).unwrap();
    assert!(reloaded.records().is_empty());
}

#[tokio::test]
async fn test_full_prefix_report_requires_explicit_finish_and_persists_v5_journal() {
    let fixture = Fixture::new();
    let coordinator = TaskCoordinator::in_directory(fixture.path());
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued.id, queued.revision).await.unwrap();
    let completed = coordinator
        .execute_workspace_action(&queued.id, prepared.revision, &runtime(fixture.path()), &cancel())
        .await
        .unwrap();

    assert!(completed.can_report_workspace_task());
    assert!(completed.can_resume_workspace_task());
    let envelope = parse(&std::fs::read(fixture.path().join("tasks.json")).unwrap()).unwrap();
    assert_eq!(envelope["version"].as_i64(), Some(5));

    let outcome = coordinator.workspace_report_outcome(&queued.id, completed.revision).unwrap();
    assert_eq!(outcome, DoOutcome::Completed { steps_run: 1 });
    assert!(coordinator.record(&queued.id).is_some());
    let finished = coordinator.finish_workspace_task(&queued.id, completed.revision).unwrap();
    assert_eq!(finished, outcome);
    let terminal = coordinator.record(&queued.id);
    assert_eq!(terminal.as_ref().map(|r| r.state), Some(TaskLifecycleState::Completed));
    assert!(terminal.as_ref().is_some_and(TaskRecord::is_terminal));
    assert_eq!(completed_count(terminal.as_ref()), Some(1));
}

#[tokio::test]
async fn test_version_four_running_verified_record_migrates_to_completed_prefix() {
    let fixture = Fixture::new();
    let workspace = fixture.subdirectory("workspace");
    let plan = make_plan(&workspace, 2, "coordinator-workspace-task");
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(plan.actions()[0].id.clone())).unwrap();
    let receipt = runtime(&workspace)
        .execute_with_registry(&plan, &plan.actions()[0].id, grant.id, &registry, &cancel())
        .await
        .unwrap();
    let attempt = Attempt::new(0, grant);
    let task = json!({
        "id": plan.task_id().raw_value(),
        "revision": perry_core::uuid_string(Uuid::new_v4()),
        "planKind": "executable",
        "executionPlan": plan.to_json(),
        "state": "running",
        "nextStepIndex": 1,
        "intent": "none",
        "recoveryDisposition": "current",
        "workspaceJournal": {"verified": {"_0": attempt.to_json(), "_1": receipt.to_json().unwrap()}},
    });
    let file = fixture.path().join("tasks.json");
    std::fs::write(&file, compact(&json!({"version": 4, "tasks": [task]}))).unwrap();

    let coordinator = file_coordinator(&file);
    let loaded = coordinator.record(plan.task_id()).unwrap();
    assert_eq!(loaded.state, TaskLifecycleState::Running);
    assert_eq!(loaded.checkpoint.next_step_index, 1);
    assert_eq!(completed_count(Some(&loaded)), Some(1));
    assert!(loaded.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_none());

    coordinator.recover_interrupted_runs().unwrap();
    let recovered = coordinator.record(plan.task_id()).unwrap();
    assert_eq!(recovered.state, TaskLifecycleState::Paused);
    assert_eq!(recovered.intent, TaskIntent::Pause);
    assert_eq!(completed_count(Some(&recovered)), Some(1));
}

#[tokio::test]
async fn test_malformed_dispatched_plan_scope_is_rejected_before_record_adoption() {
    let fixture = Fixture::new();
    let source_directory = fixture.subdirectory("source");
    let target_directory = fixture.subdirectory("target");
    let workspace = source_directory.join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let plan = make_plan(&workspace, 1, "coordinator-workspace-task");
    let source_file = source_directory.join("tasks.json");
    let source = file_coordinator(&source_file);
    let queued = source.enqueue_executable(plan).unwrap();
    let prepared = approve(&source, &queued.id, queued.revision).await.unwrap();
    source.begin_workspace_dispatch(&queued.id, prepared.revision).unwrap();

    let target_file = target_directory.join("tasks.json");
    edit_stored_grant(&source_file, &target_file, "dispatched", |grant| {
        grant.insert("scope".into(), json!({"plan": {}}));
    });

    let restored = file_coordinator(&target_file);
    assert!(restored.records().is_empty());
    assert!(!target_file.exists());
    assert!(
        matches!(restored.last_persistence_error(), Some(PersistenceError::RecoveredCorruptFile { .. })),
        "Malformed dispatched grant was adopted"
    );
}

fn computer_operation(bundle_id: &str) -> Operation {
    Operation::Computer {
        window: WindowIdentity::new(bundle_id, 1, 1, 1),
        command: ComputerCommand::Click(Selector::AccessibilityId("save".into())),
    }
}

#[tokio::test]
async fn test_unsupported_typed_actions_are_rejected_before_any_store_mutation() {
    let fixture = Fixture::new();
    let executable = ExecutableIdentity::new(FileUrl::from_path("/usr/bin/true", false), "1", "a".repeat(64));
    let oversized = "x".repeat(WorkspaceFileRuntime::MAXIMUM_FILE_CREATION_BYTES + 1);
    let directory = url(fixture.path());
    let plans = [
        make_typed_plan(
            "unsupported-computer",
            make_action(
                "computer-action",
                computer_operation("com.example.App"),
                Postcondition::ElementValue("saved".into()),
                ApprovalScope::Action,
            ),
        ),
        make_typed_plan(
            "unsupported-integration",
            make_action(
                "integration-action",
                Operation::Integration {
                    account_id: "slack".into(),
                    command: IntegrationCommand::SlackSendMessage { channel_id: "C123".into(), text: "hello".into() },
                },
                Postcondition::IntegrationResource { identifier: "message".into(), expected_text: "hello".into() },
                ApprovalScope::Action,
            ),
        ),
        make_typed_plan(
            "unsupported-shell",
            make_action(
                "shell-action",
                Operation::Shell {
                    workspace: directory.clone(),
                    executable,
                    confinement: SandboxConfinement::WorkspaceReadOnly,
                    command: SandboxedCommand::RegisteredCommand { arguments: vec!["true".into()] },
                },
                Postcondition::WorkspaceFileContents { path: "output.txt".into(), contents: String::new() },
                ApprovalScope::Action,
            ),
        ),
        make_typed_plan(
            "unsupported-plan-approval",
            make_action(
                "plan-approved-action",
                Operation::Transform {
                    workspace: directory.clone(),
                    command: FileTransform::CreateUtf8File { path: "plan.txt".into(), contents: "hello".into() },
                },
                Postcondition::FileContents("hello".into()),
                ApprovalScope::Plan,
            ),
        ),
        make_typed_plan(
            "unsupported-large-file",
            make_action(
                "large-file-action",
                Operation::Transform {
                    workspace: directory,
                    command: FileTransform::CreateUtf8File { path: "large.txt".into(), contents: oversized.clone() },
                },
                Postcondition::FileContents(oversized),
                ApprovalScope::Action,
            ),
        ),
    ];

    for (index, plan) in plans.into_iter().enumerate() {
        let case_directory = fixture.subdirectory(&format!("unsupported-{index}"));
        let file = case_directory.join("tasks.json");
        let coordinator = file_coordinator(&file);
        let action_id = plan.actions()[0].id.clone();

        match coordinator.enqueue_executable(plan) {
            Err(TaskError::Coordinator(TaskCoordinatorError::UnsupportedExecutableAction {
                action_id: rejected,
                reason,
            })) => {
                assert_eq!(rejected, action_id);
                assert!(!reason.is_empty());
            }
            other => panic!("Unexpected enqueue result: {other:?}"),
        }

        assert!(coordinator.records().is_empty());
        assert!(!file.exists());
    }
}

#[tokio::test]
async fn test_unsupported_later_typed_action_is_rejected_before_any_store_mutation() {
    let fixture = Fixture::new();
    let first = make_action(
        "first-file",
        Operation::Transform {
            workspace: url(fixture.path()),
            command: FileTransform::CreateUtf8File { path: "first.txt".into(), contents: "first".into() },
        },
        Postcondition::FileContents("first".into()),
        ApprovalScope::Action,
    );
    let later = make_action(
        "later-computer",
        computer_operation("com.apple.TextEdit"),
        Postcondition::ElementValue("saved".into()),
        ApprovalScope::Action,
    );
    let plan = ExecutionPlan::new(
        TaskId::new("unsupported-later-action"),
        "Create a file and folder",
        vec![first, later.clone()],
        [ExecutionScope::WorkspaceWrite, ExecutionScope::ComputerControl],
    )
    .unwrap();
    let file = fixture.path().join("later-action-tasks.json");
    let coordinator = file_coordinator(&file);

    match coordinator.enqueue_executable(plan) {
        Err(TaskError::Coordinator(TaskCoordinatorError::UnsupportedExecutableAction { action_id, .. })) => {
            assert_eq!(action_id, later.id);
        }
        other => panic!("Unexpected enqueue result: {other:?}"),
    }

    assert!(coordinator.records().is_empty());
    assert!(!file.exists());
}

#[tokio::test]
async fn test_multi_create_typed_plan_enqueues_as_one_queued_record() {
    let fixture = Fixture::new();
    let plan = make_plan(fixture.path(), 3, "multi-create");
    let file = fixture.path().join("multi-create-tasks.json");
    let coordinator = file_coordinator(&file);

    let record = coordinator.enqueue_executable(plan.clone()).unwrap();

    let ids = |plan: &ExecutionPlan| plan.actions().iter().map(|a| a.id.clone()).collect::<Vec<_>>();
    let TaskPlan::Executable(stored) = &record.plan else { panic!("Typed plan was not retained") };
    assert_eq!(ids(stored), ids(&plan));
    assert_eq!(record.workspace_action_to_approve().map(|a| a.id.clone()), Some(plan.actions()[0].id.clone()));
    assert!(file.exists());
    let reloaded = file_coordinator(&file).record(plan.task_id()).unwrap();
    let TaskPlan::Executable(reloaded_plan) = &reloaded.plan else {
        panic!("Reloaded typed plan changed representation");
    };
    assert_eq!(ids(reloaded_plan), ids(&plan));
}

#[tokio::test]
async fn test_directory_creation_completes_through_durable_approval_and_execution() {
    let fixture = Fixture::new();
    let action = make_action(
        "mkdir",
        Operation::Transform {
            workspace: url(fixture.path()),
            command: FileTransform::CreateDirectory { path: "reports".into() },
        },
        Postcondition::DirectoryExists,
        ApprovalScope::Action,
    );
    let plan = make_typed_plan("durable-directory", action);
    let file = fixture.path().join("durable-directory-tasks.json");
    let coordinator = file_coordinator(&file);
    let queued = coordinator.enqueue_executable(plan.clone()).unwrap();

    let approved = approve(&coordinator, plan.task_id(), queued.revision).await.unwrap();
    let executed = coordinator
        .execute_workspace_action(plan.task_id(), approved.revision, &runtime(fixture.path()), &cancel())
        .await
        .unwrap();

    assert!(fixture.path().join("reports").exists());
    assert_eq!(executed.checkpoint.next_step_index, 1);
    assert!(executed.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_none());
    assert_eq!(completed_count(Some(&executed)), Some(1));

    let restored = file_coordinator(&file).record(plan.task_id()).unwrap();
    assert_eq!(restored.checkpoint.next_step_index, 1);
    let receipt = &restored.workspace_journal.as_ref().unwrap().completed[0].receipt;
    assert_eq!(receipt.path(), "reports");
    assert_eq!(receipt.byte_count(), 0);
}

#[tokio::test]
async fn test_rename_completes_through_durable_approval_and_execution() {
    let fixture = Fixture::new();
    let source = fixture.path().join("source.txt");
    std::fs::write(&source, "source").unwrap();
    let (device, inode) = identity(&source);
    let action = make_action(
        "rename",
        Operation::Transform {
            workspace: url(fixture.path()),
            command: FileTransform::Rename { path: "source.txt".into(), destination: "renamed.txt".into() },
        },
        Postcondition::RenamedItem { device, inode },
        ApprovalScope::Action,
    );
    let plan = make_typed_plan("durable-rename", action);
    let file = fixture.path().join("durable-rename-tasks.json");
    let coordinator = file_coordinator(&file);
    let queued = coordinator.enqueue_executable(plan.clone()).unwrap();
    let approved = approve(&coordinator, plan.task_id(), queued.revision).await.unwrap();

    let executed = coordinator
        .execute_workspace_action(plan.task_id(), approved.revision, &runtime(fixture.path()), &cancel())
        .await
        .unwrap();

    assert!(!source.exists());
    assert_eq!(std::fs::read(fixture.path().join("renamed.txt")).unwrap(), b"source");
    let receipt_path = |record: &TaskRecord| {
        record.workspace_journal.as_ref().and_then(|j| j.completed.first()).map(|c| c.receipt.path().to_string())
    };
    assert_eq!(receipt_path(&executed).as_deref(), Some("renamed.txt"));
    let loaded = file_coordinator(&file).record(plan.task_id()).unwrap();
    assert_eq!(receipt_path(&loaded).as_deref(), Some("renamed.txt"));
}

#[tokio::test]
async fn test_trash_approval_persists_without_dispatching_the_effect() {
    let fixture = Fixture::new();
    let source = fixture.path().join("obsolete.txt");
    std::fs::write(&source, "obsolete").unwrap();
    let (device, inode) = identity(&source);
    let action = make_action(
        "trash",
        Operation::Transform {
            workspace: url(fixture.path()),
            command: FileTransform::MoveToTrash { path: "obsolete.txt".into() },
        },
        Postcondition::TrashedItem { device, inode },
        ApprovalScope::Action,
    );
    let plan = make_typed_plan("durable-trash-approval", action);
    let file = fixture.path().join("durable-trash-approval.json");
    let coordinator = file_coordinator(&file);
    let queued = coordinator.enqueue_executable(plan.clone()).unwrap();

    let approved = approve(&coordinator, plan.task_id(), queued.revision).await.unwrap();

    assert!(is_prepared(&approved), "Trash approval was not persisted as prepared");
    assert_eq!(std::fs::read(&source).unwrap(), b"obsolete");
    let loaded = file_coordinator(&file).record(plan.task_id()).unwrap();
    assert!(is_prepared(&loaded), "Prepared trash approval did not survive relaunch");
}

#[tokio::test]
async fn test_stored_unsupported_typed_plan_remains_available_for_inspection() {
    let fixture = Fixture::new();
    let plan = make_typed_plan(
        "stored-unsupported",
        make_action(
            "stored-computer",
            computer_operation("com.apple.TextEdit"),
            Postcondition::ElementValue("saved".into()),
            ApprovalScope::Action,
        ),
    );
    let file = fixture.path().join("stored-unsupported-tasks.json");
    let task = json!({
        "id": plan.task_id().raw_value(),
        "revision": perry_core::uuid_string(Uuid::new_v4()),
        "planKind": "executable",
        "executionPlan": plan.to_json(),
        "state": "queued",
        "nextStepIndex": 0,
        "intent": "none",
        "recoveryDisposition": "current",
    });
    let original = pretty_sorted(&json!({"version": 5, "tasks": [task]}));
    std::fs::write(&file, &original).unwrap();

    let coordinator = file_coordinator(&file);
    let record = coordinator.record(plan.task_id()).unwrap();
    let TaskPlan::Executable(stored) = &record.plan else {
        panic!("Stored typed plan was not retained for inspection")
    };
    let ids = |plan: &ExecutionPlan| plan.actions().iter().map(|a| a.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(stored), ids(&plan));
    assert_eq!(std::fs::read(&file).unwrap(), original);
}

fn edit_stored_task(file: &Path, edit: impl FnOnce(&mut serde_json::Map<String, Value>)) {
    let mut envelope = parse(&std::fs::read(file).unwrap()).unwrap();
    edit(envelope["tasks"][0].as_object_mut().unwrap());
    std::fs::write(file, pretty_sorted(&envelope)).unwrap();
}

fn assert_rejected_on_load(file: &Path, message: &str) {
    let restored = file_coordinator(file);
    assert!(restored.records().is_empty(), "{message}");
    assert!(
        matches!(restored.last_persistence_error(), Some(PersistenceError::RecoveredCorruptFile { .. })),
        "{message}"
    );
}

async fn dispatched_store(fixture: &Fixture) -> PathBuf {
    let workspace = fixture.subdirectory("workspace");
    let file = fixture.subdirectory("source").join("tasks.json");
    let source = file_coordinator(&file);
    let queued = source.enqueue_executable(make_plan(&workspace, 2, "journal-binding")).unwrap();
    let prepared = approve(&source, &queued.id, queued.revision).await.unwrap();
    source.begin_workspace_dispatch(&queued.id, prepared.revision).unwrap();
    assert_eq!(file_coordinator(&file).records().len(), 1);
    file
}

#[tokio::test]
async fn journal_grant_for_another_plan_digest_is_rejected_on_load() {
    let fixture = Fixture::new();
    let source = dispatched_store(&fixture).await;
    let file = fixture.subdirectory("target").join("tasks.json");
    edit_stored_grant(&source, &file, "dispatched", |grant| {
        let digest = grant["planDigest"].as_str().unwrap();
        let flipped = if digest.starts_with('0') { "1" } else { "0" };
        grant.insert("planDigest".into(), json!(format!("{flipped}{}", &digest[1..])));
    });
    assert_rejected_on_load(&file, "A grant for another plan digest was adopted");
}

#[tokio::test]
async fn journal_grant_for_another_action_is_rejected_on_load() {
    let fixture = Fixture::new();
    let workspace = fixture.subdirectory("workspace");
    let source = fixture.subdirectory("source").join("tasks.json");
    let coordinator = file_coordinator(&source);
    let queued = coordinator.enqueue_executable(make_plan(&workspace, 2, "journal-binding")).unwrap();
    approve(&coordinator, &queued.id, queued.revision).await.unwrap();
    assert_eq!(file_coordinator(&source).records().len(), 1);
    let file = fixture.subdirectory("target").join("tasks.json");
    edit_stored_grant(&source, &file, "prepared", |grant| {
        grant.insert("scope".into(), json!({"action": {"_0": "write-1"}}));
    });
    assert_rejected_on_load(&file, "A grant for another action was adopted");
}

#[tokio::test]
async fn verified_receipt_for_another_plan_digest_is_rejected_on_load() {
    let fixture = Fixture::new();
    let workspace = fixture.subdirectory("workspace");
    let plan = make_plan(&workspace, 2, "coordinator-workspace-task");
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(plan.actions()[0].id.clone())).unwrap();
    let receipt = runtime(&workspace)
        .execute_with_registry(&plan, &plan.actions()[0].id, grant.id, &registry, &cancel())
        .await
        .unwrap();
    let attempt = Attempt::new(0, grant);
    let store = |receipt_json: Value, file: &Path| {
        let task = json!({
            "id": plan.task_id().raw_value(),
            "revision": perry_core::uuid_string(Uuid::new_v4()),
            "planKind": "executable",
            "executionPlan": plan.to_json(),
            "state": "running",
            "nextStepIndex": 1,
            "intent": "none",
            "recoveryDisposition": "current",
            "workspaceJournal": {"verified": {"_0": attempt.to_json(), "_1": receipt_json}},
        });
        std::fs::write(file, compact(&json!({"version": 4, "tasks": [task]}))).unwrap();
    };
    let good = fixture.subdirectory("good").join("tasks.json");
    store(receipt.to_json().unwrap(), &good);
    assert_eq!(file_coordinator(&good).records().len(), 1);

    let mut tampered = receipt.to_json().unwrap();
    let digest = tampered["planDigest"].as_str().unwrap().to_owned();
    let flipped = if digest.starts_with('0') { "1" } else { "0" };
    tampered["planDigest"] = json!(format!("{flipped}{}", &digest[1..]));
    let bad = fixture.subdirectory("bad").join("tasks.json");
    store(tampered, &bad);
    assert_rejected_on_load(&bad, "A receipt from another plan digest was adopted as proof");
}

#[tokio::test]
async fn restored_backup_without_a_current_attempt_cannot_be_approved_before_reconciliation() {
    let fixture = Fixture::new();
    let file = fixture.path().join("tasks.json");
    let source = file_coordinator(&file);
    let plan = make_plan(fixture.path(), 1, "backup-no-attempt");
    let queued = source.enqueue_executable(plan.clone()).unwrap();
    source.pause(&queued.id, Some(queued.revision)).unwrap();
    std::fs::write(&file, "corrupt-primary").unwrap();

    let restored = file_coordinator(&file);
    let record = restored.record(plan.task_id()).unwrap();
    assert_eq!(record.recovery_disposition, TaskRecoveryDisposition::RestoredBackup);
    assert!(record.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_none());

    assert!(
        is_invalid_transition(approve(&restored, plan.task_id(), record.revision).await),
        "A backup-recovered task was approved without reconciliation"
    );
    let unchanged = restored.record(plan.task_id()).unwrap();
    assert_eq!(unchanged.revision, record.revision);
    assert!(unchanged.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_none());
}

#[tokio::test]
async fn paused_task_without_a_pause_intent_never_dispatches() {
    let fixture = Fixture::new();
    let file = fixture.path().join("tasks.json");
    let source = file_coordinator(&file);
    let plan = make_plan(fixture.path(), 1, "paused-intent");
    let queued = source.enqueue_executable(plan.clone()).unwrap();
    let prepared = approve(&source, &queued.id, queued.revision).await.unwrap();
    source.pause(&queued.id, Some(prepared.revision)).unwrap();
    let pristine = std::fs::read(&file).unwrap();

    let paused = file_coordinator(&file).record(plan.task_id()).unwrap();
    assert_eq!((paused.state, paused.intent), (TaskLifecycleState::Paused, TaskIntent::Pause));
    assert!(file_coordinator(&file).begin_workspace_dispatch(plan.task_id(), paused.revision).is_ok());

    std::fs::write(&file, &pristine).unwrap();
    edit_stored_task(&file, |task| {
        task.insert("intent".into(), json!("none"));
    });
    let normalized = file_coordinator(&file).record(plan.task_id()).unwrap();
    assert_eq!((normalized.state, normalized.intent), (TaskLifecycleState::Paused, TaskIntent::Pause));

    std::fs::write(&file, &pristine).unwrap();
    edit_stored_task(&file, |task| {
        task.insert("intent".into(), json!("cancel"));
    });
    let loaded = file_coordinator(&file);
    let record = loaded.record(plan.task_id()).unwrap();
    assert_eq!((record.state, record.intent), (TaskLifecycleState::Paused, TaskIntent::Cancel));
    assert!(is_prepared(&record));
    assert!(
        is_invalid_transition(loaded.begin_workspace_dispatch(plan.task_id(), record.revision)),
        "A paused task with a cancel intent was dispatched"
    );
}

#[test]
fn test_a_queued_file_task_names_the_file_and_contents_it_asks_to_create() {
    let fixture = Fixture::new();
    let workspace = fixture.subdirectory("workspace");
    let coordinator = file_coordinator(&fixture.path().join("tasks.json"));
    let queued = coordinator.enqueue_executable(make_plan(&workspace, 2, "names-the-file")).unwrap();
    let (path, contents) = queued.file_to_approve().unwrap();
    assert_eq!(std::path::Path::new(&path), workspace.join("report.txt"));
    assert_eq!(contents, "report");

    let rename = make_action(
        "rename",
        Operation::Transform {
            workspace: url(&workspace),
            command: FileTransform::Rename { path: "a.txt".into(), destination: "b.txt".into() },
        },
        Postcondition::RenamedItem { device: 1, inode: 1 },
        ApprovalScope::Action,
    );
    let renaming = coordinator.enqueue_executable(make_typed_plan("renames-a-file", rename)).unwrap();
    assert!(renaming.workspace_action_to_approve().is_some());
    assert_eq!(renaming.file_to_approve(), None);
}
