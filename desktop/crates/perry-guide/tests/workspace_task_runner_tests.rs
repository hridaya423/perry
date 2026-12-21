use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use perry_core::Date;
use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_core::transcript_store::{TranscriptEntry, TranscriptOutcome, TranscriptStore};
use perry_guide::resumable_task_runner::{ResumableTaskRunner, WorkspaceTaskProgress};
use perry_guide::task_coordinator::{TaskCoordinator, TaskCoordinatorError};
use perry_guide::task_error::TaskError;
use perry_guide::task_notification::{Notifying, TaskNotification, TaskNotificationKind};
use perry_guide::task_record::{TaskLifecycleState, TaskRecord};
use perry_runtimes::BoxFuture;
use perry_runtimes::do_supervisor::DoOutcome;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::WorkspaceFileRuntime;
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Default)]
struct Notifications {
    values: Mutex<Vec<TaskNotification>>,
}

impl Notifications {
    fn values(&self) -> Vec<TaskNotification> {
        self.values.lock().unwrap().clone()
    }

    fn kinds(&self) -> Vec<TaskNotificationKind> {
        self.values().into_iter().map(|n| n.kind).collect()
    }
}

impl Notifying for Notifications {
    fn deliver(&self, notification: TaskNotification) -> BoxFuture<'_, ()> {
        self.values.lock().unwrap().push(notification);
        Box::pin(async {})
    }
}

struct Fixture {
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self { directory: tempfile::Builder::new().prefix("perry-workspace-report-").tempdir().unwrap() }
    }

    fn path(&self) -> &Path {
        self.directory.path()
    }

    fn output(&self) -> PathBuf {
        self.path().join("report.txt")
    }

    fn second_output(&self) -> PathBuf {
        self.path().join("second.txt")
    }

    fn coordinator(&self) -> Arc<TaskCoordinator> {
        Arc::new(TaskCoordinator::in_directory(self.path()))
    }

    fn history(&self) -> Mutex<TranscriptStore> {
        Mutex::new(TranscriptStore::new(Some(self.path())))
    }

    fn entries(&self) -> Vec<TranscriptEntry> {
        TranscriptStore::new(Some(self.path())).snapshot()
    }

    fn runtime_at(&self, path: &Path) -> WorkspaceFileRuntime {
        WorkspaceFileRuntime::new(&FileUrl::from_native(path, true))
    }

    fn runtime(&self) -> WorkspaceFileRuntime {
        self.runtime_at(self.path())
    }

    fn action(&self, workspace: &Path, id: &str, summary: &str, path: &str, contents: &str) -> ExecutableAction {
        ExecutableAction::new(
            id,
            summary,
            ApprovalScope::Action,
            Operation::Transform {
                workspace: FileUrl::from_native(workspace, true),
                command: FileTransform::CreateUtf8File { path: path.into(), contents: contents.into() },
            },
            Postcondition::FileContents(contents.into()),
        )
        .unwrap()
    }

    fn plan(&self) -> ExecutionPlan {
        let action = self.action(self.path(), "write", "Create report.txt", "report.txt", "report");
        ExecutionPlan::new(TaskId::new("task"), "Create report", vec![action], [ExecutionScope::WorkspaceWrite])
            .unwrap()
    }

    fn two_action_plan(&self) -> ExecutionPlan {
        let first = self.plan().actions()[0].clone();
        let second = self.action(self.path(), "write-second", "Create second.txt", "second.txt", "second");
        ExecutionPlan::new(
            TaskId::new("task"),
            "Create two files",
            vec![first, second],
            [ExecutionScope::WorkspaceWrite],
        )
        .unwrap()
    }

    fn block_history(&self) -> PathBuf {
        let blocker = self.path().join("Transcripts");
        std::fs::write(&blocker, "blocked").unwrap();
        blocker
    }

    fn unblock_history(&self, blocker: &Path) {
        std::fs::rename(blocker, self.path().join("history-blocker.saved")).unwrap();
    }

    fn read_output(&self, path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }
}

fn cancel() -> CancellationToken {
    CancellationToken::new()
}

async fn approve(coordinator: &TaskCoordinator, record: &TaskRecord) -> TaskRecord {
    coordinator.approve_workspace_action(&record.id, record.revision, &cancel()).await.unwrap()
}

fn is_coordinator_error<T: std::fmt::Debug>(
    result: &Result<T, TaskError>,
    check: fn(&TaskCoordinatorError) -> bool,
) -> bool {
    matches!(result, Err(TaskError::Coordinator(error)) if check(error))
}

fn invalid_transition(error: &TaskCoordinatorError) -> bool {
    matches!(error, TaskCoordinatorError::InvalidTransition { .. })
}

