//! The `onboarding` slice: `OnboardingDirector`, `InterviewModel` and `InterviewListener`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::wire::PermissionState;

/// `OnboardingDirector.Beat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Beat {
    Hello,
    Brain,
    Access,
    Interview,
    FirstGoal,
}

/// `OnboardingDirector.Direction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Forward,
    Backward,
}

/// `PerryPermissionSnapshot`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PermissionSnapshot {
    pub accessibility: bool,
    pub screen_recording: PermissionState,
    pub microphone: PermissionState,
    pub input_monitoring: bool,
}

/// `InterviewModel.MemoryService`, by raw value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub enum MemoryService {
    #[serde(rename = "ChatGPT")]
    ChatGpt,
    #[serde(rename = "Claude")]
    Claude,
}

/// `InterviewModel.Step`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InterviewStep {
    Pronounce,
    Question { index: i64 },
    ImportOffer,
    ImportConsent { service: MemoryService },
    Importing { service: MemoryService },
    Summary,
    Done,
}

/// `InterviewModel.Facts`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct Facts {
    pub name: String,
    pub work: String,
    pub apps: String,
    pub goal: String,
    pub spoken: String,
    pub style: String,
}

/// `LearnedFact`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LearnedFact {
    pub text: String,
    pub kind: String,
    pub subject: String,
    pub days: Option<i64>,
}

/// `InterviewModel.Note`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Note {
    pub id: Uuid,
    pub fact: LearnedFact,
    pub kept: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct InterviewView {
    pub step: InterviewStep,
    pub reaction: Option<String>,
    pub extracting: bool,
    pub thinking: bool,
    pub draft: String,
    pub facts: Facts,
    pub notes: Vec<Note>,
    pub import_failed: bool,
    pub summary_lines: Vec<String>,
    pub question_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct OnboardingSlice {
    pub beat: Option<Beat>,
    pub direction: Direction,
    pub permissions: Option<PermissionSnapshot>,
    pub choosing_brain: bool,
    pub interview: Option<InterviewView>,
    pub listening: bool,
    pub heard: String,
}
