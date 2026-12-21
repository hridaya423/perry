use std::path::{Path, PathBuf};

use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_guide::codable::compact;
use perry_guide::task_coordinator::{TaskCoordinator, TaskCoordinatorError};
use perry_guide::task_error::TaskError;
use perry_guide::task_plan::TaskPlan;
use perry_guide::task_record::{TaskIntent, TaskLifecycleState, TaskRecord, TaskRecoveryDisposition};
use perry_guide::workspace_journal::{CurrentAction, WorkspaceActionJournal};
use perry_runtimes::RuntimeError;
use perry_runtimes::do_supervisor::DoOutcome;
use perry_runtimes::execution_approval_grant::GrantScope;
use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::WorkspaceFileRuntime;
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const CONTENTS: &str = "  e\u{301}\r\n\t🍐\n  ";

struct Fixture {
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self { directory: tempfile::Builder::new().prefix("perry-workspace-journal-").tempdir().unwrap() }
    }

    fn path(&self) -> &Path {
        self.directory.path()
    }

    fn workspace(&self) -> FileUrl {
        FileUrl::from_native(self.path(), true)
    }

    fn output(&self) -> PathBuf {
        self.path().join("report.txt")
    }

    fn coordinator(&self) -> TaskCoordinator {
        TaskCoordinator::in_directory(self.path())
    }

    fn runtime(&self) -> WorkspaceFileRuntime {
        WorkspaceFileRuntime::new(&self.workspace())
    }

    fn write_action(&self, id: &str, summary: &str, path: &str, contents: &str) -> ExecutableAction {
        ExecutableAction::new(
            id,
            summary,
            ApprovalScope::Action,
            Operation::Transform {
                workspace: self.workspace(),
                command: FileTransform::CreateUtf8File { path: path.into(), contents: contents.into() },
            },
            Postcondition::FileContents(contents.into()),
        )
        .unwrap()
    }

    fn plan(&self) -> ExecutionPlan {
        let action = self.write_action("write", "Write report", "report.txt", CONTENTS);
        ExecutionPlan::new(TaskId::new("task"), "Write report", vec![action], [ExecutionScope::WorkspaceWrite]).unwrap()
    }

    fn break_store(&self) {
        let store = self.path().join("tasks.json");
        std::fs::rename(&store, self.path().join("tasks.saved")).unwrap();
        std::fs::create_dir(&store).unwrap();
    }

    async fn execute(&self, coordinator: &TaskCoordinator, record: &TaskRecord) -> Result<TaskRecord, TaskError> {
        coordinator.execute_workspace_action(&record.id, record.revision, &self.runtime(), &cancel()).await
    }
}

fn cancel() -> CancellationToken {
    CancellationToken::new()
}

async fn approve(coordinator: &TaskCoordinator, record: &TaskRecord) -> TaskRecord {
    coordinator.approve_workspace_action(&record.id, record.revision, &cancel()).await.unwrap()
}

fn is_invalid_transition<T: std::fmt::Debug>(result: Result<T, TaskError>) -> bool {
    matches!(result, Err(TaskError::Coordinator(TaskCoordinatorError::InvalidTransition { .. })))
}

fn is_persistence_failed<T: std::fmt::Debug>(result: Result<T, TaskError>) -> bool {
    matches!(result, Err(TaskError::Coordinator(TaskCoordinatorError::PersistenceFailed(_))))
}

