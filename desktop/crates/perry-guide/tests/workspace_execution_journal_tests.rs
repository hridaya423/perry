use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_guide::codable::compact;
use perry_guide::task_record::TaskCheckpoint;
use perry_guide::workspace_journal::{
    Attempt, CompletedAction, CurrentAction, WorkspaceActionJournal, WorkspaceExecutionJournal,
    WorkspaceExecutionJournalError,
};
use perry_runtimes::execution_approval_grant::{ExecutionApprovalGrant, GrantScope};
use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::{WorkspaceFileExecutionReceipt, WorkspaceFileRuntime};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct Fixture {
    _directory: tempfile::TempDir,
    workspace: FileUrl,
    plan: ExecutionPlan,
    registry: ExecutionApprovalRegistry,
    runtime: WorkspaceFileRuntime,
    first_grant: ExecutionApprovalGrant,
    second_grant: ExecutionApprovalGrant,
}

fn make_plan(workspace: &FileUrl) -> ExecutionPlan {
    let write = |id: &str, summary: &str, path: &str, contents: &str| {
        ExecutableAction::new(
            id,
            summary,
            ApprovalScope::Action,
            Operation::Transform {
                workspace: workspace.clone(),
                command: FileTransform::CreateUtf8File { path: path.into(), contents: contents.into() },
            },
            Postcondition::FileContents(contents.into()),
        )
        .unwrap()
    };
    ExecutionPlan::new(
        TaskId::new("execution-journal"),
        "Write two reports",
        vec![
            write("write-first", "Write first report", "first.txt", "first"),
            write("write-second", "Write second report", "second.txt", "second"),
        ],
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap()
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::Builder::new().prefix("perry-workspace-execution-journal-").tempdir().unwrap();
        let workspace = FileUrl::from_native(directory.path(), true);
        let plan = make_plan(&workspace);
        let registry = ExecutionApprovalRegistry::new();
        let first_grant = registry.issue(&plan, GrantScope::Action(plan.actions()[0].id.clone())).unwrap();
        let second_grant = registry.issue(&plan, GrantScope::Action(plan.actions()[1].id.clone())).unwrap();
        let runtime = WorkspaceFileRuntime::new(&workspace);
        Self { _directory: directory, workspace, plan, registry, runtime, first_grant, second_grant }
    }

    fn other_plan(&self) -> ExecutionPlan {
        make_plan(&self.workspace)
    }

    async fn receipt(&self, index: usize) -> WorkspaceFileExecutionReceipt {
        let grant = if index == 0 { self.first_grant.id } else { self.second_grant.id };
        self.runtime
            .execute_with_registry(
                &self.plan,
                &self.plan.actions()[index].id,
                grant,
                &self.registry,
                &CancellationToken::new(),
            )
            .await
            .unwrap()
    }

    fn first_attempt(&self) -> Attempt {
        Attempt::new(0, self.first_grant.clone())
    }

    fn second_attempt(&self) -> Attempt {
        Attempt::new(1, self.second_grant.clone())
    }

    fn action_id(&self, index: usize) -> String {
        self.plan.actions()[index].id.raw_value().to_string()
    }
}

fn completed(attempt: Attempt, receipt: WorkspaceFileExecutionReceipt) -> CompletedAction {
    CompletedAction { attempt, receipt }
}

fn in_flight(next_step_index: usize, step_id: String) -> TaskCheckpoint {
    TaskCheckpoint { next_step_index, in_flight_step_id: Some(step_id), suspended_step_id: None }
}

fn attempt_with_id(id: Uuid, attempt: &Attempt) -> Attempt {
    let mut fields = attempt.to_json();
    fields["id"] = json!(perry_core::uuid_string(id));
    Attempt::decode(&fields).unwrap()
}

fn grant_with_id(id: Uuid, grant: &ExecutionApprovalGrant) -> ExecutionApprovalGrant {
    let mut fields = grant.to_json();
    fields["id"] = json!(perry_core::uuid_string(id));
    ExecutionApprovalGrant::decode(&compact(&fields)).unwrap()
}

fn assert_validation_error<T: std::fmt::Debug>(
    expected: WorkspaceExecutionJournalError,
    result: Result<T, WorkspaceExecutionJournalError>,
) {
    match result {
        Err(error) => assert_eq!(error, expected),
        Ok(value) => panic!("expected {expected:?}, got {value:?}"),
    }
}

fn assert_decode_rejected(fields: &Value) {
    assert!(WorkspaceExecutionJournal::decode(fields).is_err(), "decoded {fields}");
}

