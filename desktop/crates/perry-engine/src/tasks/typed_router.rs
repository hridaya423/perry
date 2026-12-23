//! `TypedActionRouter`: carries out one approved typed action with the capability its operation needs.

use std::path::PathBuf;
use std::sync::Arc;

use futures::FutureExt;
use futures::future::BoxFuture;
use perry_drivers::models::computer_action::ComputerAction;
use perry_drivers::screen_worker::ScreenWorker;
use perry_guide::routine_replay::RoutineStepBinding;
use perry_platform::identity::{AnchoredFileSystem, SystemAnchoredFileSystem};
use perry_runtimes::CancellationToken;
use perry_runtimes::agent_runtime::{ActionExecutionEvidence, ActionExecutionResult, ExecutableActionExecutor};
use perry_runtimes::errors::RuntimeError;
use perry_runtimes::execution_approval_grant::ApprovedExecutableAction;
use perry_runtimes::execution_plan::{ExecutableAction, Operation, SandboxedCommand};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::{WorkspaceFileExecutionReceipt, WorkspaceFileRuntime};
use perry_runtimes::workspace_path::{PathStyle, same_native_path};

use crate::integrations::writes::RemoteIntegrationActionRuntime;

pub type AskUser =
    Arc<dyn Fn(String, Vec<String>, CancellationToken) -> BoxFuture<'static, Result<(), RuntimeError>> + Send + Sync>;
pub type RunCodingTask =
    Arc<dyn Fn(String, PathBuf, String) -> BoxFuture<'static, Result<(), RuntimeError>> + Send + Sync>;
pub type JournaledTransforms = Arc<
    dyn Fn(
            ExecutableAction,
            CancellationToken,
        ) -> BoxFuture<'static, Result<WorkspaceFileExecutionReceipt, RuntimeError>>
        + Send
        + Sync,
>;
pub type BindComputerCommand =
    Arc<dyn Fn(ExecutableAction) -> BoxFuture<'static, Result<Option<RoutineStepBinding>, RuntimeError>> + Send + Sync>;

#[derive(Clone, Default)]
pub struct TypedActionRouter {
    pub worker: Option<Arc<dyn ScreenWorker>>,
    pub workspace: Option<PathBuf>,
    pub remote_integrations: Option<RemoteIntegrationActionRuntime>,
    pub ask_user: Option<AskUser>,
    pub run_coding_task: Option<RunCodingTask>,
    pub journaled_transforms: Option<JournaledTransforms>,
    pub bind_computer_command: Option<BindComputerCommand>,
}

fn failure(message: impl Into<String>) -> RuntimeError {
    RuntimeError::execution(message)
}

impl TypedActionRouter {
    async fn route(
        &self,
        approved_action: &ApprovedExecutableAction,
        cancel: CancellationToken,
    ) -> Result<ActionExecutionResult, RuntimeError> {
        let action = &approved_action.action;
        match &action.operation {
            Operation::Transform { workspace, .. } => {
                let resolved = |url: &FileUrl| {
                    url.to_native(PathStyle::NATIVE).map(|path| SystemAnchoredFileSystem.resolve(&path))
                };
                let bound = self.workspace.as_ref().map(|base| SystemAnchoredFileSystem.resolve(base));
                let Some(base) = bound.filter(|base| {
                    resolved(workspace).is_some_and(|planned| same_native_path(base, &planned, PathStyle::NATIVE))
                }) else {
                    return Err(failure("typed transform is not bound to this executor's workspace"));
                };
                if let Some(journaled) = &self.journaled_transforms {
                    let receipt = journaled(action.clone(), cancel).await?;
                    return Ok(ActionExecutionResult::with_evidence(
                        action,
                        Some(ActionExecutionEvidence::WorkspaceFile(receipt)),
                        true,
                    ));
                }
                WorkspaceFileRuntime::new(&FileUrl::from_native(&base, true))
                    .execute_approved(approved_action, &cancel)
                    .await
            }
            Operation::Computer { window, command } => {
                let Some(worker) = &self.worker else {
                    return Err(failure("Perry can’t control apps right now. Restart Perry."));
                };
                let binding = match &self.bind_computer_command {
                    Some(bind) => bind(action.clone()).await?,
                    None => None,
                };
                let command = binding.as_ref().map_or(command, |binding| &binding.command);
                let computer_action =
                    ComputerAction::from_command(action.id.raw_value(), command, Some(window.clone()))
                        .map_err(|error| failure(error.to_string()))?;
                let result = worker.execute(&computer_action).await.map_err(|error| failure(error.to_string()))?;
                if !result.success {
                    return Err(failure(result.message));
                }
                Ok(ActionExecutionResult::with_evidence(
                    action,
                    binding.and_then(|binding| binding.baseline_sha256).map(ActionExecutionEvidence::WindowBaseline),
                    false,
                ))
            }
            Operation::Integration { .. } => {
                let Some(remote) = &self.remote_integrations else {
                    return Err(failure("no remote integration capability is configured"));
                };
                remote.execute(approved_action).await.map_err(|error| failure(error.to_string()))
            }
            Operation::Shell { workspace, command, .. } => match command {
                SandboxedCommand::CodingTask { runtime_id, prompt } => {
                    let Some(run) = &self.run_coding_task else {
                        return Err(failure("No coding agent is set up. Choose one in Settings > Brain."));
                    };
                    let directory = workspace.to_native(PathStyle::NATIVE).unwrap_or_default();
                    run(runtime_id.clone(), directory, prompt.clone()).await?;
                    Ok(ActionExecutionResult::new(action))
                }
                SandboxedCommand::RegisteredCommand { .. } => {
                    Err(failure("registered commands are not executable yet"))
                }
            },
            Operation::AskUser { prompt, choices } => {
                let Some(ask) = &self.ask_user else {
                    return Err(failure("no ask-user surface is configured"));
                };
                ask(prompt.clone(), choices.clone(), cancel).await?;
                Ok(ActionExecutionResult::new(action))
            }
        }
    }
}

impl ExecutableActionExecutor for TypedActionRouter {
    fn execute<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ActionExecutionResult, RuntimeError>> {
        self.route(approved_action, cancel).boxed()
    }
}
