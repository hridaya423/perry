use perry_core::TrustTier;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::BoxFuture;
use crate::agent_runtime::ActionExecutionResult;
use crate::do_supervisor::ConfirmationRequest;
use crate::execution_approval_grant::ApprovedExecutableAction;
use crate::execution_plan::{ExecutableAction, WindowIdentity};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ScreenshotCoordinateSpace {
    #[default]
    ScreenPoints,
    WindowPixels,
}

impl ScreenshotCoordinateSpace {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::ScreenPoints => "screenPoints",
            Self::WindowPixels => "windowPixels",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScreenContext {
    pub front_app_bundle_id: Option<String>,
    pub front_window_title: Option<String>,
    pub accessibility_snapshot: Option<String>,
    pub screenshot_reference_id: Option<String>,
    pub screenshot_jpeg_data: Option<Vec<u8>>,
    pub screenshot_mime_type: String,
    pub screenshot_coordinate_space: ScreenshotCoordinateSpace,
    pub spatial_region_description: Option<String>,
    pub app_skill_context: Option<String>,
    pub memory_context: Option<String>,
    pub remote_integration_context: Option<String>,
    pub target_window: Option<WindowIdentity>,
}

impl Default for ScreenContext {
    fn default() -> Self {
        Self::empty()
    }
}

impl ScreenContext {
    pub fn empty() -> Self {
        Self {
            front_app_bundle_id: None,
            front_window_title: None,
            accessibility_snapshot: None,
            screenshot_reference_id: None,
            screenshot_jpeg_data: None,
            screenshot_mime_type: "image/jpeg".into(),
            screenshot_coordinate_space: ScreenshotCoordinateSpace::ScreenPoints,
            spatial_region_description: None,
            app_skill_context: None,
            memory_context: None,
            remote_integration_context: None,
            target_window: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepResult {
    pub step_id: String,
    pub success: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerificationStatus {
    NotRequired,
    Verified { evidence: String },
    Unverified { reason: String },
}

impl VerificationStatus {
    pub fn verified(evidence: impl Into<String>) -> Self {
        Self::Verified { evidence: evidence.into() }
    }

    pub fn unverified(reason: impl Into<String>) -> Self {
        Self::Unverified { reason: reason.into() }
    }
}

/// Checks an action's postcondition independently of the executor. `cancel` fires when the
/// supervisor stops.
pub trait TypedActionVerifier: Send + Sync {
    fn verify<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        result: &'a ActionExecutionResult,
        context: &'a ScreenContext,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, VerificationStatus>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NoOpTypedActionVerifier;

impl TypedActionVerifier for NoOpTypedActionVerifier {
    fn verify<'a>(
        &'a self,
        _approved_action: &'a ApprovedExecutableAction,
        _result: &'a ActionExecutionResult,
        _context: &'a ScreenContext,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, VerificationStatus> {
        Box::pin(async { VerificationStatus::NotRequired })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypedDoEvent {
    ActionStarted { index: usize, action: ExecutableAction, tier: TrustTier },
    Verification { action: ExecutableAction, status: VerificationStatus },
}

#[derive(Debug, Clone)]
pub enum DoEvent {
    Planned { steps: usize },
    Started,
    Paused,
    Resumed,
    Steered(String),
    ConfirmationRequested(ConfirmationRequest),
    ConfirmationAccepted(Uuid),
    Completed { steps_run: usize },
    Stopped { reason: String },
    Failed { step_summary: String, reason: String },
}
