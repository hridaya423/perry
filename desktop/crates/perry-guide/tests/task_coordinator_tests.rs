use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use perry_core::PersistenceError;
use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_guide::codable::compact;
use perry_guide::task_coordinator::{TaskCoordinator, TaskCoordinatorError};
use perry_guide::task_error::TaskError;
use perry_guide::task_plan::TaskPlan;
use perry_guide::task_record::{TaskIntent, TaskLifecycleState, TaskRecord, TaskRecoveryDisposition};
use perry_platform::StdFileSystem;
use perry_runtimes::do_supervisor::DoOutcome;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::WorkspaceFileRuntime;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

struct Fixture {
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self { directory: tempfile::Builder::new().prefix("perry-task-coordinator-tests-").tempdir().unwrap() }
    }

    fn path(&self) -> &Path {
        self.directory.path()
    }

    fn tasks_file(&self) -> PathBuf {
        self.path().join("tasks.json")
    }

    fn backup_file(&self) -> PathBuf {
        self.path().join("tasks.json.backup")
    }

    fn plan(&self, task_id: &str) -> ExecutionPlan {
        self.plan_with_goal(task_id, "demo task")
    }

    fn plan_with_goal(&self, task_id: &str, goal: &str) -> ExecutionPlan {
        let action = ExecutableAction::new(
            "write",
            "Write report",
            ApprovalScope::Action,
            Operation::Transform {
                workspace: FileUrl::from_native(self.path(), true),
                command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: "contents".into() },
            },
            Postcondition::FileContents("contents".into()),
        )
        .unwrap();
        ExecutionPlan::new(TaskId::new(task_id), goal, vec![action], [ExecutionScope::WorkspaceWrite]).unwrap()
    }

    fn files(&self) -> BTreeSet<String> {
        std::fs::read_dir(self.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
    }
}

fn file_coordinator(max_tasks: usize, file: &Path) -> TaskCoordinator {
    TaskCoordinator::with_file_system(max_tasks, Some(file.to_path_buf()), Arc::new(StdFileSystem))
}

fn ids(records: &[TaskRecord]) -> Vec<TaskId> {
    records.iter().map(|record| record.id.clone()).collect()
}

fn coordinator_error(error: TaskError) -> TaskCoordinatorError {
    match error {
        TaskError::Coordinator(error) => error,
        other => panic!("expected a coordinator error, got {other:?}"),
    }
}