fn persistence_failed(error: &TaskCoordinatorError) -> bool {
    matches!(error, TaskCoordinatorError::PersistenceFailed(_))
}

fn states(records: &[TaskRecord]) -> Vec<TaskLifecycleState> {
    records.iter().map(|record| record.state).collect()
}

fn completed_count(record: Option<&TaskRecord>) -> Option<usize> {
    record.and_then(|r| r.workspace_journal.as_ref()).map(|j| j.completed.len())
}

#[tokio::test]
async fn test_approved_file_is_verified_and_history_survives_task_removal() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    let notifications = Arc::new(Notifications::default());
    let runner = ResumableTaskRunner::new(coordinator.clone(), notifications.clone());
    let progress = runner
        .run_workspace_task(&prepared, &fixture.runtime(), &fixture.history(), Date::now(), &cancel())
        .await
        .unwrap();
    let WorkspaceTaskProgress::Reported(outcome) = progress else { panic!("Completed plan still awaits approval") };
    assert_eq!(outcome, DoOutcome::Completed { steps_run: 1 });
    assert_eq!(fixture.read_output(&fixture.output()), "report");
    let tasks = fixture.coordinator().records();
    let history = fixture.entries();
    assert_eq!(states(&tasks), [TaskLifecycleState::Completed]);
    assert_eq!(completed_count(tasks.first()), Some(1));
    assert_eq!(history.len(), 1);
    assert_eq!(history.first().and_then(|e| e.verified), Some(true));
    assert_eq!(notifications.kinds(), [TaskNotificationKind::Completed]);
}

#[tokio::test]
async fn test_history_failure_retains_receipt_and_relaunch_retries_only_reporting() {
    let fixture = Fixture::new();
    let blocker = fixture.block_history();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    let notifications = Arc::new(Notifications::default());
    let runner = ResumableTaskRunner::new(coordinator.clone(), notifications.clone());
    let result =
        runner.run_workspace_task(&prepared, &fixture.runtime(), &fixture.history(), Date::now(), &cancel()).await;
    assert!(is_coordinator_error(&result, persistence_failed), "History failure was reported as completion");
    let retained = coordinator.record(&queued.id);
    assert_eq!(completed_count(retained.as_ref()), Some(1));
    assert_eq!(retained.as_ref().map(|r| r.state), Some(TaskLifecycleState::Paused));
    assert!(retained.and_then(|r| r.workspace_journal).and_then(|j| j.current).is_none());
    assert!(notifications.values().is_empty());
    fixture.unblock_history(&blocker);
    let restored = fixture.coordinator();
    let record = restored.record(&queued.id).unwrap();
    let restarted = ResumableTaskRunner::new(restored.clone(), notifications.clone());
    let outcome = restarted.report_workspace_task(&record, &fixture.history(), Date::now()).await.unwrap();
    assert_eq!(outcome, DoOutcome::Completed { steps_run: 1 });
    assert_eq!(fixture.read_output(&fixture.output()), "report");
    assert_eq!(fixture.entries().len(), 1);
}

#[tokio::test]
async fn test_unapproved_record_creates_neither_file_nor_history() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let history = fixture.history();
    let runner = ResumableTaskRunner::new(coordinator.clone(), Arc::new(Notifications::default()));
    let result = runner.run_workspace_task(&queued, &fixture.runtime(), &history, Date::now(), &cancel()).await;
    assert!(is_coordinator_error(&result, invalid_transition), "An unapproved record executed");
    assert!(!fixture.output().exists());
    assert!(history.lock().unwrap().snapshot().is_empty());
}

