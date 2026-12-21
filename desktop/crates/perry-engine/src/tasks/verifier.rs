//! `CompositeActionVerifier`: checks each typed action's postcondition independently.

use std::path::PathBuf;
use std::sync::Arc;

use futures::FutureExt;
use futures::future::BoxFuture;
use perry_drivers::screen_worker::ScreenWorker;
use perry_platform::identity::{AnchoredFileSystem, SystemAnchoredFileSystem};
use perry_runtimes::CancellationToken;
use perry_runtimes::agent_runtime::{ActionExecutionEvidence, ActionExecutionResult};
use perry_runtimes::execution_approval_grant::ApprovedExecutableAction;
use perry_runtimes::execution_plan::{ExecutableAction, Operation, Postcondition, WindowIdentity};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::runtime_types::{ScreenContext, TypedActionVerifier, VerificationStatus};
use perry_runtimes::workspace_file_runtime::WorkspaceFileVerifier;
use perry_runtimes::workspace_path::{PathStyle, contained_join};
use sha2::{Digest, Sha256};

pub struct CompositeActionVerifier {
    workspace: PathBuf,
    worker: Option<Arc<dyn ScreenWorker>>,
    workspace_verifier: WorkspaceFileVerifier,
}

impl CompositeActionVerifier {
    pub fn new(workspace: &std::path::Path, worker: Option<Arc<dyn ScreenWorker>>) -> Self {
        Self {
            workspace: SystemAnchoredFileSystem.resolve(workspace),
            worker,
            workspace_verifier: WorkspaceFileVerifier::new(&FileUrl::from_native(workspace, true), None),
        }
    }

    fn verify_shell_postcondition(&self, action: &ExecutableAction) -> VerificationStatus {
        let Postcondition::WorkspaceFileContents { path, contents } = &action.postcondition else {
            return VerificationStatus::unverified("the shell action has no workspace postcondition");
        };
        let Some(file) = contained_join(&self.workspace, path, PathStyle::NATIVE) else {
            return VerificationStatus::unverified("the workspace postcondition escapes the workspace");
        };
        let Ok(data) = std::fs::read(&file) else {
            return VerificationStatus::unverified("the expected workspace result could not be read back");
        };
        if data != contents.as_bytes() {
            return VerificationStatus::unverified("the workspace result does not contain the expected contents");
        }
        VerificationStatus::verified("the workspace result was read back with the expected contents")
    }

    async fn verify_computer_postcondition(
        &self,
        action: &ExecutableAction,
        window: &WindowIdentity,
        result: &ActionExecutionResult,
    ) -> VerificationStatus {
        let Some(worker) = &self.worker else {
            return VerificationStatus::unverified("no live window reader is attached to this session");
        };
        let Ok(capture) = worker.capture(None, true).await else {
            return VerificationStatus::unverified("the target window could not be re-observed");
        };
        let target = &capture.target;
        if target.process_id != window.process_id
            || target.window_id != i64::from(window.window_id)
            || target.bundle_id.to_lowercase() != window.bundle_id.to_lowercase()
        {
            return VerificationStatus::unverified("the target window changed since the plan was made");
        }
        match &action.postcondition {
            Postcondition::ElementValue(expected) => {
                let in_labels = capture.accessibility_snapshot_model.as_ref().is_some_and(|model| {
                    model
                        .elements
                        .iter()
                        .filter_map(|element| element.label.as_deref())
                        .any(|label| label.contains(expected.as_str()))
                });
                let in_text =
                    capture.accessibility_snapshot.as_deref().is_some_and(|text| text.contains(expected.as_str()));
                if !in_labels && !in_text {
                    return VerificationStatus::unverified("the typed text was not observed in the window");
                }
                VerificationStatus::verified("the typed text was observed in the window's accessibility tree")
            }
            Postcondition::VisualChange { baseline_sha256 } => {
                let baseline = match &result.evidence {
                    Some(ActionExecutionEvidence::WindowBaseline(before_step)) => before_step,
                    _ => baseline_sha256,
                };
                if capture.screenshot_data.is_empty() {
                    return VerificationStatus::unverified("the window could not be re-screenshotted");
                }
                let digest: String =
                    Sha256::digest(&capture.screenshot_data).iter().map(|byte| format!("{byte:02x}")).collect();
                if &digest == baseline {
                    return VerificationStatus::unverified("the window did not visibly change");
                }
                VerificationStatus::verified("the window visibly changed after the action")
            }
            _ => VerificationStatus::unverified("the computer action has no observable postcondition"),
        }
    }
}

fn verify_integration_postcondition(action: &ExecutableAction, result: &ActionExecutionResult) -> VerificationStatus {
    let Postcondition::IntegrationResource { expected_text, .. } = &action.postcondition else {
        return VerificationStatus::unverified("the integration action has no resource postcondition");
    };
    let body = match &result.evidence {
        Some(ActionExecutionEvidence::IntegrationResponse(data)) => std::str::from_utf8(data).ok(),
        _ => None,
    };
    let Some(body) = body else {
        return VerificationStatus::unverified("the service returned no response body to verify");
    };
    if !body.contains(expected_text.as_str()) {
        return VerificationStatus::unverified("the service response did not echo the written content");
    }
    VerificationStatus::verified("the service response echoed the written content")
}

impl TypedActionVerifier for CompositeActionVerifier {
    fn verify<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        result: &'a ActionExecutionResult,
        context: &'a ScreenContext,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, VerificationStatus> {
        async move {
            let action = &approved_action.action;
            if result.action_id != action.id || result.operation != action.operation {
                return VerificationStatus::unverified("the typed executor returned a mismatched action");
            }
            match &action.operation {
                Operation::Transform { .. } => {
                    self.workspace_verifier.verify(approved_action, result, context, cancel).await
                }
                Operation::Shell { .. } => self.verify_shell_postcondition(action),
                Operation::Computer { window, .. } => self.verify_computer_postcondition(action, window, result).await,
                Operation::Integration { .. } => verify_integration_postcondition(action, result),
                Operation::AskUser { .. } => VerificationStatus::verified("the user answered the question"),
            }
        }
        .boxed()
    }
}