fn is_persistence_failed(result: Result<TaskRecord, TaskError>) -> bool {
    matches!(result, Err(TaskError::Coordinator(TaskCoordinatorError::PersistenceFailed(_))))
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn cancel() -> CancellationToken {
    CancellationToken::new()
}

#[test]
fn test_enqueue_persists_typed_record_and_rejects_duplicate_id() {
    let fixture = Fixture::new();
    let coordinator = TaskCoordinator::new(2, Some(fixture.path()));
    let id = TaskId::new("rename-notes");
    let plan = fixture.plan_with_goal("rename-notes", "rename notes");

    let record = coordinator.enqueue_executable(plan.clone()).unwrap();

    assert_eq!(record.id, id);
    let TaskPlan::Executable(stored) = &record.plan else { panic!("Typed enqueue changed plan representation") };
    assert_eq!(stored.canonical_data(), plan.canonical_data());
    assert_eq!(record.state, TaskLifecycleState::Queued);
    assert_eq!(record.checkpoint.next_step_index, 0);
    assert_eq!(record.intent, TaskIntent::None);
    assert_eq!(ids(&coordinator.records()), std::slice::from_ref(&id));

    let second_id = TaskId::new("rename-settings");
    coordinator.enqueue_executable(fixture.plan_with_goal("rename-settings", "rename settings")).unwrap();
    assert_eq!(ids(&coordinator.records()), [id.clone(), second_id]);

    match coordinator_error(
        coordinator.enqueue_executable(plan).expect_err("expected duplicate task ID to be rejected"),
    ) {
        TaskCoordinatorError::DuplicateId(duplicate) => assert_eq!(duplicate, id),
        other => panic!("expected duplicateID, got {other:?}"),
    }

    let reloaded = TaskCoordinator::in_directory(fixture.path());
    assert_eq!(reloaded.record(&id), Some(record));
}

#[tokio::test]
async fn test_approval_survives_reload_and_paused_task_stays_resumable() {
    let fixture = Fixture::new();
    let id = TaskId::new("organize-files");
    let coordinator = TaskCoordinator::in_directory(fixture.path());
    let queued = coordinator.enqueue_executable(fixture.plan_with_goal("organize-files", "organize files")).unwrap();

    let approved = coordinator.approve_workspace_action(&id, queued.revision, &cancel()).await.unwrap();
    assert_eq!(approved.state, TaskLifecycleState::Ready);
    assert!(approved.can_start_automatically());

    let reloaded = TaskCoordinator::in_directory(fixture.path());
    let listed = reloaded.record(&id);
    assert_eq!(listed.as_ref().map(|r| r.revision), Some(approved.revision));
    assert!(listed.is_some_and(|r| r.can_resume_workspace_task()));

    let paused = reloaded.pause(&id, Some(approved.revision)).unwrap();
    assert_eq!(paused.state, TaskLifecycleState::Paused);
    assert!(paused.pause_requested());
    assert!(paused.can_resume_workspace_task());
}

#[test]
fn test_capacity_is_bounded_until_terminal_cleanup() {
    let fixture = Fixture::new();
    let coordinator = TaskCoordinator::new(1, Some(fixture.path()));
    let first_id = TaskId::new("first");
    let second_id = TaskId::new("second");

    coordinator.enqueue_executable(fixture.plan("first")).unwrap();

    let error = coordinator
        .enqueue_executable(fixture.plan("second"))
        .expect_err("expected the coordinator capacity to be enforced");
    assert_eq!(coordinator_error(error), TaskCoordinatorError::CapacityReached);

    coordinator.cancel(&first_id, "user cancelled the task").unwrap();
    coordinator.enqueue_executable(fixture.plan("second")).unwrap();
    assert_eq!(ids(&coordinator.records()), [second_id]);
}

#[test]
fn test_terminal_cleanup_removes_task_from_disk() {
    let fixture = Fixture::new();
    let id = TaskId::new("delete-after-finish");
    let coordinator = TaskCoordinator::in_directory(fixture.path());
    coordinator.enqueue_executable(fixture.plan("delete-after-finish")).unwrap();
    let requested = coordinator.request_cancellation(&id, None).unwrap();
    assert!(requested.cancellation_requested());

    let requested_record = TaskCoordinator::in_directory(fixture.path()).record(&id);
    assert!(requested_record.as_ref().is_some_and(TaskRecord::cancellation_requested));
    assert!(!requested_record.is_some_and(|r| r.can_resume_workspace_task()));

    let outcome = coordinator.finish_cancellation(&id, "user cancelled the task", None).unwrap();
    assert_eq!(outcome, DoOutcome::Blocked { reason: "user cancelled the task".into() });
    assert_eq!(coordinator.record(&id), None);

    assert!(TaskCoordinator::in_directory(fixture.path()).records().is_empty());
}

#[test]
fn test_corrupt_file_is_quarantined_and_can_be_replaced() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    let corrupt = b"{ not valid json".to_vec();
    std::fs::write(&file, &corrupt).unwrap();

    let coordinator = TaskCoordinator::in_directory(fixture.path());
    assert!(coordinator.records().is_empty());

    let issue = coordinator.last_persistence_error();
    let Some(PersistenceError::RecoveredCorruptFile { path, quarantine_path, .. }) = issue else {
        panic!("expected corrupt task recovery, got {issue:?}");
    };
    assert_eq!(path, path_string(&file));
    assert!(!file.exists());
    assert_eq!(std::fs::read(&quarantine_path).unwrap(), corrupt);

    let id = TaskId::new("recovered");
    coordinator.enqueue_executable(fixture.plan_with_goal("recovered", "recover")).unwrap();
    assert_eq!(coordinator.last_persistence_error(), None);

    assert_eq!(ids(&TaskCoordinator::in_directory(fixture.path()).records()), [id]);
}

#[test]
fn test_interrupted_write_is_quarantined_without_loading_partial_envelope() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    let coordinator = TaskCoordinator::with_file(&file);
    coordinator.enqueue_executable(fixture.plan("interrupted-write")).unwrap();

    let persisted = std::fs::read(&file).unwrap();
    let interrupted = persisted[..(persisted.len() / 2).max(1)].to_vec();
    std::fs::write(&file, &interrupted).unwrap();

    let reloaded = TaskCoordinator::with_file(&file);
    assert!(reloaded.records().is_empty());

    let issue = reloaded.last_persistence_error();
    let Some(PersistenceError::RecoveredCorruptFile { path, quarantine_path, .. }) = issue else {
        panic!("expected interrupted write recovery, got {issue:?}");
    };
    assert_eq!(path, path_string(&file));
    assert!(!file.exists());
    assert_eq!(std::fs::read(&quarantine_path).unwrap(), interrupted);

    reloaded.enqueue_executable(fixture.plan("after-interrupted-write")).unwrap();
    assert_eq!(ids(&reloaded.records()), [TaskId::new("after-interrupted-write")]);
}