#[tokio::test]
async fn test_cancellation_after_history_write_retains_receipt_and_reports_completion_once() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let execution_plan = fixture.plan();
    let queued = coordinator.enqueue_executable(execution_plan.clone()).unwrap();
    let approved = approve(&coordinator, &queued).await;
    let verified = coordinator
        .execute_workspace_action(&queued.id, approved.revision, &fixture.runtime(), &cancel())
        .await
        .unwrap();
    let history = fixture.history();
    let saved = history.lock().unwrap().append(TranscriptEntry {
        id: execution_plan.plan_id(),
        session_id: execution_plan.plan_id(),
        request: execution_plan.goal().into(),
        app_bundle_id: None,
        summary: "Created report.txt".into(),
        outcome: TranscriptOutcome::Completed,
        started_at: Date::now(),
        finished_at: Date::now(),
        steps: vec!["Create report.txt".into()],
        verified: Some(true),
        provider_route: None,
    });
    assert!(saved);
    coordinator.request_cancellation(&queued.id, None).unwrap();
    let stale = coordinator.finish_workspace_task(&queued.id, verified.revision);
    assert!(is_coordinator_error(&stale, invalid_transition), "A stale reporting callback removed the cancelled task");
    coordinator.finish_cancellation(&queued.id, "stop", None).unwrap();
    let restored = fixture.coordinator();
    let retained = restored.record(&queued.id).unwrap();
    assert!(retained.cancellation_requested());
    assert!(retained.can_resume_workspace_task());
    assert!(!retained.can_start_automatically());
    assert_eq!(completed_count(Some(&retained)), Some(1));
    assert!(retained.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_none());

    let waiting = restored.queue_workspace_report(&retained.id, retained.revision).unwrap();
    assert!(waiting.can_start_automatically());
    let relaunched = fixture.coordinator();
    let pending_report = relaunched.records().into_iter().next().unwrap();
    assert!(pending_report.can_start_automatically());
    let paused_report = relaunched.pause(&pending_report.id, None).unwrap();
    assert!(paused_report.cancellation_requested());
    assert!(!paused_report.can_start_automatically());
    assert!(paused_report.can_resume_workspace_task());

    let notifications = Arc::new(Notifications::default());
    let runner = ResumableTaskRunner::new(relaunched.clone(), notifications);
    let outcome = runner.report_workspace_task(&paused_report, &history, Date::now()).await.unwrap();
    assert_eq!(outcome, DoOutcome::Completed { steps_run: 1 });
    let entries = history.lock().unwrap().snapshot();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries.first().map(|e| e.outcome), Some(TranscriptOutcome::Completed));
    assert_eq!(entries.first().and_then(|e| e.verified), Some(true));
    assert_eq!(fixture.read_output(&fixture.output()), "report");
    let remaining = relaunched.records();
    assert_eq!(states(&remaining), [TaskLifecycleState::Completed]);
    assert_eq!(completed_count(remaining.first()), Some(1));
}

#[tokio::test]
async fn test_discard_cannot_remove_verified_work_awaiting_history() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let approved = approve(&coordinator, &queued).await;
    coordinator.execute_workspace_action(&queued.id, approved.revision, &fixture.runtime(), &cancel()).await.unwrap();
    let runner = ResumableTaskRunner::new(coordinator.clone(), Arc::new(Notifications::default()));
    let result = runner.discard(&queued.id);
    assert!(is_coordinator_error(&result, invalid_transition), "Verified work was discarded without history");
    let retained = coordinator.record(&queued.id);
    assert_eq!(completed_count(retained.as_ref()), Some(1));
    assert!(retained.and_then(|r| r.workspace_journal).and_then(|j| j.current).is_none());
    assert_eq!(fixture.read_output(&fixture.output()), "report");
}

#[tokio::test]
async fn test_reporting_uses_receipt_without_recreating_moved_workspace() {
    let fixture = Fixture::new();
    let workspace = fixture.path().join("workspace");
    let moved = fixture.path().join("moved-workspace");
    std::fs::create_dir(&workspace).unwrap();
    let action = fixture.action(&workspace, "write", "Create report.txt", "report.txt", "report");
    let execution_plan =
        ExecutionPlan::new(TaskId::new("task"), "Create report", vec![action], [ExecutionScope::WorkspaceWrite])
            .unwrap();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(execution_plan).unwrap();
    let approved = approve(&coordinator, &queued).await;
    let runner = ResumableTaskRunner::new(coordinator.clone(), Arc::new(Notifications::default()));
    let history = fixture.history();
    let early = runner.report_workspace_task(&approved, &history, Date::now()).await;
    assert!(
        is_coordinator_error(&early, invalid_transition),
        "An approval without a receipt was reported as completion"
    );
    assert!(history.lock().unwrap().snapshot().is_empty());
    let verified = coordinator
        .execute_workspace_action(&queued.id, approved.revision, &fixture.runtime_at(&workspace), &cancel())
        .await
        .unwrap();
    std::fs::rename(&workspace, &moved).unwrap();
    runner.report_workspace_task(&verified, &history, Date::now()).await.unwrap();
    assert!(!workspace.exists());
    assert_eq!(fixture.read_output(&moved.join("report.txt")), "report");
    let outcomes: Vec<TranscriptOutcome> = history.lock().unwrap().snapshot().iter().map(|e| e.outcome).collect();
    assert_eq!(outcomes, [TranscriptOutcome::Completed]);
}

