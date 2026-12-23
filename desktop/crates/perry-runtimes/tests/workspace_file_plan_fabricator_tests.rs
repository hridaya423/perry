use perry_core::task_id::TaskId;
use perry_runtimes::execution_plan::{ExecutionPlan, FileTransform, Operation};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_plan_fabricator::WorkspaceFilePlanFabricator;
use perry_runtimes::{CancellationToken, RuntimeError};

async fn plan(goal: &str, workspace: &str, task: &str) -> Result<Option<ExecutionPlan>, RuntimeError> {
    WorkspaceFilePlanFabricator
        .workspace_execution_plan(
            goal,
            &FileUrl::from_path(workspace, false),
            TaskId::new(task),
            &CancellationToken::new(),
        )
        .await
}

fn plan_error_message(result: Result<Option<ExecutionPlan>, RuntimeError>) -> String {
    match result {
        Err(RuntimeError::Plan(error)) => error.message,
        Err(error) => panic!("unexpected error: {error}"),
        Ok(_) => panic!("expected a plan error"),
    }
}

#[tokio::test]
async fn test_plans_canonical_file_request_as_typed_plan() {
    let workspace = FileUrl::from_path("/tmp/perry-planner-typed", false);
    let proposed = WorkspaceFilePlanFabricator
        .workspace_execution_plan(
            r#"create file "notes.txt" with "hello""#,
            &workspace,
            TaskId::new("typed-file"),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let plan = proposed.expect("expected a plan");

    assert_eq!(plan.task_id(), &TaskId::new("typed-file"));
    assert_eq!(plan.goal(), r#"create file "notes.txt" with "hello""#);
    let Operation::Transform { workspace: action_workspace, command } = &plan.actions()[0].operation else {
        panic!("expected a workspace transform");
    };
    assert_eq!(action_workspace, &workspace);
    let FileTransform::CreateUtf8File { path, contents } = command else {
        panic!("expected a UTF-8 file creation");
    };
    assert_eq!(path, "notes.txt");
    assert_eq!(contents, "hello");
}

#[tokio::test]
async fn test_malformed_file_request_fails_without_legacy_fallback() {
    let message = plan_error_message(
        plan("create file named report.txt", "/tmp/perry-planner-malformed", "typed-malformed").await,
    );
    assert!(message.contains("needs one explicit request"));
}

#[tokio::test]
async fn test_non_file_request_returns_nil_honestly() {
    for goal in ["click Save", "rename \"draft.txt\" to \"final.txt\"", "send an email"] {
        let plan = plan(goal, "/tmp/perry-planner-nonfile", "non-file").await.unwrap();
        assert!(plan.is_none(), "{goal}");
    }
}

#[tokio::test]
async fn test_canonical_file_creation_preserves_noise_in_contents() {
    let goal = r#"create file "notes.txt" with "slack remote gui rename folder trash click Save""#;
    let plan = plan(goal, "/tmp/perry-planner-precedence", "typed-precedence").await.unwrap().expect("expected a plan");

    assert_eq!(plan.actions().len(), 1);
    let Operation::Transform { command: FileTransform::CreateUtf8File { path, contents }, .. } =
        &plan.actions()[0].operation
    else {
        panic!("expected a typed file creation action");
    };
    assert_eq!(path, "notes.txt");
    assert_eq!(contents, "slack remote gui rename folder trash click Save");
}

#[tokio::test]
async fn test_canonical_compound_creation_fails_closed_before_other_routing() {
    let goal = r#"create file "notes.txt" with "slack click Save" then move it to trash"#;
    let message = plan_error_message(plan(goal, "/tmp/perry-planner-compound", "typed-compound").await);
    assert!(message.contains("Compound requests require another planner"));
}

#[tokio::test]
async fn test_unquoted_creation_with_contents_fails_closed() {
    for goal in ["create file report.txt with \"hello\"", "create file report.txt with hello"] {
        let message = plan_error_message(plan(goal, "/tmp/perry-planner-unquoted", "typed-unquoted").await);
        assert!(message.contains("needs one explicit request"), "{goal}");
    }
}

#[tokio::test]
async fn test_canonical_creation_rejects_escaping_filename() {
    for name in ["../report.txt", "/tmp/report.txt"] {
        let goal = format!("create file \"{name}\" with \"hello\"");
        let result = plan(&goal, "/tmp/perry-planner-unsafe", "typed-unsafe").await;
        assert!(result.is_err(), "expected unsafe filename to fail closed: {name}");
    }
}

#[tokio::test]
async fn test_typed_canonical_creation_preserves_filename_whitespace() {
    let plan = plan(r#"create file " report.txt " with "hello""#, "/tmp/perry-planner-whitespace", "typed-whitespace")
        .await
        .unwrap()
        .expect("expected a plan");
    let Operation::Transform { command: FileTransform::CreateUtf8File { path, contents }, .. } =
        &plan.actions()[0].operation
    else {
        panic!("expected a typed file creation action");
    };
    assert_eq!(path, " report.txt ");
    assert_eq!(contents, "hello");
}

#[tokio::test]
async fn test_file_request_verbs_match_ignoring_case() {
    for goal in
        [r#"Create a file "notes.txt" with "hello""#, r#"WRITE DOCUMENT "notes.txt""#, r#"Make A File "notes.txt""#]
    {
        let plan = plan(goal, "/tmp/perry-planner-case", "case").await.unwrap().expect(goal);
        let Operation::Transform { command: FileTransform::CreateUtf8File { path, .. }, .. } =
            &plan.actions()[0].operation
        else {
            panic!("expected a UTF-8 file creation for {goal}");
        };
        assert_eq!(path, "notes.txt");
    }
    let message = plan_error_message(plan("CREATE A FILE named report.txt", "/tmp/perry-planner-case", "case").await);
    assert!(message.contains("needs one explicit request"), "{message}");
}
