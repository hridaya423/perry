//! Fixture states for visual tests, from `App/DebugStateFixtures.swift` and
//! `App/DebugActivityFixture.swift`. The session state of each fixture uses
//! engine types, so `perry_engine::fixtures` builds it.

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::card::NotchCard;
use crate::state::activity::{ActivityPhase, ActivitySlice, ActivityStep};
use crate::wire::Tier;

/// `DebugStateFixture`, by raw value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum StateFixture {
    Loading,
    Empty,
    PermissionDenied,
    RuntimeMissing,
    Planning,
    Running,
    Paused,
    ApprovalOrange,
    ApprovalRed,
    Verified,
    Unverified,
    Failed,
    Recovered,
    Erased,
}

pub const FIXTURE_TASK_ID: Uuid = Uuid::from_u128(0xD1);
pub const FIXTURE_APPROVAL_ID: Uuid = Uuid::from_u128(0xA1);

impl StateFixture {
    pub const ALL: [StateFixture; 14] = [
        Self::Loading,
        Self::Empty,
        Self::PermissionDenied,
        Self::RuntimeMissing,
        Self::Planning,
        Self::Running,
        Self::Paused,
        Self::ApprovalOrange,
        Self::ApprovalRed,
        Self::Verified,
        Self::Unverified,
        Self::Failed,
        Self::Recovered,
        Self::Erased,
    ];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Empty => "empty",
            Self::PermissionDenied => "permission-denied",
            Self::RuntimeMissing => "runtime-missing",
            Self::Planning => "planning",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::ApprovalOrange => "approval-orange",
            Self::ApprovalRed => "approval-red",
            Self::Verified => "verified",
            Self::Unverified => "unverified",
            Self::Failed => "failed",
            Self::Recovered => "recovered",
            Self::Erased => "erased",
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|fixture| fixture.raw_value() == raw)
    }

    /// `init?(arguments:)`: the value after `--perry-debug-state`.
    pub fn from_arguments(arguments: &[String]) -> Option<Self> {
        let index = arguments.iter().position(|argument| argument == "--perry-debug-state")?;
        Self::from_raw_value(arguments.get(index + 1)?)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Loading => "Loading",
            Self::Empty => "Empty",
            Self::PermissionDenied => "Permission denied",
            Self::RuntimeMissing => "Runtime missing",
            Self::Planning => "Planning",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::ApprovalOrange => "Approval (orange)",
            Self::ApprovalRed => "Approval (red)",
            Self::Verified => "Verified",
            Self::Unverified => "Unverified",
            Self::Failed => "Failed",
            Self::Recovered => "Recovered",
            Self::Erased => "Erased",
        }
    }

    pub fn status_text(self) -> Option<&'static str> {
        match self {
            Self::Loading => Some("Reading the screen before I answer…"),
            Self::Empty => Some("Press ⌥⌘P when you want Perry."),
            Self::RuntimeMissing => {
                Some("Perry can't find a usable runtime. Open Settings → Runtimes to install or repair one.")
            }
            Self::Planning => Some("Planning the first safe step…"),
            Self::Running => Some("Working: 2 of 5 steps done."),
            Self::Paused => Some("Paused — resume when you're ready."),
            Self::Verified => Some("Checked: both files moved and contents unchanged."),
            Self::Unverified => Some("Finished, but I couldn't verify the result — check before relying on it."),
            Self::Failed => Some("Stopped: the target window closed before the second step."),
            Self::Recovered => Some("Recovered the interrupted task after relaunch; no step replayed."),
            Self::Erased => Some("All Perry data erased."),
            Self::PermissionDenied | Self::ApprovalOrange | Self::ApprovalRed => None,
        }
    }

    /// The intent card the fixture shows, with `FIXTURE_APPROVAL_ID` as its ID.
    pub fn intent_card(self) -> Option<NotchCard> {
        match self {
            Self::ApprovalOrange => Some(NotchCard::IntentCard {
                title: "Move 2 files into Archive?".into(),
                detail: Some("Both files keep their contents; nothing else changes.".into()),
                tier: Tier::Orange,
                target_summary: "draft-a.txt, draft-b.txt → ~/Documents/Archive".into(),
                required_phrase: None,
                approve_label: Some("Move files".into()),
                always_allow_label: None,
                reversible: Some(true),
            }),
            Self::ApprovalRed => Some(NotchCard::IntentCard {
                title: "Empty the Trash?".into(),
                detail: Some("Perry can’t undo this.".into()),
                tier: Tier::Red,
                target_summary: "Trash — 34 items".into(),
                required_phrase: None,
                approve_label: Some("Empty Trash".into()),
                always_allow_label: None,
                reversible: Some(false),
            }),
            _ => None,
        }
    }
}

/// `PerryDebugLaunchSurface`, by raw value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum LaunchSurface {
    Settings,
    Onboarding,
    Session,
    Activity,
    GuideControls,
    History,
    Notch,
    IntentCard,
    BackgroundTasksStorageError,
}

/// `PerryDebugLaunchSurface.intentCardFixture`.
pub fn intent_card_surface() -> NotchCard {
    NotchCard::IntentCard {
        title: "Rename 12 screenshots in ~/PerryDemo".into(),
        detail: Some("1. Observe Desktop\n2. Select screenshot files\n3. Rename each with its date".into()),
        tier: Tier::Orange,
        target_summary: "12 files".into(),
        required_phrase: None,
        approve_label: Some("Run".into()),
        always_allow_label: None,
        reversible: Some(true),
    }
}

/// `ForegroundTaskController.debugShowActivityFixture`, started at `now` (Unix seconds).
pub fn activity_fixture(now: f64) -> ActivitySlice {
    let step = |id: &str, summary: &str, tier: Tier, offset: f64, verification: Option<&str>| ActivityStep {
        id: id.into(),
        summary: summary.into(),
        tier,
        reversible: true,
        timestamp: now + offset,
        verification: verification.map(str::to_owned),
    };
    ActivitySlice {
        phase: ActivityPhase::Working,
        title: "UI test fixture".into(),
        detail: "Long task fixture · running".into(),
        progress: Some(0.42),
        tier: Some(Tier::Yellow),
        started_at: Some(now),
        is_expanded: true,
        steps: vec![
            step(
                "fixture-inspect",
                "Inspect the active window and collect a bounded snapshot",
                Tier::Green,
                -18.0,
                Some("Checked: fixture snapshot ready"),
            ),
            step("fixture-plan", "Plan the next safe action from the current task state", Tier::Yellow, -12.0, None),
            step("fixture-prepare", "Prepare the staged result for review", Tier::Orange, -6.0, None),
            step("fixture-report", "Report the verified result and keep the task visible", Tier::Yellow, 0.0, None),
        ],
        steering_available: true,
        take_over_available: true,
        stop_available: true,
        ..ActivitySlice::default()
    }
}