#[tokio::test]
async fn test_corrupt_primary_restores_the_last_valid_task_backup() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    let backup = fixture.backup_file();
    let id = TaskId::new("recover-from-backup");
    let coordinator = TaskCoordinator::with_file(&file);
    let queued = coordinator.enqueue_executable(fixture.plan("recover-from-backup")).unwrap();
    coordinator.approve_workspace_action(&id, queued.revision, &cancel()).await.unwrap();
    let backup_data = std::fs::read(&backup).unwrap();
    let corrupt = b"truncated-primary".to_vec();
    std::fs::write(&file, &corrupt).unwrap();

    let recovered = TaskCoordinator::with_file(&file);

    let records = recovered.records();
    assert_eq!(ids(&records), [id]);
    assert_eq!(records.first().map(|r| r.recovery_disposition), Some(TaskRecoveryDisposition::RestoredBackup));
    assert_eq!(std::fs::read(&backup).unwrap(), backup_data);
    let Some(PersistenceError::RecoveredCorruptFile { quarantine_path, .. }) = recovered.last_persistence_error()
    else {
        panic!("expected primary corruption to remain visible");
    };
    assert_eq!(std::fs::read(&quarantine_path).unwrap(), corrupt);
}

#[tokio::test]
async fn test_restored_backup_rejects_execution_until_explicit_reconciliation() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    let id = TaskId::new("stale-approval");
    let coordinator = TaskCoordinator::with_file(&file);
    let queued = coordinator.enqueue_executable(fixture.plan("stale-approval")).unwrap();
    let approved = coordinator.approve_workspace_action(&id, queued.revision, &cancel()).await.unwrap();
    coordinator.pause(&id, Some(approved.revision)).unwrap();
    std::fs::write(&file, "lost-approved-dispatch").unwrap();
    let restored = TaskCoordinator::with_file(&file);
    let restored_record = restored.record(&id).unwrap();
    let revision = restored_record.revision;
    assert_eq!(restored_record.recovery_disposition, TaskRecoveryDisposition::RestoredBackup);
    assert!(!restored_record.can_resume_workspace_task());

    let runtime = WorkspaceFileRuntime::new(&FileUrl::from_native(fixture.path(), true));
    let error = restored
        .execute_workspace_action(&id, revision, &runtime, &cancel())
        .await
        .expect_err("A stale backup must not authorize replay");
    assert!(coordinator_error(error).is_invalid_transition());
    let error = restored
        .approve_workspace_action(&id, revision, &cancel())
        .await
        .expect_err("A stale backup must not reapprove without reconciliation");
    assert!(coordinator_error(error).is_invalid_transition());

    let reconciled = restored.reconcile_workspace_action(&id, revision).unwrap();
    assert!(!reconciled.requires_reconciliation());
    assert!(reconciled.workspace_action_to_approve().is_some());
    assert!(!reconciled.can_start_automatically());

    restored.cancel(&id, "user cancelled the task").unwrap();
    assert!(restored.records().is_empty());
    let fresh = restored.enqueue_executable(fixture.plan("fresh")).unwrap();
    assert_eq!(fresh.state, TaskLifecycleState::Queued);
}

#[test]
fn test_retired_plan_records_are_dropped_and_the_rest_load() {
    let fixture = Fixture::new();
    let kept = fixture.plan("kept");
    let mut retired = TaskRecord::new_executable(fixture.plan("retired")).to_json().unwrap();
    let object = retired.as_object_mut().unwrap();
    object.insert("planKind".into(), json!("legacy"));
    object.insert("goal".into(), json!("retired goal"));
    object.insert(
        "steps".into(),
        json!([{"id": "step-1", "kind": "highlight", "summary": "retired step", "payload": {}}]),
    );
    object.remove("executionPlan");
    let kept_record = TaskRecord::new_executable(kept).to_json().unwrap();
    for version in [1, 2, 5] {
        let file = fixture.path().join(format!("version-{version}.json"));
        let tasks: Vec<Value> =
            if version == 5 { vec![retired.clone(), kept_record.clone()] } else { vec![retired.clone()] };
        std::fs::write(&file, compact(&json!({"version": version, "tasks": tasks}))).unwrap();

        let coordinator = TaskCoordinator::with_file(&file);

        let expected = if version == 5 { vec![TaskId::new("kept")] } else { Vec::new() };
        assert_eq!(ids(&coordinator.records()), expected);
        assert_eq!(coordinator.last_persistence_error(), None);
    }
}