#[tokio::test]
async fn test_saved_approval_survives_relaunch_and_verified_receipt_is_persisted() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    assert_eq!(prepared.state, TaskLifecycleState::Ready);
    assert!(prepared.can_start_automatically());
    let Some(CurrentAction::Prepared(approved)) = prepared.workspace_journal.as_ref().and_then(|j| j.current.clone())
    else {
        panic!("Approval was not journaled");
    };
    assert!(!fixture.output().exists());

    let restored = fixture.coordinator();
    let retained = restored.record(&queued.id).unwrap();
    assert!(retained.can_start_automatically());
    let TaskPlan::Executable(restored_plan) = &retained.plan else { panic!("Stored workspace plan changed operation") };
    let Operation::Transform { workspace: restored_workspace, .. } = &restored_plan.actions()[0].operation else {
        panic!("Stored workspace plan changed operation");
    };
    assert_eq!(restored_workspace.standardized_path(), fixture.workspace().standardized_path());
    let verified = fixture.execute(&restored, &retained).await.unwrap();
    let completed =
        verified.workspace_journal.as_ref().and_then(|j| j.completed.first()).expect("Receipt was not journaled");
    let attempt = completed.attempt.clone();
    let receipt = completed.receipt.clone();
    assert_eq!(attempt.id, approved.id);
    assert_eq!(attempt.grant.id, approved.grant.id);
    assert_eq!(receipt.action_id.raw_value(), "write");
    assert_eq!(verified.checkpoint.next_step_index, 1);
    assert!(!verified.requires_reconciliation());
    assert_eq!(std::fs::read(fixture.output()).unwrap(), CONTENTS.as_bytes());
    let final_record = fixture.coordinator().record(&queued.id);
    let persisted = final_record
        .as_ref()
        .and_then(|r| r.workspace_journal.as_ref())
        .and_then(|j| j.completed.first())
        .expect("Verified journal did not survive relaunch");
    assert_eq!(persisted.attempt.id, attempt.id);
    assert_eq!(persisted.receipt, receipt);
}

#[tokio::test]
async fn test_cancelled_approval_does_not_authorize_queued_work() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let token = CancellationToken::new();
    token.cancel();
    let result = coordinator.approve_workspace_action(&queued.id, queued.revision, &token).await;
    assert!(result.as_ref().is_err_and(TaskError::is_cancelled), "Cancelled approval authorized an action: {result:?}");
    let retained = coordinator.record(&queued.id).unwrap();
    assert_eq!(retained.revision, queued.revision);
    assert!(retained.workspace_journal.is_none());
    assert!(!retained.can_start_automatically());
    assert!(!fixture.output().exists());
}

#[tokio::test]
async fn test_version_four_partial_plan_retains_first_receipt_without_executing_second_action() {
    let fixture = Fixture::new();
    let first = fixture.plan().actions()[0].clone();
    let second = fixture.write_action("write-second", "Write second report", "second.txt", "second");
    let plan = ExecutionPlan::new(
        TaskId::new("partial-v4"),
        "Write two reports",
        vec![first.clone(), second],
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap();
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(first.id.clone())).unwrap();
    let receipt =
        fixture.runtime().execute_with_registry(&plan, &first.id, grant.id, &registry, &cancel()).await.unwrap();
    let attempt_id = Uuid::new_v4();
    let revision = Uuid::new_v4();
    let record = json!({
        "id": "partial-v4", "revision": perry_core::uuid_string(revision), "planKind": "executable",
        "executionPlan": plan.to_json(),
        "state": "paused", "nextStepIndex": 1, "intent": "pause", "recoveryDisposition": "current",
        "workspaceJournal": {"verified": {
            "_0": {"id": perry_core::uuid_string(attempt_id), "actionIndex": 0, "grant": grant.to_json()},
            "_1": receipt.to_json().unwrap(),
        }},
    });
    let original = compact(&json!({"version": 4, "tasks": [record]}));
    let store = fixture.path().join("tasks.json");
    std::fs::write(&store, &original).unwrap();

    let coordinator = fixture.coordinator();
    let retained = coordinator.record(plan.task_id()).unwrap();
    assert_eq!(retained.revision, revision);
    assert_eq!(retained.checkpoint.next_step_index, 1);
    assert_eq!(retained.intent, TaskIntent::Pause);
    let completed = retained
        .workspace_journal
        .as_ref()
        .and_then(|j| j.completed.first())
        .expect("The first action's receipt was lost");
    assert_eq!(completed.attempt.id, attempt_id);
    assert_eq!(completed.attempt.grant.id, grant.id);
    assert_eq!(completed.receipt, receipt);
    assert_eq!(std::fs::read(&store).unwrap(), original);
    assert_eq!(std::fs::read(fixture.output()).unwrap(), CONTENTS.as_bytes());
    assert!(!fixture.path().join("second.txt").exists());
}

