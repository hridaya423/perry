use std::sync::LazyLock;

use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use regex::Regex;
use tokio_util::sync::CancellationToken;

use crate::errors::{PlanError, RuntimeError};
use crate::execution_plan::{ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition};
use crate::file_url::FileUrl;
use crate::workspace_file_runtime::WorkspaceFileRuntime;

static CREATION_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\A\s*(?:create|make|write)\s+(?:a\s+)?(?:file|document)\b").unwrap());
static SUPPORTED_REQUEST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\A\s*(?:create|make|write)\s+(?:a\s+)?(?:file|document)\s+"([^"]+)"(?:\s+with\s+"([^"]*)")?\s*\z"#,
    )
    .unwrap()
});

/// Turns one explicit file-creation request into a one-action plan, and nothing else.
#[derive(Debug, Default, Clone, Copy)]
pub struct WorkspaceFilePlanFabricator;

impl WorkspaceFilePlanFabricator {
    pub const ID: &'static str = "local.task-planner";

    /// `None` when `goal` is not a file request; an error when it is one but not in the
    /// supported form.
    pub async fn workspace_execution_plan(
        &self,
        goal: &str,
        workspace: &FileUrl,
        task_id: TaskId,
        cancel: &CancellationToken,
    ) -> Result<Option<ExecutionPlan>, RuntimeError> {
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let Some((name, contents)) = canonical_file_request(goal)? else {
            return Ok(None);
        };
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let action = ExecutableAction::new(
            perry_core::uuid_string(uuid::Uuid::new_v4()),
            goal,
            ApprovalScope::Action,
            Operation::Transform {
                workspace: workspace.clone(),
                command: FileTransform::CreateUtf8File { path: name, contents: contents.clone() },
            },
            Postcondition::FileContents(contents),
        )?;
        Ok(Some(ExecutionPlan::new(task_id, goal, vec![action], [ExecutionScope::WorkspaceWrite])?))
    }
}

fn canonical_file_request(goal: &str) -> Result<Option<(String, String)>, PlanError> {
    if !CREATION_PREFIX.is_match(goal) {
        return Ok(None);
    }
    let captures = SUPPORTED_REQUEST.captures(goal).ok_or_else(|| {
        PlanError::new(
            "The local file planner needs one explicit request, such as create file \"report.txt\" with \"contents\". Compound requests require another planner.",
        )
    })?;
    let name = captures[1].to_owned();
    let contents = captures.get(2).map_or_else(String::new, |found| found.as_str().to_owned());
    if contents.len() > WorkspaceFileRuntime::MAXIMUM_FILE_CREATION_BYTES {
        return Err(PlanError::new("File contents exceed the 8 MiB workspace limit. Use a smaller file."));
    }
    Ok(Some((name, contents)))
}