#[tokio::test]
async fn test_first_action_survives_relaunch_and_second_requires_its_own_approval() {
    let fixture = Fixture::new();
    let execution_plan = fixture.two_action_plan();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(execution_plan.clone()).unwrap();
    let approved = approve(&coordinator, &queued).await;
    let notifications = Arc::new(Notifications::default());
    let history = fixture.history();
    let runner = ResumableTaskRunner::new(coordinator.clone(), notifications.clone());
    let progress =
        runner.run_workspace_task(&approved, &fixture.runtime(), &history, Date::now(), &cancel()).await.unwrap();
    let WorkspaceTaskProgress::AwaitingApproval(partial) = progress else {
        panic!("Partial plan was reported as finished");
    };
    assert_eq!(completed_count(Some(&partial)), Some(1));
    assert_eq!(
        partial.workspace_action_to_approve().map(|a| a.id.clone()),
        Some(execution_plan.actions()[1].id.clone())
    );
    assert!(!partial.can_start_automatically());
    assert_eq!(fixture.read_output(&fixture.output()), "report");
    assert!(!fixture.second_output().exists());
    assert!(history.lock().unwrap().snapshot().is_empty());
    let prompts = notifications.values();
    assert_eq!(prompts.iter().map(|n| n.kind).collect::<Vec<_>>(), [TaskNotificationKind::NeedsConfirmation]);
    assert_eq!(prompts.first().and_then(|n| n.action_id.as_deref()), Some(execution_plan.actions()[1].id.raw_value()));
    assert_eq!(prompts.first().and_then(|n| n.task_revision), Some(partial.revision));

    let restored = fixture.coordinator();
    let retained = restored.record(&queued.id).unwrap();
    let first_attempt =
        |record: &TaskRecord| record.workspace_journal.as_ref().and_then(|j| j.completed.first()).map(|c| c.attempt.id);
    assert_eq!(first_attempt(&retained), first_attempt(&partial));
    let restarted = ResumableTaskRunner::new(restored.clone(), notifications.clone());
    let unapproved =
        restarted.run_workspace_task(&retained, &fixture.runtime(), &history, Date::now(), &cancel()).await;
    assert!(is_coordinator_error(&unapproved, invalid_transition), "Second action ran without fresh approval");
    assert!(!fixture.second_output().exists());
    let second_approval = approve(&restored, &retained).await;
    let finished = restarted
        .run_workspace_task(&second_approval, &fixture.runtime(), &history, Date::now(), &cancel())
        .await
        .unwrap();
    let WorkspaceTaskProgress::Reported(outcome) = finished else { panic!("Full plan did not report") };
    assert_eq!(outcome, DoOutcome::Completed { steps_run: 2 });
    assert_eq!(fixture.read_output(&fixture.second_output()), "second");
    let remaining = restored.records();
    let entries = fixture.entries();
    assert_eq!(states(&remaining), [TaskLifecycleState::Completed]);
    assert_eq!(completed_count(remaining.first()), Some(2));
    assert_eq!(entries.len(), 1);
    let summaries: Vec<String> = execution_plan.actions().iter().map(|a| a.summary.clone()).collect();
    assert_eq!(entries.first().map(|e| e.steps.clone()), Some(summaries));
    assert_eq!(entries.first().map(|e| e.outcome), Some(TranscriptOutcome::Completed));
}

#[tokio::test]
async fn test_cancelled_partial_plan_retries_only_its_stopped_report_after_history_failure() {
    let fixture = Fixture::new();
    let execution_plan = fixture.two_action_plan();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(execution_plan.clone()).unwrap();
    let approved = approve(&coordinator, &queued).await;
    let partial = coordinator
        .execute_workspace_action(&queued.id, approved.revision, &fixture.runtime(), &cancel())
        .await
        .unwrap();
    approve(&coordinator, &partial).await;
    let cancelled = coordinator.request_cancellation(&queued.id, None).unwrap();
    assert!(cancelled.workspace_journal.as_ref().and_then(|j| j.current.as_ref()).is_none());
    assert_eq!(completed_count(Some(&cancelled)), Some(1));
    assert!(cancelled.can_report_workspace_task());

    let blocker = fixture.block_history();
    let notifications = Arc::new(Notifications::default());
    let runner = ResumableTaskRunner::new(coordinator.clone(), notifications.clone());
    let result = runner.report_workspace_task(&cancelled, &fixture.history(), Date::now()).await;
    assert!(is_coordinator_error(&result, persistence_failed), "Failed history write removed the partial task");
    assert_eq!(coordinator.record(&queued.id), Some(cancelled));
    assert!(notifications.values().is_empty());
    fixture.unblock_history(&blocker);
    let restored = fixture.coordinator();
    let record = restored.record(&queued.id).unwrap();
    let restarted = ResumableTaskRunner::new(restored.clone(), notifications.clone());
    let outcome = restarted.report_workspace_task(&record, &fixture.history(), Date::now()).await.unwrap();
    assert!(matches!(outcome, DoOutcome::Blocked { .. }), "Cancelled partial work was reported as completed");
    let entries = fixture.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries.first().map(|e| e.id), Some(execution_plan.plan_id()));
    assert_eq!(entries.first().map(|e| e.outcome), Some(TranscriptOutcome::Stopped));
    assert_eq!(entries.first().map(|e| e.steps.clone()), Some(vec![execution_plan.actions()[0].summary.clone()]));
    assert_eq!(entries.first().and_then(|e| e.verified), Some(true));
    assert_eq!(fixture.read_output(&fixture.output()), "report");
    assert!(!fixture.second_output().exists());
    assert_eq!(notifications.kinds(), [TaskNotificationKind::Stopped]);
    let wrong_plan = restarted.take_reported_workspace_outcome(Uuid::new_v4());
    let saved = restarted.take_reported_workspace_outcome(execution_plan.plan_id());
    let consumed = restarted.take_reported_workspace_outcome(execution_plan.plan_id());
    assert_eq!(wrong_plan, None);
    assert_eq!(saved, Some(outcome));
    assert_eq!(consumed, None);
}