#[tokio::test]
async fn test_paused_approval_survives_relaunch_without_automatic_retry() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    assert!(!queued.can_start_automatically());
    approve(&coordinator, &queued).await;
    let paused = coordinator.pause(&queued.id, None).unwrap();
    assert!(!paused.can_start_automatically());
    assert!(paused.can_resume_workspace_task());

    let restored = fixture.coordinator();
    let retained = restored.record(&queued.id).unwrap();
    assert_eq!(retained.state, TaskLifecycleState::Paused);
    assert!(!retained.can_start_automatically());
    assert!(retained.can_resume_workspace_task());
    assert!(!fixture.output().exists());

    let verified = fixture.execute(&restored, &retained).await.unwrap();
    assert_eq!(verified.state, TaskLifecycleState::Paused);
    assert_eq!(verified.intent, TaskIntent::Pause);
    assert!(!verified.can_start_automatically());
    assert_eq!(std::fs::read(fixture.output()).unwrap(), CONTENTS.as_bytes());
}

#[tokio::test]
async fn test_paused_dispatch_survives_relaunch_without_replay_and_cancellation_retains_uncertainty() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    let paused = coordinator.pause(&queued.id, Some(prepared.revision)).unwrap();
    let dispatched = coordinator.begin_workspace_dispatch(&queued.id, paused.revision).unwrap();
    assert_eq!(dispatched.state, TaskLifecycleState::Paused);
    assert_eq!(dispatched.intent, TaskIntent::Pause);
    assert!(dispatched.requires_reconciliation());
    assert!(!dispatched.can_start_automatically());
    assert!(!dispatched.can_resume_workspace_task());

    let restored = fixture.coordinator();
    let retained = restored.record(&queued.id).unwrap();
    assert_eq!(retained.state, TaskLifecycleState::Paused);
    assert_eq!(retained.intent, TaskIntent::Pause);
    assert!(retained.requires_reconciliation());
    assert!(!retained.can_start_automatically());
    assert!(!retained.can_resume_workspace_task());
    assert!(
        is_invalid_transition(fixture.execute(&restored, &retained).await),
        "A restored dispatched action must not replay"
    );
    assert!(!fixture.output().exists());

    let outcome = restored.cancel(&retained.id, "cancelled").unwrap();
    assert_eq!(outcome, DoOutcome::Blocked { reason: "cancelled".into() });
    let cancelled = fixture.coordinator().record(&retained.id).unwrap();
    assert_eq!(cancelled.state, TaskLifecycleState::Paused);
    assert_eq!(cancelled.intent, TaskIntent::Cancel);
    assert!(cancelled.requires_reconciliation());
    assert!(!cancelled.can_start_automatically());
    assert!(!cancelled.can_resume_workspace_task());
    assert!(
        matches!(cancelled.workspace_journal.and_then(|j| j.current), Some(CurrentAction::Dispatched(_))),
        "Cancellation discarded uncertainty"
    );
    assert!(!fixture.output().exists());
}

#[tokio::test]
async fn test_crash_after_dispatch_requires_inspection_and_cancellation_preserves_uncertainty() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    let dispatched = coordinator.begin_workspace_dispatch(&queued.id, prepared.revision).unwrap();
    assert!(dispatched.requires_reconciliation());
    std::fs::write(fixture.output(), CONTENTS).unwrap();

    let restored = fixture.coordinator();
    restored.recover_interrupted_runs().unwrap();
    let uncertain = restored.record(&queued.id).unwrap();
    assert!(is_invalid_transition(fixture.execute(&restored, &uncertain).await), "An uncertain action must not replay");
    restored.request_cancellation(&queued.id, None).unwrap();
    restored.finish_cancellation(&queued.id, "cancelled", None).unwrap();
    let retained = restored.record(&queued.id);
    assert!(retained.as_ref().is_some_and(TaskRecord::requires_reconciliation));
    assert!(
        matches!(
            retained.and_then(|r| r.workspace_journal).and_then(|j| j.current),
            Some(CurrentAction::Dispatched(_))
        ),
        "Uncertain journal was discarded"
    );
    assert_eq!(std::fs::read(fixture.output()).unwrap(), CONTENTS.as_bytes());
}

