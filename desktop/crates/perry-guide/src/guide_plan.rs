//! `GuidePlan.swift`: guide steps, progress, the target validator and the fallback planner.

use std::collections::BTreeSet;
use std::fmt;
use std::time::Duration;

use perry_core::trust_guard::{TrustGuard, WindowContext};
use perry_runtimes::BoxFuture;
use serde_json::Value;
use uuid::Uuid;

use crate::ax_models::{AXElement, AXElementFrame, AXSnapshot, Point, Role};
use crate::codable::{Decode, DecodeError, DecodeResult, Encoded, Keyed, enum_case, enum_value};
use crate::text::{alphanumeric_words, count, drop_last_character, same};

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    AxElement { stable_id: String },
    ScreenPoint(Point),
    VerbalOnly,
}

impl Target {
    pub fn ax(stable_id: impl Into<String>) -> Self {
        Self::AxElement { stable_id: stable_id.into() }
    }

    pub fn is_verbal(&self) -> bool {
        matches!(self, Self::VerbalOnly)
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::AxElement { stable_id } => enum_value("axElement", Encoded::new().put("stableID", stable_id.clone())),
            Self::ScreenPoint(point) => enum_value("screenPoint", Encoded::new().put("_0", point.to_json())),
            Self::VerbalOnly => enum_value("verbalOnly", Encoded::new()),
        }
    }
}

impl Decode for Target {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let (case, c) = enum_case(value)?;
        match case {
            "axElement" => Ok(Self::AxElement { stable_id: c.decode("stableID")? }),
            "screenPoint" => Ok(Self::ScreenPoint(c.decode("_0")?)),
            "verbalOnly" => Ok(Self::VerbalOnly),
            other => Err(DecodeError::corrupt(format!("unknown case {other}"))),
        }
    }
}

/// `GuideStep.Postcondition`, also named `GuidePostcondition`.
#[derive(Debug, Clone, PartialEq)]
pub enum Postcondition {
    ElementExists { stable_id: String },
    ElementAbsent { stable_id: String },
    ElementLabelEquals { stable_id: String, label: String },
    WindowTitleEquals(String),
}

pub type GuidePostcondition = Postcondition;

impl Postcondition {
    pub fn exists(stable_id: impl Into<String>) -> Self {
        Self::ElementExists { stable_id: stable_id.into() }
    }

    pub fn absent(stable_id: impl Into<String>) -> Self {
        Self::ElementAbsent { stable_id: stable_id.into() }
    }

    pub fn label_equals(stable_id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::ElementLabelEquals { stable_id: stable_id.into(), label: label.into() }
    }

    pub fn is_satisfied(&self, snapshot: &AXSnapshot) -> bool {
        match self {
            Self::ElementExists { stable_id } => snapshot.element(stable_id).is_some(),
            Self::ElementAbsent { stable_id } => snapshot.element(stable_id).is_none(),
            Self::ElementLabelEquals { stable_id, label } => snapshot
                .element(stable_id)
                .and_then(|element| element.label.as_deref())
                .is_some_and(|current| same(current, label)),
            Self::WindowTitleEquals(title) => same(&snapshot.window_title, title),
        }
    }

    pub fn cites_vanished_element(&self) -> bool {
        match self {
            Self::ElementExists { stable_id } | Self::ElementLabelEquals { stable_id, .. } => {
                perry_core::text::has_prefix(stable_id, "gone:")
            }
            Self::ElementAbsent { .. } | Self::WindowTitleEquals(_) => false,
        }
    }

    pub fn rebound(&self, earlier: &AXSnapshot, later: &AXSnapshot) -> Self {
        match self {
            Self::ElementExists { stable_id } => {
                Self::ElementExists { stable_id: later.counterpart_id(stable_id, earlier, false) }
            }
            Self::ElementAbsent { stable_id } => {
                Self::ElementAbsent { stable_id: later.counterpart_id(stable_id, earlier, false) }
            }
            Self::ElementLabelEquals { stable_id, label } => Self::ElementLabelEquals {
                stable_id: later.counterpart_id(stable_id, earlier, true),
                label: label.clone(),
            },
            Self::WindowTitleEquals(_) => self.clone(),
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::ElementExists { stable_id } => {
                enum_value("elementExists", Encoded::new().put("stableID", stable_id.clone()))
            }
            Self::ElementAbsent { stable_id } => {
                enum_value("elementAbsent", Encoded::new().put("stableID", stable_id.clone()))
            }
            Self::ElementLabelEquals { stable_id, label } => enum_value(
                "elementLabelEquals",
                Encoded::new().put("stableID", stable_id.clone()).put("label", label.clone()),
            ),
            Self::WindowTitleEquals(title) => enum_value("windowTitleEquals", Encoded::new().put("_0", title.clone())),
        }
    }
}

