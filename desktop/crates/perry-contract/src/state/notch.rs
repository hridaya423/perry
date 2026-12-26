//! The `notch` slice: `NotchPresentation`, `NotchExpansion`, the layout and the status pill.

pub use perry_overlay::notch_layout::Mode as LayoutMode;
use perry_platform::geometry::Rect;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::card::NotchEntry;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct NotchSlice {
    pub entries: Vec<NotchEntry>,
    pub shows_interaction: bool,
    /// The highest-priority entry, the latest one on ties.
    pub current: Option<Uuid>,
    pub open: bool,
    pub content_shown: bool,
    pub peeking: bool,
    pub onboarding_height: Option<f64>,
    pub peek_height: Option<f64>,
    pub peek_thread: Option<Uuid>,
    pub layout_mode: LayoutMode,
    pub panel_frame: Rect,
    pub status_pill: Option<StatusPill>,
    /// `PeekRow.rows(model:presentation:)`: at most two rows, built by the engine.
    pub peek_rows: Vec<PeekRow>,
    /// `NotchPresence.showRestingDotIfNeeded`: the eyes drawn in the resting notch.
    #[serde(default)]
    pub resting_eyes: bool,
}

impl Default for NotchSlice {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            shows_interaction: true,
            current: None,
            open: false,
            content_shown: false,
            peeking: false,
            onboarding_height: None,
            peek_height: None,
            peek_thread: None,
            layout_mode: LayoutMode::Workspace,
            panel_frame: Rect::default(),
            status_pill: None,
            peek_rows: Vec::new(),
            resting_eyes: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StatusLine {
    pub id: Uuid,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StatusPill {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub line: Option<StatusLine>,
    pub listening_for_wake: bool,
    pub is_recording: bool,
    pub background_count: i64,
    pub awaiting_approval: i64,
    /// "1 task" or "N tasks"; `None` when no background task runs.
    pub count_label: Option<String>,
    /// "1 needs review" or "N need review"; `None` when nothing waits.
    pub review_label: Option<String>,
    pub accessibility_label: String,
}

/// `PeekRow.Kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PeekRowKind {
    NeedsYou,
    Setup,
    Task { working: bool },
    Perry,
    Suggestion,
}

/// One row of the notch peek (`App/Notch/NotchPeekView.swift:6-19`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PeekRow {
    /// An entry id, a thread id, a background record id, `perry.setup`, a Perry id or a suggestion id.
    pub id: String,
    pub kind: PeekRowKind,
    pub title: String,
    pub status: String,
    pub brand: Option<String>,
}