#[tokio::test]
async fn test_failed_action_does_not_requeue_or_block_another_approved_task_after_relaunch() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let first = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let first_approved = approve(&coordinator, &first).await;
    let action = fixture.write_action("second-write", "Write second file", "second.txt", "second");
    let second_plan =
        ExecutionPlan::new(TaskId::new("second"), "Write second file", vec![action], [ExecutionScope::WorkspaceWrite])
            .unwrap();
    let second = coordinator.enqueue_executable(second_plan).unwrap();
    approve(&coordinator, &second).await;
    std::fs::write(fixture.output(), "existing").unwrap();
    let result = fixture.execute(&coordinator, &first_approved).await;
    assert!(
        matches!(result, Err(TaskError::Runtime(RuntimeError::Execution(_)))),
        "Existing file was overwritten: {result:?}"
    );

    let restored = fixture.coordinator();
    let records = restored.recover_interrupted_runs().unwrap();
    let candidates: Vec<&TaskRecord> = records.iter().filter(|r| r.can_start_automatically()).collect();
    let candidate_ids: Vec<&TaskId> = candidates.iter().map(|r| &r.id).collect();
    assert_eq!(candidate_ids, [&second.id]);
    let failed = records.iter().find(|r| r.id == first.id).unwrap();
    assert_eq!(failed.state, TaskLifecycleState::Paused);
    assert!(failed.requires_reconciliation());
    let candidate = candidates[0];
    fixture.execute(&restored, candidate).await.unwrap();
    assert_eq!(std::fs::read(fixture.output()).unwrap(), b"existing");
    assert_eq!(std::fs::read(fixture.path().join("second.txt")).unwrap(), b"second");
}

#[tokio::test]
async fn test_duplicate_dispatch_callbacks_perform_one_file_creation() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    let runtime = fixture.runtime();
    let (token_a, token_b) = (cancel(), cancel());
    let (a, b) = tokio::join!(
        coordinator.execute_workspace_action(&prepared.id, prepared.revision, &runtime, &token_a),
        coordinator.execute_workspace_action(&prepared.id, prepared.revision, &runtime, &token_b),
    );
    let mut successes = 0;
    for result in [a, b] {
        match result {
            Ok(_) => successes += 1,
            Err(TaskError::Coordinator(TaskCoordinatorError::InvalidTransition { .. })) => {}
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }
    assert_eq!(successes, 1);
    assert_eq!(std::fs::read(fixture.output()).unwrap(), CONTENTS.as_bytes());
}

#[tokio::test]
async fn test_cancelled_approval_cannot_dispatch_after_relaunch() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    approve(&coordinator, &queued).await;
    coordinator.request_cancellation(&queued.id, None).unwrap();
    let restored = fixture.coordinator();
    let cancelled = restored.record(&queued.id).unwrap();
    assert!(
        is_invalid_transition(fixture.execute(&restored, &cancelled).await),
        "Cancelled approval must not dispatch"
    );
    assert!(!fixture.output().exists());
}

#[tokio::test]
async fn test_dispatch_persistence_failure_prevents_file_creation() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    fixture.break_store();
    assert!(
        is_persistence_failed(fixture.execute(&coordinator, &prepared).await),
        "Failed dispatch persistence must prevent execution"
    );
    assert_eq!(coordinator.record(&queued.id).map(|r| r.revision), Some(prepared.revision));
    assert!(!fixture.output().exists());
}

#[tokio::test]
async fn test_completion_requires_current_verified_receipt_and_remains_durable() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    assert!(
        is_invalid_transition(coordinator.finish_workspace_task(&queued.id, queued.revision)),
        "Unverified task completed"
    );
    let prepared = approve(&coordinator, &queued).await;
    let verified = fixture.execute(&coordinator, &prepared).await.unwrap();
    assert!(
        is_invalid_transition(coordinator.finish_workspace_task(&queued.id, prepared.revision)),
        "Stale task revision completed"
    );
    let restored = fixture.coordinator();
    let outcome = restored.finish_workspace_task(&queued.id, verified.revision).unwrap();
    assert_eq!(outcome, DoOutcome::Completed { steps_run: 1 });
    let terminal = fixture.coordinator().record(&queued.id);
    assert_eq!(terminal.as_ref().map(|r| r.state), Some(TaskLifecycleState::Completed));
    assert_eq!(terminal.and_then(|r| r.workspace_journal).map(|j| j.completed.len()), Some(1));
    assert_eq!(std::fs::read(fixture.output()).unwrap(), CONTENTS.as_bytes());
}