#[tokio::test]
async fn test_two_completed_actions_retain_attempts_receipts_and_order() {
    let fixture = Fixture::new();
    let first_attempt = fixture.first_attempt();
    let second_attempt = fixture.second_attempt();
    let journal = WorkspaceExecutionJournal::new(
        vec![
            completed(first_attempt.clone(), fixture.receipt(0).await),
            completed(second_attempt.clone(), fixture.receipt(1).await),
        ],
        None,
    );

    journal.validate(&fixture.plan, &journal.checkpoint()).unwrap();
    assert_eq!(journal.completed.len(), 2);
    assert_eq!(journal.completed[0].attempt.id, first_attempt.id);
    assert_eq!(journal.completed[1].attempt.id, second_attempt.id);
    assert_eq!(journal.completed[0].receipt.action_id, fixture.plan.actions()[0].id);
    assert_eq!(journal.completed[1].receipt.action_id, fixture.plan.actions()[1].id);
    assert!(journal.current.is_none());
    assert_eq!(journal.checkpoint(), TaskCheckpoint::at(2));

    let encoded = perry_guide::codable::parse(&compact(&journal.to_json().unwrap())).unwrap();
    let restored = WorkspaceExecutionJournal::decode(&encoded).unwrap();
    restored.validate(&fixture.plan, &restored.checkpoint()).unwrap();
    assert_eq!(restored.completed[0].receipt, journal.completed[0].receipt);
    assert_eq!(restored.completed[1].attempt.grant.id, fixture.second_grant.id);
}

#[tokio::test]
async fn test_partial_prefix_validates_prepared_and_dispatched_current_actions() {
    let fixture = Fixture::new();
    let second_attempt = fixture.second_attempt();
    let first = completed(fixture.first_attempt(), fixture.receipt(0).await);

    let prepared =
        WorkspaceExecutionJournal::new(vec![first.clone()], Some(CurrentAction::Prepared(second_attempt.clone())));
    prepared.validate(&fixture.plan, &prepared.checkpoint()).unwrap();
    assert_eq!(prepared.checkpoint(), TaskCheckpoint::at(1));

    let dispatched = WorkspaceExecutionJournal::new(vec![first], Some(CurrentAction::Dispatched(second_attempt)));
    dispatched.validate(&fixture.plan, &dispatched.checkpoint()).unwrap();
    assert_eq!(dispatched.checkpoint(), in_flight(1, fixture.action_id(1)));
}

#[tokio::test]
async fn test_duplicate_attempt_id_is_rejected() {
    let fixture = Fixture::new();
    let first_attempt = fixture.first_attempt();
    let second_attempt = attempt_with_id(first_attempt.id, &fixture.second_attempt());
    let journal = WorkspaceExecutionJournal::new(
        vec![
            completed(first_attempt.clone(), fixture.receipt(0).await),
            completed(second_attempt, fixture.receipt(1).await),
        ],
        None,
    );

    assert_validation_error(
        WorkspaceExecutionJournalError::DuplicateAttempt(first_attempt.id),
        journal.validate(&fixture.plan, &journal.checkpoint()),
    );
}

#[tokio::test]
async fn test_duplicate_grant_id_is_rejected() {
    let fixture = Fixture::new();
    let first_attempt = fixture.first_attempt();
    let duplicate_grant = grant_with_id(fixture.first_grant.id, &fixture.second_grant);
    let second_attempt = Attempt::new(1, duplicate_grant);
    let journal = WorkspaceExecutionJournal::new(
        vec![
            completed(first_attempt.clone(), fixture.receipt(0).await),
            completed(second_attempt, fixture.receipt(1).await),
        ],
        None,
    );

    assert_validation_error(
        WorkspaceExecutionJournalError::DuplicateGrant(first_attempt.grant.id),
        journal.validate(&fixture.plan, &journal.checkpoint()),
    );
}

#[tokio::test]
async fn test_completed_order_is_rejected() {
    let fixture = Fixture::new();
    let journal = WorkspaceExecutionJournal::new(
        vec![
            completed(fixture.second_attempt(), fixture.receipt(1).await),
            completed(fixture.first_attempt(), fixture.receipt(0).await),
        ],
        None,
    );

    assert_validation_error(
        WorkspaceExecutionJournalError::CompletedIndexMismatch { expected: 0, actual: 1 },
        journal.validate(&fixture.plan, &journal.checkpoint()),
    );
}

#[tokio::test]
async fn test_current_action_after_full_prefix_is_rejected() {
    let fixture = Fixture::new();
    let second_attempt = fixture.second_attempt();
    let journal = WorkspaceExecutionJournal::new(
        vec![
            completed(fixture.first_attempt(), fixture.receipt(0).await),
            completed(second_attempt.clone(), fixture.receipt(1).await),
        ],
        Some(CurrentAction::Prepared(second_attempt)),
    );

    assert_validation_error(
        WorkspaceExecutionJournalError::CurrentAfterCompletedPlan,
        journal.validate(&fixture.plan, &journal.checkpoint()),
    );
}