impl Decode for Postcondition {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let (case, c) = enum_case(value)?;
        match case {
            "elementExists" => Ok(Self::ElementExists { stable_id: c.decode("stableID")? }),
            "elementAbsent" => Ok(Self::ElementAbsent { stable_id: c.decode("stableID")? }),
            "elementLabelEquals" => {
                Ok(Self::ElementLabelEquals { stable_id: c.decode("stableID")?, label: c.decode("label")? })
            }
            "windowTitleEquals" => Ok(Self::WindowTitleEquals(c.decode("_0")?)),
            other => Err(DecodeError::corrupt(format!("unknown case {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GuideStep {
    pub id: Uuid,
    pub instruction: String,
    pub target: Target,
    pub wait_for_user_action: bool,
    pub postcondition: Option<Postcondition>,
    pub opens_window: bool,
}

impl GuideStep {
    /// The memberwise initializer with its defaults: a new id, waits for the user, no proof.
    pub fn new(instruction: impl Into<String>, target: Target) -> Self {
        Self {
            id: Uuid::new_v4(),
            instruction: instruction.into(),
            target,
            wait_for_user_action: true,
            postcondition: None,
            opens_window: false,
        }
    }

    pub fn with_postcondition(mut self, postcondition: Postcondition) -> Self {
        self.postcondition = Some(postcondition);
        self
    }

    pub fn with_wait(mut self, wait: bool) -> Self {
        self.wait_for_user_action = wait;
        self
    }

    pub fn with_opens_window(mut self, opens_window: bool) -> Self {
        self.opens_window = opens_window;
        self
    }

    pub fn with_id(mut self, id: Uuid) -> Self {
        self.id = id;
        self
    }

    pub fn rebound(&self, earlier: &AXSnapshot, later: &AXSnapshot) -> Self {
        let target = match &self.target {
            Target::AxElement { stable_id } => {
                Target::AxElement { stable_id: later.counterpart_id(stable_id, earlier, false) }
            }
            other => other.clone(),
        };
        Self {
            id: self.id,
            instruction: self.instruction.clone(),
            target,
            wait_for_user_action: self.wait_for_user_action,
            postcondition: self.postcondition.as_ref().map(|post| post.rebound(earlier, later)),
            opens_window: self.opens_window,
        }
    }

    pub fn to_json(&self) -> Value {
        Encoded::new()
            .put("id", crate::codable::uuid(self.id))
            .put("instruction", self.instruction.clone())
            .put("target", self.target.to_json())
            .put("waitForUserAction", self.wait_for_user_action)
            .put_if_present("postcondition", self.postcondition.as_ref().map(Postcondition::to_json))
            .put("opensWindow", self.opens_window)
            .finish()
    }
}

impl Decode for GuideStep {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let c = Keyed::new(value)?;
        Ok(Self {
            id: c.decode("id")?,
            instruction: c.decode("instruction")?,
            target: c.decode("target")?,
            wait_for_user_action: c.decode("waitForUserAction")?,
            postcondition: c.optional("postcondition")?,
            opens_window: c.optional("opensWindow")?.unwrap_or(false),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GuideObservation {
    pub observation_id: String,
    pub snapshot: AXSnapshot,
    pub process_id: Option<i32>,
    pub window_id: Option<i64>,
    pub connection_generation: Option<u64>,
    pub window_bounds: Option<AXElementFrame>,
    pub screenshot_data: Option<Vec<u8>>,
    pub screenshot_mime_type: String,
}

impl GuideObservation {
    pub fn new(snapshot: AXSnapshot) -> Self {
        Self {
            observation_id: perry_core::uuid_string(Uuid::new_v4()),
            snapshot,
            process_id: None,
            window_id: None,
            connection_generation: None,
            window_bounds: None,
            screenshot_data: None,
            screenshot_mime_type: "image/jpeg".into(),
        }
    }

    pub fn with_observation_id(mut self, observation_id: impl Into<String>) -> Self {
        self.observation_id = observation_id.into();
        self
    }

    pub fn identified(
        mut self,
        process_id: Option<i32>,
        window_id: Option<i64>,
        connection_generation: Option<u64>,
    ) -> Self {
        self.process_id = process_id;
        self.window_id = window_id;
        self.connection_generation = connection_generation;
        self
    }

    pub fn with_window_bounds(mut self, bounds: AXElementFrame) -> Self {
        self.window_bounds = Some(bounds);
        self
    }

    pub fn with_screenshot(mut self, data: Vec<u8>, mime_type: &str) -> Self {
        self.screenshot_data = Some(data);
        self.screenshot_mime_type = mime_type.into();
        self
    }
}

/// An error from a guide reader, planner or the engine.
#[derive(Debug)]
pub enum GuideError {
    Planner(GuidePlannerError),
    /// `CancellationError`.
    Cancelled,
    Other(Box<dyn std::error::Error + Send + Sync>),
}

impl GuideError {
    pub fn other(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Other(Box::new(error))
    }

    pub fn planner(&self) -> Option<&GuidePlannerError> {
        match self {
            Self::Planner(error) => Some(error),
            _ => None,
        }
    }
}

impl fmt::Display for GuideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Planner(error) => error.fmt(f),
            Self::Cancelled => f.write_str("The operation couldn’t be completed. (Swift.CancellationError error 1.)"),
            Self::Other(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for GuideError {}

impl From<GuidePlannerError> for GuideError {
    fn from(error: GuidePlannerError) -> Self {
        Self::Planner(error)
    }
}

pub type GuideResult<T> = Result<T, GuideError>;

/// Reads the target window for the guide.
pub trait GuideObserving: Send + Sync {
    fn observe(&self) -> BoxFuture<'_, GuideResult<GuideObservation>>;

    /// Waits for a UI change signal; without one, sleeps up to 250 ms and reports none.
    fn await_ui_change(&self, within: Duration) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            tokio::time::sleep(within.min(Duration::from_millis(250))).await;
            false
        })
    }

    fn observe_elements(&self) -> BoxFuture<'_, GuideResult<GuideObservation>> {
        self.observe()
    }

    fn probe_target(&self) -> BoxFuture<'_, GuideResult<GuideObservation>> {
        self.observe_elements()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GuideProgress {
    presented_count: usize,
    completed_instructions: Vec<String>,
    completed_target_ids: Vec<String>,
    user_confirmed_instructions: Vec<String>,
}

impl GuideProgress {
    pub const HISTORY_LIMIT: usize = 8;

    pub fn new(
        presented_count: usize,
        completed_instructions: Vec<String>,
        completed_target_ids: Vec<String>,
        user_confirmed_instructions: Vec<String>,
    ) -> Self {
        Self {
            presented_count,
            completed_instructions: Self::capped(completed_instructions),
            completed_target_ids: Self::capped(completed_target_ids),
            user_confirmed_instructions: Self::capped(user_confirmed_instructions),
        }
    }

    pub fn presented_count(&self) -> usize {
        self.presented_count
    }

    pub fn completed_instructions(&self) -> &[String] {
        &self.completed_instructions
    }

    pub fn completed_target_ids(&self) -> &[String] {
        &self.completed_target_ids
    }

    pub fn user_confirmed_instructions(&self) -> &[String] {
        &self.user_confirmed_instructions
    }

    pub fn record_user_confirmed(&mut self, step: &GuideStep) {
        self.user_confirmed_instructions.push(step.instruction.clone());
        self.user_confirmed_instructions = Self::capped(std::mem::take(&mut self.user_confirmed_instructions));
        self.record_skipped(step);
    }

    pub fn record_presented(&mut self) {
        self.presented_count += 1;
    }

    pub fn record_unpresented(&mut self) {
        self.presented_count = self.presented_count.saturating_sub(1);
    }

    pub fn record_completed(&mut self, step: &GuideStep) {
        self.completed_instructions.push(step.instruction.clone());
        self.completed_instructions = Self::capped(std::mem::take(&mut self.completed_instructions));
        self.record_skipped(step);
    }

    pub fn record_skipped(&mut self, step: &GuideStep) {
        if let Target::AxElement { stable_id } = &step.target {
            self.completed_target_ids.push(stable_id.clone());
            self.completed_target_ids = Self::capped(std::mem::take(&mut self.completed_target_ids));
        }
    }

    fn capped(mut values: Vec<String>) -> Vec<String> {
        if values.len() > Self::HISTORY_LIMIT {
            values.drain(..values.len() - Self::HISTORY_LIMIT);
        }
        values
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuidePlannerError {
    InvalidTarget(String),
    ProtectedWindow,
    MalformedResponse(String),
    Blocked(String),
    ExplanationEnded,
    NeedsInput { prompt: String, choices: Vec<String> },
}

impl fmt::Display for GuidePlannerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTarget(_) => f.write_str("Perry couldn’t point at that control safely, so it stopped."),
            Self::ProtectedWindow => f.write_str("That window is protected, so Perry will not guide inside it."),
            Self::MalformedResponse(_) => f.write_str("Perry got a step it couldn’t use, so it stopped. Try again."),
            Self::Blocked(reason) => f.write_str(reason),
            Self::ExplanationEnded => f.write_str("Perry finished explaining. It didn’t check that the task is done."),
            Self::NeedsInput { prompt, .. } => f.write_str(prompt),
        }
    }
}

impl std::error::Error for GuidePlannerError {}

pub struct GuideTargetValidator;

impl GuideTargetValidator {
    pub fn require_unprotected(observation: &GuideObservation) -> Result<(), GuidePlannerError> {
        let window = WindowContext::new(&observation.snapshot.app_bundle_id, &observation.snapshot.window_title);
        if TrustGuard::default().is_window_blocked(Some(&window)) {
            return Err(GuidePlannerError::ProtectedWindow);
        }
        Ok(())
    }

    pub fn validated(step: GuideStep, observation: &GuideObservation) -> Result<GuideStep, GuidePlannerError> {
        match &step.target {
            Target::VerbalOnly => Ok(step),
            Target::AxElement { stable_id } => {
                let Some(element) = observation.snapshot.element(stable_id) else {
                    return Err(GuidePlannerError::InvalidTarget(format!(
                        "no element with id {stable_id} in the live window"
                    )));
                };
                if !element.is_actionable {
                    return Err(GuidePlannerError::InvalidTarget(format!("element {stable_id} is not actionable")));
                }
                Ok(step)
            }
            Target::ScreenPoint(point) => {
                if let Some(bounds) = observation.window_bounds {
                    let inside = point.x >= bounds.x
                        && point.x <= bounds.x + bounds.width
                        && point.y >= bounds.y
                        && point.y <= bounds.y + bounds.height;
                    if !inside {
                        return Err(GuidePlannerError::InvalidTarget(format!(
                            "point ({}, {}) is outside the target window",
                            perry_runtimes::swift_text::double_description(point.x),
                            perry_runtimes::swift_text::double_description(point.y)
                        )));
                    }
                }
                Ok(step)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum GuideCompletionEvidence {
    ExplanationOnly,
    ObservedGoal(Postcondition),
}

#[derive(Debug, Clone, PartialEq)]
pub enum GuideDecision {
    Step(GuideStep),
    Complete { evidence: GuideCompletionEvidence },
    Blocked { reason: String },
    NeedsInput { prompt: String, choices: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct GuideContext {
    pub spatial_region_description: Option<String>,
    pub memory_context: Option<String>,
    pub goal_postcondition: Option<Postcondition>,
    pub input_answer: Option<String>,
}

impl GuideContext {
    pub fn empty() -> Self {
        Self::default()
    }
}

/// Chooses guide steps.
pub trait GuidePlanner: Send + Sync {
    fn next_step<'a>(
        &'a self,
        goal: &'a str,
        observation: &'a GuideObservation,
        progress: &'a GuideProgress,
        context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<GuideDecision>>;

    fn visible_path<'a>(
        &'a self,
        goal: &'a str,
        observation: &'a GuideObservation,
        context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<Vec<GuideStep>>>;
}

/// The planner that needs no model: ranks visible controls by the words of the goal.
#[derive(Debug, Clone, Copy, Default)]
pub struct AXGuidePlanner;

struct Candidate<'a> {
    index: usize,
    element: &'a AXElement,
    score: i64,
}

const GUIDE_STOP_WORDS: [&str; 23] = [
    "the",
    "and",
    "for",
    "with",
    "from",
    "into",
    "this",
    "that",
    "how",
    "can",
    "please",
    "want",
    "show",
    "teach",
    "guide",
    "walk",
    "through",
    "around",
    "everything",
    "frontmost",
    "window",
    "steps",
    "all",
];

impl AXGuidePlanner {
    pub fn decide_next(&self, goal: &str, observation: &GuideObservation, progress: &GuideProgress) -> GuideDecision {
        let completed: BTreeSet<&str> = progress.completed_target_ids().iter().map(String::as_str).collect();
        let candidates = Self::ranked_candidates(goal, &observation.snapshot, &completed);
        if let Some(best) = candidates.first()
            && (best.score > 0 || Self::goal_words(goal).is_empty())
        {
            let ordinal = if progress.presented_count() == 0 { "this" } else { "next" };
            return GuideDecision::Step(Self::step(best.element, ordinal));
        }
        if progress.presented_count() == 0 {
            return GuideDecision::Step(GuideStep::new(
                format!(
                    "I can't see a control in \"{}\" that matches \"{goal}\". Click the control yourself, or describe the one you mean and I’ll watch for it.",
                    observation.snapshot.window_title
                ),
                Target::VerbalOnly,
            ));
        }
        GuideDecision::Blocked { reason: "Perry couldn’t find the control for the next step, so it stopped.".into() }
    }

    pub fn path(&self, goal: &str, observation: &GuideObservation) -> Vec<GuideStep> {
        let candidates = Self::ranked_candidates(goal, &observation.snapshot, &BTreeSet::new());
        if !(Self::goal_words(goal).is_empty() || candidates.iter().any(|candidate| candidate.score > 0)) {
            return Vec::new();
        }
        candidates
            .iter()
            .take(8)
            .enumerate()
            .map(|(index, item)| Self::step(item.element, if index == 0 { "this" } else { "next" }))
            .collect()
    }

    fn ranked_candidates<'a>(goal: &str, snapshot: &'a AXSnapshot, completed: &BTreeSet<&str>) -> Vec<Candidate<'a>> {
        let goal_words = Self::goal_words(goal);
        let mut ranked: Vec<Candidate<'a>> = snapshot
            .elements
            .iter()
            .filter(|element| element.is_actionable && !completed.contains(element.stable_id.as_str()))
            .enumerate()
            .map(|(index, element)| Candidate { index, element, score: Self::relevance(element, &goal_words) })
            .collect();
        if !ranked.iter().any(|candidate| candidate.score > 0) {
            return ranked;
        }
        ranked.sort_by(|left, right| right.score.cmp(&left.score).then(left.index.cmp(&right.index)));
        ranked
    }

    pub fn goal_words(goal: &str) -> BTreeSet<String> {
        alphanumeric_words(&goal.to_lowercase())
            .filter(|word| count(word) > 2 && !GUIDE_STOP_WORDS.contains(word))
            .map(str::to_owned)
            .collect()
    }

    fn step(element: &AXElement, ordinal: &str) -> GuideStep {
        let label = element.label.as_ref().map(|label| format!(" {label}")).unwrap_or_default();
        GuideStep::new(
            format!("{ordinal} one{label}, the {}", Self::readable_role(element.role)),
            Target::AxElement { stable_id: element.stable_id.clone() },
        )
    }

    fn relevance(element: &AXElement, goal_words: &BTreeSet<String>) -> i64 {
        let label = element.label.as_deref().unwrap_or("").to_lowercase();
        let label_words: BTreeSet<String> = alphanumeric_words(&label)
            .filter(|word| count(word) > 1)
            .map(|word| Self::normalize_token(word).to_owned())
            .collect();
        let label_score: i64 = goal_words
            .iter()
            .map(|goal_word| if label_words.contains(Self::normalize_token(goal_word)) { 3 } else { 0 })
            .sum();
        let role = element.role.raw_value().to_lowercase();
        let role_score = i64::from(goal_words.iter().any(|word| perry_core::text::contains(&role, word)));
        label_score + role_score
    }

    fn normalize_token(token: &str) -> &str {
        if count(token) > 3 && perry_core::text::has_suffix(token, "s") { drop_last_character(token) } else { token }
    }

    pub fn readable_role(role: Role) -> &'static str {
        match role {
            Role::Button => "button",
            Role::TextField => "text field",
            Role::Slider => "slider",
            Role::CheckBox => "checkbox",
            Role::Menu => "menu",
            Role::MenuItem => "menu item",
            Role::TabGroup => "tab group",
            Role::StaticText => "label",
            Role::Image => "image",
            Role::Other => "control",
        }
    }
}

impl GuidePlanner for AXGuidePlanner {
    fn next_step<'a>(
        &'a self,
        goal: &'a str,
        observation: &'a GuideObservation,
        progress: &'a GuideProgress,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<GuideDecision>> {
        Box::pin(async move { Ok(self.decide_next(goal, observation, progress)) })
    }

    fn visible_path<'a>(
        &'a self,
        goal: &'a str,
        observation: &'a GuideObservation,
        _context: &'a GuideContext,
    ) -> BoxFuture<'a, GuideResult<Vec<GuideStep>>> {
        Box::pin(async move { Ok(self.path(goal, observation)) })
    }
}