const FUTURE: &str = r#"{"version":9001,"tasks":[],"futureField":"preserve"}"#;

#[test]
fn test_unsupported_primary_preserves_both_files_and_blocks_replacement() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    let original = TaskCoordinator::with_file(&file);
    let queued = original.enqueue_executable(fixture.plan("old")).unwrap();
    original.pause(&TaskId::new("old"), Some(queued.revision)).unwrap();
    let backup = std::fs::read(fixture.backup_file()).unwrap();
    std::fs::write(&file, FUTURE).unwrap();

    let restored = TaskCoordinator::with_file(&file);
    assert!(restored.records().is_empty());
    assert!(
        is_persistence_failed(restored.enqueue_executable(fixture.plan("replacement"))),
        "Unsupported task data was overwritten"
    );
    assert_eq!(std::fs::read(&file).unwrap(), FUTURE.as_bytes());
    assert_eq!(std::fs::read(fixture.backup_file()).unwrap(), backup);
    assert_eq!(fixture.files(), BTreeSet::from(["tasks.json".to_string(), "tasks.json.backup".to_string()]));
}

#[test]
fn test_unsupported_backup_with_missing_primary_blocks_new_store_creation() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    std::fs::write(fixture.backup_file(), FUTURE).unwrap();
    let restored = TaskCoordinator::with_file(&file);
    assert!(
        is_persistence_failed(restored.enqueue_executable(fixture.plan("replacement"))),
        "Missing primary bypassed the unsupported backup protection"
    );
    assert!(!file.exists());
    assert_eq!(std::fs::read(fixture.backup_file()).unwrap(), FUTURE.as_bytes());
    assert_eq!(fixture.files(), BTreeSet::from(["tasks.json.backup".to_string()]));
}

#[test]
fn test_unsupported_backup_beside_valid_primary_is_not_overwritten() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    let original = TaskCoordinator::with_file(&file);
    original.enqueue_executable(fixture.plan("old")).unwrap();
    let primary = std::fs::read(&file).unwrap();
    std::fs::write(fixture.backup_file(), FUTURE).unwrap();
    let restored = TaskCoordinator::with_file(&file);
    assert!(
        is_persistence_failed(restored.enqueue_executable(fixture.plan("replacement"))),
        "A valid primary allowed destruction of an unsupported backup"
    );
    assert_eq!(std::fs::read(&file).unwrap(), primary);
    assert_eq!(std::fs::read(fixture.backup_file()).unwrap(), FUTURE.as_bytes());
    assert_eq!(ids(&restored.records()), [TaskId::new("old")]);
}

#[test]
fn test_malformed_backup_beside_valid_primary_is_not_overwritten() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    let original = TaskCoordinator::with_file(&file);
    original.enqueue_executable(fixture.plan("old")).unwrap();
    let primary = std::fs::read(&file).unwrap();
    let malformed = r#"{"version":4,"tasks":[{"id":"recoverable-task","state":"running"}]}"#;
    std::fs::write(fixture.backup_file(), malformed).unwrap();
    let restored = TaskCoordinator::with_file(&file);
    assert!(
        is_persistence_failed(restored.enqueue_executable(fixture.plan("replacement"))),
        "A valid primary allowed destruction of a malformed backup"
    );
    assert_eq!(std::fs::read(&file).unwrap(), primary);
    assert_eq!(std::fs::read(fixture.backup_file()).unwrap(), malformed.as_bytes());
    assert_eq!(ids(&restored.records()), [TaskId::new("old")]);
}

