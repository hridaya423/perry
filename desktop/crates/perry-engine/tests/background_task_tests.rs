use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_engine::background::context_store::{
    BackgroundTaskContextRecovery, BackgroundTaskContextStore, BackgroundTaskMetadata,
};
use perry_engine::background::controller::{needs_ok, remove_workspace, row_recovery, task_step, undo_goal};
use perry_guide::task_plan::AgentTaskPlan;
use perry_guide::task_record::{TaskCheckpoint, TaskIntent, TaskLifecycleState, TaskRecord, TaskRecoveryDisposition};
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;

#[test]
fn test_remove_workspace_refuses_a_task_id_that_escapes_its_root() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("BackgroundWorkspaces");
    let outside = directory.path().join("keep");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(&root).unwrap();

    let escaped = remove_workspace(&TaskId::new("../keep"), &root);

    assert_eq!(escaped, Err("task workspace escaped its root".into()));
    assert!(outside.exists());
    std::fs::create_dir_all(root.join("TASK")).unwrap();
    assert_eq!(remove_workspace(&TaskId::new("TASK"), &root), Ok(()));
    assert!(!root.join("TASK").exists());
}

#[test]
fn test_undo_goal_round_trips() {
    assert_eq!(undo_goal("Tidy notes"), "Undo “Tidy notes”");
    assert_eq!(undo_goal("Undo “Tidy notes”"), "Tidy notes");
}

#[test]
fn test_context_store_reads_the_mac_file_and_restores_its_backup() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("background-task-context.json");
    let mac = r#"{
  "schemaVersion" : 1,
  "values" : [
    "A1",
    {
      "createdAt" : 700000000,
      "runtimeRoutingSummary" : "Perry agent"
    }
  ]
}"#;
    std::fs::write(&file, mac).unwrap();
    let store = BackgroundTaskContextStore::new(Some(directory.path()));
    let metadata = store.metadata(&TaskId::new("A1")).unwrap();
    assert_eq!(metadata.runtime_routing_summary.as_deref(), Some("Perry agent"));
    assert_eq!(metadata.created_at.since_reference, 700000000.0);

    store.save(BackgroundTaskMetadata::routed("Perry agent"), &TaskId::new("B2")).unwrap();
    assert_eq!(std::fs::read_to_string(directory.path().join("background-task-context.json.backup")).unwrap(), mac);
    std::fs::write(&file, "{ corrupt").unwrap();

    let recovered = BackgroundTaskContextStore::new(Some(directory.path()));
    assert_eq!(recovered.recovery_disposition(), BackgroundTaskContextRecovery::RestoredBackup);
    assert!(recovered.metadata(&TaskId::new("A1")).is_some());
    assert!(recovered.metadata(&TaskId::new("B2")).is_none());
}

const UNVERIFIED: &str = "I couldn’t confirm the last step, and repeating it could change your work twice. Check the app, then start a new task.";

fn two_file_task(workspace: &std::path::Path) -> TaskRecord {
    let action = |id: &str, summary: &str, name: &str| {
        ExecutableAction::new(
            id,
            summary,
            ApprovalScope::Action,
            Operation::Transform {
                workspace: FileUrl::from_native(workspace, true),
                command: FileTransform::CreateUtf8File { path: name.into(), contents: "done".into() },
            },
            Postcondition::FileContents("done".into()),
        )
        .unwrap()
    };
    let plan = ExecutionPlan::new(
        TaskId::new("two-files"),
        "Write two files",
        vec![action("one", "Create one.txt", "one.txt"), action("two", "Create two.txt", "two.txt")],
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap();
    TaskRecord::new_executable(plan)
}

#[test]
fn test_a_paused_task_awaiting_approval_shows_its_state_step_and_what_needs_an_ok() {
    let directory = tempfile::tempdir().unwrap();
    let mut record = two_file_task(directory.path());
    record.state = TaskLifecycleState::Paused;
    record.intent = TaskIntent::Pause;
    record.checkpoint =
        TaskCheckpoint { next_step_index: 1, in_flight_step_id: None, suspended_step_id: Some("two".into()) };

    assert_eq!(record.state.raw_value(), "paused");
    assert_eq!(task_step(&record), Some((2, 2)));
    assert_eq!(row_recovery(&record, false), None);
    assert_eq!(needs_ok(&record, false), Some("Create two.txt".into()));
    assert_eq!(needs_ok(&record, true), None);

    record.checkpoint = TaskCheckpoint::at(1);
    assert_eq!(needs_ok(&record, false), None);
}

#[test]
fn test_a_task_row_counts_its_step_as_swift_does_and_an_agent_task_has_none() {
    let directory = tempfile::tempdir().unwrap();
    let mut record = two_file_task(directory.path());
    assert_eq!(task_step(&record), Some((1, 2)));
    record.state = TaskLifecycleState::Completed;
    record.checkpoint = TaskCheckpoint::at(2);
    assert_eq!(task_step(&record), Some((2, 2)));

    let agent = TaskRecord::new_agent(AgentTaskPlan::new("Tidy notes", uuid::Uuid::new_v4()), TaskId::new("agent"));
    assert_eq!(task_step(&agent), None);
    assert_eq!(needs_ok(&agent, false), None);
}

#[test]
fn test_a_recovered_task_shows_the_recovery_notice_and_hides_the_approval_line() {
    let directory = tempfile::tempdir().unwrap();
    let mut restored = two_file_task(directory.path());
    restored.recovery_disposition = TaskRecoveryDisposition::RestoredBackup;
    restored.state = TaskLifecycleState::Paused;
    restored.intent = TaskIntent::Pause;
    restored.checkpoint =
        TaskCheckpoint { next_step_index: 1, in_flight_step_id: None, suspended_step_id: Some("two".into()) };

    for is_running in [false, true] {
        let notice = row_recovery(&restored, is_running).unwrap();
        assert_eq!(notice.title, "Check the last step");
        assert_eq!(notice.message, "I can’t tell which steps finished. Check the app, then start a new task.");
    }
    assert_eq!(needs_ok(&restored, true), None);

    let mut interrupted = two_file_task(directory.path());
    interrupted.checkpoint =
        TaskCheckpoint { next_step_index: 0, in_flight_step_id: Some("one".into()), suspended_step_id: None };
    assert_eq!(row_recovery(&interrupted, true), None);
    let notice = row_recovery(&interrupted, false).unwrap();
    assert_eq!((notice.title.as_str(), notice.message.as_str()), ("Check the last step", UNVERIFIED));
    assert_eq!(row_recovery(&two_file_task(directory.path()), false), None);
}
