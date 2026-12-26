//! `CommandRouter.decide`: where a spoken or typed command goes. Carrying a
//! route out needs the app's controllers and is E15's.

use perry_guide::guide_support::{GuideIntentParser, Intent};
use uuid::Uuid;

use crate::session::controller::{ExecutionLifecycle, SessionState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    ShowPanel,
    Status(String),
    Steer(String),
    Dismiss,
    AskInGuide { request: String, full: bool },
    Ask(String),
    Guide(String),
    ShowEverything(String),
    DoTask(String),
    OfferTask(String),
}

pub enum SpokenRequest {
    ConfirmRecording,
    ListRoutines,
    Tasks,
}

impl SpokenRequest {
    pub fn parse(text: &str) -> Option<Self> {
        let lower = text.trim().to_ascii_lowercase();
        let phrase = lower.strip_suffix(['.', '!']).unwrap_or(&lower);
        match phrase.strip_prefix("please ").unwrap_or(phrase) {
            "record a routine" => Some(Self::ConfirmRecording),
            "list my routines" => Some(Self::ListRoutines),
            "show my tasks" => Some(Self::Tasks),
            _ => None,
        }
    }
}

pub const TASK_MOVED_ON: &str = "That task already moved on. Hold the shortcut again to steer the current one.";
pub const CANNOT_TAKE_DIRECTION: &str = "I can’t take direction right now. Use the task controls, or say “stop”.";
pub const TASK_STARTED_WHILE_SPEAKING: &str =
    "A task started while you were speaking. Hold the shortcut again to steer it.";

pub fn decide(command_text: Option<&str>, state: &SessionState, voice_task_scope: Option<Uuid>) -> Route {
    let Some(text) = command_text.filter(|text| !text.is_empty()) else {
        return Route::ShowPanel;
    };
    let intent = GuideIntentParser::parse(text);
    if let Some(scope) = voice_task_scope {
        let SessionState::Executing(execution) = state else {
            return Route::Status(TASK_MOVED_ON.into());
        };
        if execution.task_id != scope {
            return Route::Status(TASK_MOVED_ON.into());
        }
        if intent == Intent::Dismiss {
            return Route::Dismiss;
        }
        if !matches!(execution.lifecycle(), ExecutionLifecycle::Running | ExecutionLifecycle::Paused) {
            return Route::Status(CANNOT_TAKE_DIRECTION.into());
        }
        return Route::Steer(text.into());
    }
    if let SessionState::Asking(ask) = state {
        return match intent {
            Intent::Dismiss => Route::Dismiss,
            Intent::Guide { .. } => Route::AskInGuide { request: text.into(), full: false },
            Intent::ShowEverything { .. } => Route::AskInGuide { request: text.into(), full: true },
            Intent::DoTask { goal } => {
                let bare = goal == perry_core::text::trim(text);
                Route::OfferTask(if bare { ask.question.clone() } else { goal })
            }
            Intent::NotAGuideRequest => Route::Ask(text.into()),
        };
    }
    if matches!(state, SessionState::Executing(_)) {
        return Route::Status(TASK_STARTED_WHILE_SPEAKING.into());
    }
    match intent {
        Intent::Guide { goal } => Route::Guide(goal),
        Intent::ShowEverything { goal } => Route::ShowEverything(goal),
        Intent::DoTask { goal } => Route::DoTask(goal),
        Intent::Dismiss => Route::Dismiss,
        Intent::NotAGuideRequest => Route::Ask(text.into()),
    }
}

/// `CommandRouter.offerTask`'s confirmation copy: title, detail, confirm and cancel titles.
pub fn task_offer_copy(goal: &str) -> (String, String, String, String) {
    (
        "Do this as a task?".into(),
        format!("Perry will use your apps to: {goal}. You can stop it at any time."),
        "Start task".into(),
        "Keep asking".into(),
    )
}