#[tokio::test]
async fn test_report_uses_stored_plan_instead_of_caller_fields_with_matching_identity() {
    let fixture = Fixture::new();
    let execution_plan = fixture.plan();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(execution_plan.clone()).unwrap();
    let approved = approve(&coordinator, &queued).await;
    let verified = coordinator
        .execute_workspace_action(&queued.id, approved.revision, &fixture.runtime(), &cancel())
        .await
        .unwrap();
    let other_plan = ExecutionPlan::new(
        execution_plan.task_id().clone(),
        "Unrelated request",
        execution_plan.actions().to_vec(),
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap();
    let mut fields = TaskRecord::new_executable(other_plan).to_json().unwrap();
    fields["revision"] = json!(perry_core::uuid_string(verified.revision));
    let caller = TaskRecord::decode(&fields).unwrap();
    let history = fixture.history();
    let runner = ResumableTaskRunner::new(coordinator.clone(), Arc::new(Notifications::default()));
    runner.report_workspace_task(&caller, &history, Date::now()).await.unwrap();
    let entries = history.lock().unwrap().snapshot();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries.first().map(|e| e.id), Some(execution_plan.plan_id()));
    assert_eq!(entries.first().map(|e| e.request.as_str()), Some(execution_plan.goal()));
    let summaries: Vec<String> = execution_plan.actions().iter().map(|a| a.summary.clone()).collect();
    assert_eq!(entries.first().map(|e| e.steps.clone()), Some(summaries));
}

#[tokio::test]
async fn a_second_report_of_a_running_task_is_refused_while_the_first_holds_it() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let approved = approve(&coordinator, &queued).await;
    let verified = coordinator
        .execute_workspace_action(&queued.id, approved.revision, &fixture.runtime(), &cancel())
        .await
        .unwrap();
    assert!(verified.can_report_workspace_task());
    let runner = ResumableTaskRunner::new(coordinator.clone(), Arc::new(Notifications::default()));
    let history = fixture.history();
    let report = || {
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(runner.report_workspace_task(
            &verified,
            &history,
            Date::now(),
        ))
    };

    std::thread::scope(|scope| {
        let held = history.lock().unwrap();
        let first = scope.spawn(report);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let second = scope.spawn(report);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !second.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(second.is_finished(), "A second report waited for the first instead of being refused");
        drop(held);
        let second = second.join().unwrap();
        assert!(is_coordinator_error(&second, invalid_transition), "A second report of a running task was accepted");
        assert!(matches!(first.join().unwrap(), Ok(DoOutcome::Completed { steps_run: 1 })));
    });
    assert_eq!(fixture.entries().len(), 1);
}

#[tokio::test]
async fn a_record_its_coordinator_does_not_hold_is_an_invalid_transition() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let queued = coordinator.enqueue_executable(fixture.plan()).unwrap();
    let prepared = approve(&coordinator, &queued).await;
    let elsewhere = tempfile::tempdir().unwrap();
    let runner = ResumableTaskRunner::new(
        Arc::new(TaskCoordinator::in_directory(elsewhere.path())),
        Arc::new(Notifications::default()),
    );
    let result =
        runner.run_workspace_task(&prepared, &fixture.runtime(), &fixture.history(), Date::now(), &cancel()).await;
    assert!(is_coordinator_error(&result, invalid_transition), "got {result:?}");
    assert!(!fixture.output().exists());
}
