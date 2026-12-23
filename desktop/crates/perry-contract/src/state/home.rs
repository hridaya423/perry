//! The `home` slice: `HomeModel`. Rows carry what the workspace views read;
//! E10 adds fields here as it ports the views' logic.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::wire::{TargetHint, WaitingInput};

/// `HomeModel.Selection`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Selection {
    Thread { id: Uuid },
    History,
    Tasks,
    Files,
    Routines,
    Suggestions,
    Settings,
    WhatsNew,
    PerryEditor { id: Option<Uuid> },
}

/// `HomeModel.ComposerMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ComposerMode {
    #[default]
    Ask,
    Guide,
    Task,
    Background,
}

/// `HomeModel.ConversationScrollPosition`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ScrollPosition {
    pub offset: f64,
    pub follows_latest: bool,
}

/// `HomeModel.UnsavedInput`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct UnsavedInput {
    pub thread_id: Uuid,
    pub request: WaitingInput,
    pub error: String,
}

/// `HomeModel.PendingQuestion`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PendingQuestion {
    pub text: String,
    pub turn_index: i64,
    pub input_id: Option<Uuid>,
}

/// `HomeModel.QueuedFollowUp`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct QueuedFollowUp {
    pub id: Uuid,
    pub text: String,
}

/// `ConversationAnswer.parts`: prose and fenced code, so code gets a copy button.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnswerPart {
    Text { text: String },
    Code { code: String },
}

/// `PerryThread.Turn`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Turn {
    pub question: String,
    pub answer: String,
    pub at: f64,
    pub answer_parts: Vec<AnswerPart>,
}

/// `PerryThread`, with `HomeModel.draft(for:)`, `displayedTurns(for:)` and the busy flag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ThreadRow {
    pub id: Uuid,
    pub title: String,
    pub created_at: f64,
    pub updated_at: f64,
    pub perry_id: Option<String>,
    pub source_service_id: Option<String>,
    pub waiting_inputs: Vec<WaitingInput>,
    pub draft: String,
    pub displayed_turns: Vec<Turn>,
    pub is_busy: bool,
}

/// `Perry`, a helper with its own thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PerryRow {
    pub id: Uuid,
    pub name: String,
    pub job: String,
    pub thread_id: String,
    pub folder_path: Option<String>,
}

/// `SuggestionCard`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SuggestionRow {
    pub id: Uuid,
    pub title: String,
    pub body: String,
    pub source_perry_id: Option<Uuid>,
    pub source_service_id: Option<String>,
    pub source_service_name: Option<String>,
    pub score: f64,
}

/// `LearnedRoutine`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct RoutineRow {
    pub id: Uuid,
    pub name: String,
    pub app_bundle_ids: Vec<String>,
    pub step_summaries: Vec<String>,
    pub verified_runs: i64,
    pub created_at: f64,
}

/// `MemoryRecord`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct MemoryRow {
    pub id: Uuid,
    pub category: String,
    pub app_bundle_id: Option<String>,
    pub summary: String,
    pub created_at: f64,
    pub subject: Option<String>,
    pub expires_at: Option<f64>,
}

/// One `CompactTargetChooser` row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct TargetChoice {
    pub target: TargetHint,
    /// `CompactTargetChooser.targetName`: the window title, else the app's name.
    pub name: String,
    /// "Application" for an app with no window, else the app's name.
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
pub struct HomeSlice {
    pub new_conversation_target: Option<TargetHint>,
    pub conversation_targets: BTreeMap<Uuid, TargetHint>,
    /// `EnvironmentProbe.availableTargets()` as of the chooser's last appearance or Refresh.
    pub target_choices: Vec<TargetChoice>,
    pub conversation_positions: BTreeMap<Uuid, ScrollPosition>,
    pub onboarding_active: bool,
    pub new_conversation_draft: String,
    pub is_creating_conversation: bool,
    pub search: String,
    pub unsaved_inputs: Vec<UnsavedInput>,
    pub saving_inputs: Vec<Uuid>,
    pub storage_error: Option<String>,
    pub drafts: BTreeMap<Uuid, String>,
    pub pending_questions: BTreeMap<Uuid, PendingQuestion>,
    pub queued_follow_ups: BTreeMap<Uuid, Vec<QueuedFollowUp>>,
    pub paused_queues: Vec<Uuid>,
    pub thread_errors: BTreeMap<Uuid, String>,
    pub threads: Vec<ThreadRow>,
    /// `HomeModel.filteredThreads`, as IDs into `threads`.
    pub filtered_threads: Vec<Uuid>,
    pub perrys: Vec<PerryRow>,
    pub sidebar_selection: Option<Selection>,
    pub composer_mode: ComposerMode,
    pub composer_notice: Option<String>,
    pub working_threads: Vec<Uuid>,
    pub stopping_threads: Vec<Uuid>,
    pub running_threads: Vec<Uuid>,
    pub streaming_answers: BTreeMap<Uuid, String>,
    pub suggestions: Vec<SuggestionRow>,
    pub routines: Vec<RoutineRow>,
    pub remembered: BTreeMap<Uuid, Vec<MemoryRow>>,
    /// `FilesPage`: the work folder, then each helper's folder, as of the last `ListFiles`.
    #[serde(default)]
    pub file_piles: Vec<FilePile>,
}

/// One `FilesPage.Pile`. Its files are newest first; hidden files and folders are left out.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
pub struct FilePile {
    /// "Made by Perry" for the work folder, else the helper's name.
    pub label: String,
    pub root: String,
    pub files: Vec<FileItem>,
}

/// One `FilePileItem`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
pub struct FileItem {
    pub name: String,
    pub path: String,
    /// Seconds since 1970.
    pub modified: f64,
}