#[tokio::test]
async fn test_wrong_plan_and_checkpoint_are_rejected() {
    let fixture = Fixture::new();
    let journal =
        WorkspaceExecutionJournal::new(vec![completed(fixture.first_attempt(), fixture.receipt(0).await)], None);
    let other_plan = fixture.other_plan();

    assert_validation_error(
        WorkspaceExecutionJournalError::InvalidCompletedAction { index: 0 },
        journal.validate(&other_plan, &journal.checkpoint()),
    );
    assert_validation_error(
        WorkspaceExecutionJournalError::CheckpointMismatch {
            expected: journal.checkpoint(),
            actual: TaskCheckpoint::at(0),
        },
        journal.validate(&fixture.plan, &TaskCheckpoint::at(0)),
    );
}

#[tokio::test]
async fn test_legacy_verified_index_zero_converts_to_completed_prefix() {
    let fixture = Fixture::new();
    let attempt = fixture.first_attempt();
    let receipt = fixture.receipt(0).await;
    let converted = WorkspaceExecutionJournal::from_legacy(
        &WorkspaceActionJournal::Verified(attempt.clone(), receipt.clone()),
        &fixture.plan,
        &TaskCheckpoint::at(1),
    )
    .unwrap();

    assert_eq!(converted.completed.len(), 1);
    assert_eq!(converted.completed[0].attempt.id, attempt.id);
    assert_eq!(converted.completed[0].receipt, receipt);
    assert!(converted.current.is_none());
    assert_eq!(converted.checkpoint(), TaskCheckpoint::at(1));
}

#[tokio::test]
async fn test_legacy_prepared_and_dispatched_index_zero_convert_to_current_action() {
    let fixture = Fixture::new();
    let attempt = fixture.first_attempt();
    let cases = [
        (WorkspaceActionJournal::Prepared(attempt.clone()), TaskCheckpoint::at(0)),
        (WorkspaceActionJournal::Dispatched(attempt.clone()), in_flight(0, fixture.action_id(0))),
    ];

    for (legacy, checkpoint) in cases {
        let converted = WorkspaceExecutionJournal::from_legacy(&legacy, &fixture.plan, &checkpoint).unwrap();
        assert!(converted.completed.is_empty());
        assert_eq!(converted.checkpoint(), checkpoint);
        match legacy {
            WorkspaceActionJournal::Prepared(_) => {
                let Some(CurrentAction::Prepared(current)) = &converted.current else {
                    panic!("prepared legacy journal did not remain prepared");
                };
                assert_eq!(current.id, attempt.id);
            }
            WorkspaceActionJournal::Dispatched(_) => {
                let Some(CurrentAction::Dispatched(current)) = &converted.current else {
                    panic!("dispatched legacy journal did not remain dispatched");
                };
                assert_eq!(current.id, attempt.id);
            }
            WorkspaceActionJournal::Verified(..) => panic!("unexpected verified legacy journal"),
        }
    }
}

#[tokio::test]
async fn test_legacy_conversion_rejects_missing_prefix_and_invalid_checkpoint() {
    let fixture = Fixture::new();
    let second_attempt = fixture.second_attempt();
    let second_receipt = fixture.receipt(1).await;
    let legacy_cases = [
        (WorkspaceActionJournal::Prepared(second_attempt.clone()), TaskCheckpoint::at(1)),
        (WorkspaceActionJournal::Dispatched(second_attempt.clone()), in_flight(1, fixture.action_id(1))),
        (WorkspaceActionJournal::Verified(second_attempt, second_receipt), TaskCheckpoint::at(2)),
    ];

    for (legacy, checkpoint) in legacy_cases {
        assert_validation_error(
            WorkspaceExecutionJournalError::LegacyMissingPrefix { index: 1 },
            WorkspaceExecutionJournal::from_legacy(&legacy, &fixture.plan, &checkpoint),
        );
    }

    assert_validation_error(
        WorkspaceExecutionJournalError::InvalidLegacyJournal,
        WorkspaceExecutionJournal::from_legacy(
            &WorkspaceActionJournal::Prepared(fixture.first_attempt()),
            &fixture.plan,
            &TaskCheckpoint::at(1),
        ),
    );
}

#[tokio::test]
async fn test_unknown_top_level_and_current_fields_are_rejected() {
    let fixture = Fixture::new();
    let journal = WorkspaceExecutionJournal::new(Vec::new(), Some(CurrentAction::Prepared(fixture.first_attempt())));
    let mut fields = journal.to_json().unwrap();
    fields["future"] = json!(true);
    assert_decode_rejected(&fields);

    let mut fields = journal.to_json().unwrap();
    fields["current"]["future"] = json!(true);
    assert_decode_rejected(&fields);
}
