//! The `session` slice: `SessionController.state` with the values views derive from it.

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::wire::{Tier, WaitingInput};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SessionSlice {
    pub state: SessionView,
    /// `AppController.sessionStatus`.
    pub status_line: String,
    /// `AppController.transcriptPreview`.
    pub transcript_preview: String,
}

impl Default for SessionSlice {
    fn default() -> Self {
        Self { state: SessionView::Idle, status_line: String::new(), transcript_preview: String::new() }
    }
}

/// `SessionState`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SessionView {
    Idle,
    Invoking { id: Uuid, started_at: f64 },
    Guiding(GuideView),
    Asking(AskView),
    Talking(TalkView),
    Executing(ExecutionView),
    Reporting { task_id: Uuid, summary: String, outcome: ReportOutcome },
    Failed { task_id: Option<Uuid>, goal: Option<String>, message: String },
}

/// `GuideSessionState`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct GuideView {
    pub id: Uuid,
    pub thread_id: Uuid,
    pub goal: String,
    pub started_at: f64,
    pub app_bundle_id: Option<String>,
    pub planned_steps: Vec<String>,
    pub steps: Vec<String>,
    pub presented_step_ids: Vec<Uuid>,
    pub actionable_step_ids: Vec<Uuid>,
}

/// `AskSessionState`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AskView {
    pub id: Uuid,
    pub thread_id: Option<Uuid>,
    pub pending_guide_request: Option<WaitingInput>,
    pub started_at: f64,
    pub question: String,
    pub answer_text: Option<String>,
    pub follow_up_prompt: Option<String>,
    pub turn_count: i64,
    pub is_working: bool,
}

/// `TalkSessionState`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct TalkView {
    pub id: Uuid,
    pub thread_id: Option<Uuid>,
    pub started_at: f64,
    pub transcript: String,
    pub answer_text: Option<String>,
    pub turn_count: i64,
    pub is_listening: bool,
    pub is_working: bool,
}

/// `ExecutionPhase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionPhase {
    Starting,
    Running,
    Paused,
    AwaitingApproval,
    Verifying,
    Stopping,
}

/// `ExecutionFinalizationPhase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FinalizationPhase {
    Verifying,
    Stopping,
}

/// `ExecutionLifecycle`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Lifecycle {
    Starting,
    Running,
    Paused,
    AwaitingApproval { id: Uuid, action_summary: String, tier: Tier },
    Verifying,
    Stopping,
    Finalizing { phase: FinalizationPhase },
}

/// `ExecutionStepEvidence`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct StepEvidence {
    pub id: String,
    pub summary: String,
    pub tier: Tier,
    pub reversible: bool,
    pub started_at: f64,
    pub index: i64,
    pub verification_note: Option<String>,
}

/// `ExecutionVerificationEvidence`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VerificationEvidence {
    pub step_id: String,
    pub verified: bool,
    pub warning: Option<String>,
    pub evidence: Option<String>,
}

/// `DoOutcome`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Completed { steps_run: i64 },
    Blocked { reason: String },
    Failed { step_summary: String, reason: String },
}

/// `ExecutionSessionState` plus its computed properties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ExecutionView {
    pub task_id: Uuid,
    pub goal: String,
    pub started_at: f64,
    pub app_bundle_id: Option<String>,
    pub provider_route: Option<String>,
    pub workspace: String,
    pub lifecycle: Lifecycle,
    pub step_evidence: Vec<StepEvidence>,
    pub verification_evidence: Vec<VerificationEvidence>,
    pub initial_warnings: Vec<String>,
    pub total_steps: i64,
    pub stop_requested: bool,
    pub finalization_outcome: Option<Outcome>,
    pub phase: ExecutionPhase,
    pub progress: f64,
    pub current_tier: Option<Tier>,
    pub is_finalized: bool,
    pub pending_approval_id: Option<Uuid>,
}

/// `ReportOutcome`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReportOutcome {
    Completed,
    Stopped,
}