#[test]
fn test_lower_task_limit_does_not_invalidate_larger_historical_backup() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    let original = file_coordinator(2, &file);
    original.enqueue_executable(fixture.plan("kept")).unwrap();
    original.enqueue_executable(fixture.plan("finished")).unwrap();
    original.cancel(&TaskId::new("finished"), "user cancelled the task").unwrap();

    let reduced = file_coordinator(1, &file);
    let kept = reduced.record(&TaskId::new("kept")).unwrap();
    reduced.pause(&TaskId::new("kept"), Some(kept.revision)).unwrap();
    let reloaded = file_coordinator(1, &file);
    let record = reloaded.record(&TaskId::new("kept"));
    assert_eq!(record.as_ref().map(|r| r.state), Some(TaskLifecycleState::Paused));
    assert_eq!(record.map(|r| r.intent), Some(TaskIntent::Pause));
    let error =
        reloaded.enqueue_executable(fixture.plan("over-limit")).expect_err("The current task limit was not enforced");
    assert_eq!(coordinator_error(error), TaskCoordinatorError::CapacityReached);
}

#[test]
fn test_missing_primary_retains_backup_tasks_for_inspection() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    let coordinator = TaskCoordinator::with_file(&file);
    let queued = coordinator.enqueue_executable(fixture.plan("retained")).unwrap();
    coordinator.pause(&TaskId::new("retained"), Some(queued.revision)).unwrap();
    std::fs::remove_file(&file).unwrap();
    let reloaded = TaskCoordinator::with_file(&file);
    let records = reloaded.records();
    assert_eq!(ids(&records), [TaskId::new("retained")]);
    assert_eq!(records.first().map(|r| r.recovery_disposition), Some(TaskRecoveryDisposition::RestoredBackup));
    assert!(!records.first().is_some_and(TaskRecord::can_resume_workspace_task));
    assert!(file.exists());
}

#[tokio::test]
async fn test_recover_interrupted_run_moves_only_running_record_to_paused() {
    let fixture = Fixture::new();
    let id = TaskId::new("interrupted");
    let coordinator = TaskCoordinator::in_directory(fixture.path());
    let queued = coordinator.enqueue_executable(fixture.plan("interrupted")).unwrap();
    let approved = coordinator.approve_workspace_action(&id, queued.revision, &cancel()).await.unwrap();
    coordinator.begin_workspace_dispatch(&id, approved.revision).unwrap();

    let reloaded = TaskCoordinator::in_directory(fixture.path());
    let recovered = reloaded.recover_interrupted_runs().unwrap();

    assert_eq!(recovered.first().map(|r| r.state), Some(TaskLifecycleState::Paused));
    assert_eq!(recovered.first().map(|r| r.intent), Some(TaskIntent::Pause));
}

#[tokio::test]
async fn test_cancellation_intent_survives_recovery_and_cannot_resume() {
    let fixture = Fixture::new();
    let id = TaskId::new("cancelled");
    let coordinator = TaskCoordinator::in_directory(fixture.path());
    let queued = coordinator.enqueue_executable(fixture.plan("cancelled")).unwrap();
    let approved = coordinator.approve_workspace_action(&id, queued.revision, &cancel()).await.unwrap();
    coordinator.begin_workspace_dispatch(&id, approved.revision).unwrap();
    coordinator.request_cancellation(&id, None).unwrap();

    let reloaded = TaskCoordinator::in_directory(fixture.path());
    reloaded.recover_interrupted_runs().unwrap();

    let recovered = reloaded.record(&id).unwrap();
    assert_eq!(recovered.state, TaskLifecycleState::Paused);
    assert!(recovered.cancellation_requested());
    assert!(!recovered.can_resume_workspace_task());
    assert!(!recovered.can_start_automatically());
}

#[test]
fn test_pause_persistence_failure_is_returned_and_state_stays_unchanged() {
    let fixture = Fixture::new();
    let file = fixture.tasks_file();
    let coordinator = TaskCoordinator::with_file(&file);
    let id = TaskId::new("persistence");
    let queued = coordinator.enqueue_executable(fixture.plan("persistence")).unwrap();

    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir_all(&file).unwrap();

    let result = coordinator.pause(&id, Some(queued.revision));
    assert!(is_persistence_failed(result.clone()), "expected persistence failure, got {result:?}");
    let Some(PersistenceError::WriteFailed { path, .. }) = coordinator.last_persistence_error() else {
        panic!("expected a surfaced write failure");
    };
    assert_eq!(path, path_string(&file));
    let unchanged = coordinator.record(&id).unwrap();
    assert_eq!(unchanged.state, TaskLifecycleState::Queued);
    assert_eq!(unchanged.checkpoint.next_step_index, 0);
}
