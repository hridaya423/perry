use std::path::Path;

use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_guide::codable::{compact, parse};
use perry_guide::task_coordinator::TaskCoordinator;
use perry_guide::task_plan::{AgentTaskPlan, TaskPlan};
use perry_guide::task_record::TaskRecord;
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn make_plan(workspace: FileUrl) -> ExecutionPlan {
    let contents = "  e\u{301}\r\n\t🍐\n  ";
    let action = ExecutableAction::new(
        "write",
        "Write exact report",
        ApprovalScope::Action,
        Operation::Transform {
            workspace,
            command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: contents.into() },
        },
        Postcondition::FileContents(contents.into()),
    )
    .unwrap();
    ExecutionPlan::new(TaskId::new("typed-task"), "Write exact report", vec![action], [ExecutionScope::WorkspaceWrite])
        .unwrap()
}

fn directory(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(prefix).tempdir().unwrap()
}

fn envelope_version(path: &Path) -> Option<i64> {
    parse(&std::fs::read(path).unwrap()).unwrap().get("version").and_then(Value::as_i64)
}

#[test]
fn test_executable_plan_survives_relaunch_without_entering_legacy_execution() {
    let directory = directory("perry-typed-task-store-");
    let plan = make_plan(FileUrl::from_native(directory.path(), true));
    let coordinator = TaskCoordinator::in_directory(directory.path());
    let queued = coordinator.enqueue_executable(plan.clone()).unwrap();
    let restored = TaskCoordinator::in_directory(directory.path());
    let record = restored.record(plan.task_id()).unwrap();
    let TaskPlan::Executable(persisted) = &record.plan else { panic!("Executable plan changed representation") };
    assert_eq!(persisted.canonical_data(), plan.canonical_data());
    assert_eq!(record.revision, queued.revision);
    assert!(!record.can_resume_workspace_task());
    assert!(!record.can_start_automatically());
    assert!(record.workspace_action_to_approve().is_some());
    assert!(!directory.path().join("report.txt").exists());
    assert_eq!(envelope_version(&directory.path().join("tasks.json")), Some(5));
}

#[test]
fn test_executable_record_rejects_mismatched_identity_and_mixed_legacy_fields() {
    let plan = make_plan(FileUrl::from_path("/private/tmp/perry-task-codec", true));
    let record = TaskRecord::new_executable(plan);
    let original = record.to_json().unwrap();
    for change in ["id", "goal", "planKind", "revision"] {
        let mut fields = original.clone();
        fields[change] = json!("unrecognized");
        assert!(TaskRecord::decode(&fields).is_err(), "{change} must be rejected");
    }
}

#[tokio::test]
async fn test_version_three_plan_migrates_on_approval_and_keeps_original_backup() {
    let directory = directory("perry-v3-migration-");
    let plan = make_plan(FileUrl::from_native(directory.path(), true));
    let record = TaskRecord::new_executable(plan.clone());
    let original = compact(&json!({"version": 3, "tasks": [record.to_json().unwrap()]}));
    let file = directory.path().join("tasks.json");
    std::fs::write(&file, &original).unwrap();

    let restored = TaskCoordinator::in_directory(directory.path());
    let retained = restored.record(&record.id).unwrap();
    assert_eq!(retained.revision, record.revision);
    let approved =
        restored.approve_workspace_action(&record.id, retained.revision, &CancellationToken::new()).await.unwrap();
    assert!(approved.can_start_automatically());
    assert_eq!(envelope_version(&file), Some(5));
    assert_eq!(std::fs::read(directory.path().join("tasks.json.backup")).unwrap(), original);
    let TaskPlan::Executable(migrated) = &approved.plan else { panic!("Plan changed representation") };
    assert_eq!(migrated.canonical_data(), plan.canonical_data());
}

#[test]
fn test_agent_plan_survives_relaunch_as_resumable_queued_work() {
    let directory = directory("perry-agent-task-store-");
    let thread_id = Uuid::new_v4();
    let coordinator = TaskCoordinator::in_directory(directory.path());
    let queued =
        coordinator.enqueue_agent(AgentTaskPlan::new("Reconcile the ledger", thread_id), TaskId::random()).unwrap();
    let restored = TaskCoordinator::in_directory(directory.path());
    let record = restored.record(&queued.id).unwrap();
    let TaskPlan::Agent(persisted) = &record.plan else { panic!("Agent plan changed representation") };
    assert_eq!(persisted.goal, "Reconcile the ledger");
    assert_eq!(persisted.thread_id, thread_id);
    assert_eq!(record.revision, queued.revision);
    assert!(record.can_resume_agent_task());
    assert!(!record.can_resume_workspace_task());
    assert!(record.workspace_action_to_approve().is_none());
    assert_eq!(record.plan.action_count(), 0);
}

#[test]
fn test_agent_record_rejects_execution_plan_fields() {
    let record = TaskRecord::new_agent(AgentTaskPlan::new("Summarize mail", Uuid::new_v4()), TaskId::random());
    let mut fields = record.to_json().unwrap();
    fields["executionPlan"] = json!("unrecognized");
    assert!(TaskRecord::decode(&fields).is_err());
}

#[test]
fn an_action_already_in_flight_is_never_offered_for_approval() {
    let directory = directory("perry-typed-task-store-");
    let plan = make_plan(FileUrl::from_native(directory.path(), true));
    let coordinator = TaskCoordinator::in_directory(directory.path());
    let mut record = coordinator.enqueue_executable(plan).unwrap();
    assert!(record.workspace_journal.is_none());
    assert!(record.workspace_action_to_approve().is_some());
    record.checkpoint.in_flight_step_id = Some("write".into());
    assert!(record.workspace_action_to_approve().is_none());
}