#[test]
fn test_original_single_phase_journal_format_still_decodes() {
    let fixture = Fixture::new();
    let plan = fixture.plan();
    let registry = ExecutionApprovalRegistry::new();
    let grant = registry.issue(&plan, GrantScope::Action(plan.actions()[0].id.clone())).unwrap();
    let attempt_id = Uuid::new_v4();
    let attempt = json!({"id": perry_core::uuid_string(attempt_id), "actionIndex": 0, "grant": grant.to_json()});
    for phase in ["prepared", "dispatched"] {
        let original = json!({phase: {"_0": attempt.clone()}});
        let restored = WorkspaceActionJournal::decode(&original).unwrap();
        assert_eq!(restored.attempt().id, attempt_id);
        assert_eq!(restored.attempt().grant.id, grant.id);
        let encoded = restored.to_json().unwrap();
        let keys: Vec<&String> = encoded[phase].as_object().unwrap().keys().collect();
        assert_eq!(keys, ["_0"]);
    }
}

#[tokio::test]
async fn test_failed_completion_persistence_retains_verified_record() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    let verified = fixture.execute(&coordinator, &prepared).await.unwrap();
    fixture.break_store();
    assert!(
        is_persistence_failed(coordinator.finish_workspace_task(&verified.id, verified.revision)),
        "Completion succeeded without persistent removal"
    );
    let retained = coordinator.record(&verified.id).unwrap();
    assert_eq!(retained.revision, verified.revision);
    let journal = retained.workspace_journal.expect("Verified receipt was lost");
    assert!(journal.completed.len() == 1 && journal.current.is_none(), "Verified receipt was lost");
    assert_eq!(std::fs::read(fixture.output()).unwrap(), CONTENTS.as_bytes());
}

#[tokio::test]
async fn test_cancel_retains_dispatched_journal_across_relaunch() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    coordinator.begin_workspace_dispatch(&queued.id, prepared.revision).unwrap();
    coordinator.cancel(&queued.id, "user cancelled the task").unwrap();
    let retained = fixture.coordinator().record(&queued.id);
    assert!(retained.as_ref().is_some_and(TaskRecord::cancellation_requested));
    assert!(retained.as_ref().is_some_and(TaskRecord::requires_reconciliation));
    assert!(
        matches!(
            retained.and_then(|r| r.workspace_journal).and_then(|j| j.current),
            Some(CurrentAction::Dispatched(_))
        ),
        "Cancel discarded an uncertain action"
    );
}

#[tokio::test]
async fn test_finish_cannot_discard_dispatched_workspace_action() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    coordinator.begin_workspace_dispatch(&queued.id, prepared.revision).unwrap();
    assert!(
        is_invalid_transition(coordinator.finish(&queued.id, DoOutcome::Blocked { reason: "stopped".into() })),
        "Finish discarded an uncertain action"
    );
    assert!(coordinator.record(&queued.id).is_some_and(|r| r.requires_reconciliation()));
}

#[tokio::test]
async fn test_prepared_approval_cannot_decode_as_queued_or_running() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    let mut object = prepared.to_json().unwrap();
    for state in ["queued", "running"] {
        object["state"] = json!(state);
        object["intent"] = json!("none");
        assert!(TaskRecord::decode(&object).is_err(), "{state}");
    }
}

#[tokio::test]
async fn test_malformed_prepared_lifecycle_restores_backup_without_execution_authority() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    let mut object = prepared.to_json().unwrap();
    object["state"] = json!("queued");
    object["intent"] = json!("none");
    let malformed = compact(&json!({"version": 5, "tasks": [object]}));
    std::fs::write(fixture.path().join("tasks.json"), &malformed).unwrap();

    let restored = fixture.coordinator();
    let recovered = restored.record(&queued.id).unwrap();
    assert_eq!(recovered.recovery_disposition, TaskRecoveryDisposition::RestoredBackup);
    assert!(recovered.requires_reconciliation());
    assert!(
        is_invalid_transition(fixture.execute(&restored, &recovered).await),
        "Backup recovery restored execution authority"
    );
    let quarantine = std::fs::read_dir(fixture.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.file_name().unwrap().to_string_lossy().starts_with("tasks.json.corrupt-"))
        .expect("a quarantined store");
    assert_eq!(std::fs::read(quarantine).unwrap(), malformed);
    assert!(!fixture.output().exists());
}
