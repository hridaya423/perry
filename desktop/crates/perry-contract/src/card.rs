//! What the notch shows in place of `NotchPresentation`'s `AnyView` content.

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::wire::Tier;

/// `NotchPresentation.Priority`; later variants win.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NotchPriority {
    Activity,
    Voice,
    Guide,
    Routine,
    Approval,
}

/// SwiftUI `ButtonRole`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ButtonRole {
    Destructive,
    Cancel,
}

/// `NotchDialog.Action` without its closure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DialogAction {
    pub title: String,
    pub role: Option<ButtonRole>,
}

/// One variant per Mac presenter, each with only the data its view reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NotchCard {
    /// `AgentActivityStripView`; reads the `activity` slice.
    ActivityStrip,
    /// `GuideControlsView`; reads the `guide_controls` slice.
    GuideControls,
    /// `IntentCardView`. Answers `Approve` (`ApproveTyped` on a red card), `Deny` or `AlwaysAllow`.
    IntentCard {
        title: String,
        detail: Option<String>,
        tier: Tier,
        target_summary: String,
        required_phrase: Option<String>,
        approve_label: Option<String>,
        always_allow_label: Option<String>,
        reversible: Option<bool>,
    },
    /// `NotchDialogView`. Answers `DialogAction { index }` or `Cancel`.
    Dialog {
        title: String,
        message: Option<String>,
        cancel_title: String,
        actions: Vec<DialogAction>,
        confirms_on_return: bool,
    },
    /// `TaskQuestionView`, at most three choices. Answers `Choose { index }` or `Cancel`.
    TaskQuestion { prompt: String, choices: Vec<String> },
    /// `RoutineReviewView`; reads the `routine_review` slice.
    RoutineReview,
    /// `RoutineOfferView`. Answers `ShowMe` or `NotNow`.
    RoutineOffer,
    /// The conversation voice surface; reads the `talk` slice.
    Voice,
    /// `WorkspaceTaskApprovalView` for a background task. Answers `Approve` or `Deny`.
    BackgroundApproval { record_id: String, revision: Uuid },
}

/// What the person chose on a card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NotchAnswer {
    /// Approves a card below red. A red card refuses it.
    Approve,
    /// Approves a red card with the phrase the person typed; any other phrase denies it.
    ApproveTyped {
        phrase: String,
    },
    Deny,
    AlwaysAllow,
    DialogAction {
        index: u32,
    },
    Choose {
        index: u32,
    },
    Cancel,
    ShowMe,
    NotNow,
}

/// `NotchPresentation.Entry` without its view and closure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct NotchEntry {
    pub id: Uuid,
    pub priority: NotchPriority,
    pub title: Option<String>,
    pub card: NotchCard,
    pub preserves_workspace: bool,
    pub content_height: Option<f64>,
}
