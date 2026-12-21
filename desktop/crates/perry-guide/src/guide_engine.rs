//! `GuideEngine.swift`: the guide's state machine.
//!
//! The Swift actor becomes a struct whose state sits behind a mutex that is never held across an
//! await, so calls interleave at the same points the actor's reentrancy allows.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::time::Instant;

use crate::ax_models::{AXElement, AXSnapshot, Point, Role};
use crate::click_advance_matcher::{ClickAdvanceMatcher, ClickOutcome};
use crate::guide_plan::{
    GuideCompletionEvidence, GuideContext, GuideDecision, GuideError, GuideObservation, GuideObserving, GuidePlanner,
    GuidePlannerError, GuideProgress, GuideResult, GuideStep, GuideTargetValidator, Target,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Presenting { step_index: isize },
    WaitingForUser { step_index: isize },
    Finished,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GuidePresentation {
    pub step: GuideStep,
    pub target: Option<AXElement>,
    pub snapshot: AXSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AdvanceResult {
    Advanced { to_step: GuideStep, step_index: isize },
    WentBack { to_step: GuideStep, step_index: isize },
    StillWaiting { step_index: isize },
    IgnoredClick { step_index: isize, hit_label: Option<String> },
    Blocked { reason: String },
    Finished,
    ExplanationEnded,
    NeedsInput { prompt: String, choices: Vec<String> },
    NotPresenting,
}

struct State {
    phase: Phase,
    progress: GuideProgress,
    presented_steps: Vec<(GuideStep, AXSnapshot)>,
    current_step: Option<GuideStep>,
    presentation_observation: Option<GuideObservation>,
    action_baseline: Option<GuideObservation>,
    has_repointed: bool,
    goal: String,
    context: GuideContext,
    input_answer: Option<String>,
    maximum_steps: Option<usize>,
    planned_steps: Vec<GuideStep>,
    planned_from: Option<AXSnapshot>,
}

impl State {
    fn current_step_index(&self) -> Option<isize> {
        match self.phase {
            Phase::Presenting { step_index } | Phase::WaitingForUser { step_index } => Some(step_index),
            _ => None,
        }
    }

    fn last_index(&self) -> isize {
        self.progress.presented_count() as isize - 1
    }

    fn wait_at_last(&mut self) {
        self.phase = Phase::WaitingForUser { step_index: self.last_index() };
    }

    fn stop(&mut self) {
        self.phase = Phase::Idle;
        self.current_step = None;
        self.presentation_observation = None;
        self.action_baseline = None;
        self.progress = GuideProgress::default();
        self.has_repointed = false;
        self.input_answer = None;
        self.planned_steps.clear();
        self.planned_from = None;
    }

    fn reset(&mut self, goal: &str, context: GuideContext, maximum_steps: Option<usize>) {
        self.stop();
        self.goal = goal.to_owned();
        self.context = context;
        self.maximum_steps = maximum_steps;
        self.presented_steps.clear();
    }

    fn present(&mut self, step: GuideStep, observation: GuideObservation) {
        self.presented_steps.push((step.clone(), observation.snapshot.clone()));
        self.current_step = Some(step);
        self.presentation_observation = Some(observation.clone());
        self.action_baseline = Some(observation);
        self.progress.record_presented();
        self.phase = Phase::Presenting { step_index: self.last_index() };
    }

    fn current_presentation(&self) -> Option<GuidePresentation> {
        let step = self.current_step.as_ref()?;
        let observation = self.presentation_observation.as_ref()?;
        self.current_step_index()?;
        let target = match &step.target {
            Target::AxElement { stable_id } => observation.snapshot.element(stable_id).cloned(),
            _ => None,
        };
        Some(GuidePresentation { step: step.clone(), target, snapshot: observation.snapshot.clone() })
    }
}

pub struct GuideEngine {
    planner: Arc<dyn GuidePlanner>,
    observer: Arc<dyn GuideObserving>,
    click_matcher: ClickAdvanceMatcher,
    state: Mutex<State>,
}

enum Verdict {
    Stale,
    Advance,
    Wait,
    ReadAgain,
}

const FIRST_SIGNAL_WINDOW: Duration = Duration::from_millis(500);
const VERIFICATION_WINDOW: Duration = Duration::from_millis(1500);
const MAX_VERIFICATION_READS: usize = 4;

fn require_same_target(
    observation: &GuideObservation,
    baseline: &GuideObservation,
    allows_new_window: bool,
) -> Result<(), GuidePlannerError> {
    let same = match (baseline.process_id, baseline.window_id) {
        (Some(process_id), Some(window_id)) => {
            observation.snapshot.app_bundle_id == baseline.snapshot.app_bundle_id
                && observation.process_id == Some(process_id)
                && observation.window_id.is_some()
                && (allows_new_window || observation.window_id == Some(window_id))
        }
        _ => false,
    };
    if same {
        Ok(())
    } else {
        Err(GuidePlannerError::Blocked(
            "The target window changed or its identity is unavailable. Start a new guide.".into(),
        ))
    }
}

impl GuideEngine {
    pub fn new(planner: Arc<dyn GuidePlanner>, observer: Arc<dyn GuideObserving>) -> Self {
        Self::with_matcher(planner, observer, ClickAdvanceMatcher::default())
    }

    pub fn with_matcher(
        planner: Arc<dyn GuidePlanner>,
        observer: Arc<dyn GuideObserving>,
        click_matcher: ClickAdvanceMatcher,
    ) -> Self {
        Self {
            planner,
            observer,
            click_matcher,
            state: Mutex::new(State {
                phase: Phase::Idle,
                progress: GuideProgress::default(),
                presented_steps: Vec::new(),
                current_step: None,
                presentation_observation: None,
                action_baseline: None,
                has_repointed: false,
                goal: String::new(),
                context: GuideContext::default(),
                input_answer: None,
                maximum_steps: None,
                planned_steps: Vec::new(),
                planned_from: None,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn phase(&self) -> Phase {
        self.state().phase
    }

    pub fn progress(&self) -> GuideProgress {
        self.state().progress.clone()
    }

    pub fn can_go_back(&self) -> bool {
        let state = self.state();
        state.current_step_index().is_some() && state.presented_steps.len() >= 2
    }

    pub async fn start(
        &self,
        goal: &str,
        maximum_steps: Option<usize>,
        context: GuideContext,
    ) -> GuideResult<Option<GuideStep>> {
        self.state().reset(goal, context.clone(), maximum_steps);
        let observation = self.observer.observe().await?;
        let planned = self.planner.visible_path(goal, &observation, &context).await.unwrap_or_default();
        {
            let mut state = self.state();
            state.planned_steps = planned;
            state.planned_from = Some(observation.snapshot.clone());
        }
        match self.next_valid_step(observation, false).await? {
            None => {
                self.state().phase = Phase::Finished;
                Ok(None)
            }
            Some((step, planned)) => {
                self.state().present(step.clone(), planned);
                Ok(Some(step))
            }
        }
    }

    /// Starts on a step the user picked from a path already shown.
    pub fn start_at(
        &self,
        goal: &str,
        observation: GuideObservation,
        steps: &[GuideStep],
        selected_index: usize,
        maximum_steps: Option<usize>,
        context: GuideContext,
    ) -> Result<Option<GuideStep>, GuidePlannerError> {
        let mut state = self.state();
        state.reset(goal, context, maximum_steps);
        if selected_index >= steps.len() {
            return Err(GuidePlannerError::MalformedResponse("selected guide step is unavailable".into()));
        }
        GuideTargetValidator::require_unprotected(&observation)?;
        for prior in &steps[..selected_index] {
            state.progress.record_skipped(prior);
        }
        state.planned_steps = steps[selected_index + 1..].to_vec();
        state.planned_from = Some(observation.snapshot.clone());
        let step = GuideTargetValidator::validated(steps[selected_index].clone(), &observation)?;
        state.present(step.clone(), observation);
        Ok(Some(step))
    }

    pub fn current_presentation(&self) -> Option<GuidePresentation> {
        self.state().current_presentation()
    }

    pub async fn refresh_presentation(&self, force: bool) -> GuideResult<Option<GuidePresentation>> {
        let (step, baseline) = {
            let mut state = self.state();
            let (Some(step), Some(baseline)) = (state.current_step.clone(), state.presentation_observation.clone())
            else {
                return Ok(None);
            };
            if state.has_repointed && !force {
                return Ok(state.current_presentation());
            }
            state.has_repointed = true;
            (step, baseline)
        };
        let observation = self.observer.observe().await?;
        GuideTargetValidator::require_unprotected(&observation)?;
        require_same_target(&observation, &baseline, step.opens_window)?;
        let rebound =
            GuideTargetValidator::validated(step.rebound(&baseline.snapshot, &observation.snapshot), &observation)?;
        let mut state = self.state();
        state.current_step = Some(rebound.clone());
        if let Some(last) = state.presented_steps.last_mut() {
            *last = (rebound, observation.snapshot.clone());
        }
        state.presentation_observation = Some(observation.clone());
        state.action_baseline = Some(observation);
        Ok(state.current_presentation())
    }

    pub async fn accept_click(&self, point: Point) -> AdvanceResult {
        let (step, presentation, baseline, index) = {
            let state = self.state();
            match (
                state.current_step.clone(),
                state.presentation_observation.clone(),
                state.action_baseline.clone(),
                state.current_step_index(),
            ) {
                (Some(step), Some(presentation), Some(baseline), Some(index)) => (step, presentation, baseline, index),
                _ => return AdvanceResult::NotPresenting,
            }
        };
        if step.target.is_verbal() {
            return self.verify_and_advance(&step, &baseline, index, false).await;
        }
        let outcome = self.click_matcher.outcome(point, Some(&step.target), &presentation.snapshot.elements);
        if !matches!(outcome, ClickOutcome::Hit { .. }) {
            let target_id = match &step.target {
                Target::AxElement { stable_id } => Some(stable_id.as_str()),
                _ => None,
            };
            let hit_label = self
                .click_matcher
                .element_under(point, &presentation.snapshot.elements, target_id)
                .and_then(|element| element.label.clone());
            return AdvanceResult::IgnoredClick { step_index: index, hit_label };
        }
        self.verify_and_advance(&step, &baseline, index, false).await
    }

    pub async fn user_acted(&self) -> AdvanceResult {
        let (step, baseline, index) = {
            let state = self.state();
            match (state.current_step.clone(), state.action_baseline.clone(), state.current_step_index()) {
                (Some(step), Some(baseline), Some(index)) => (step, baseline, index),
                _ => return AdvanceResult::NotPresenting,
            }
        };
        self.verify_and_advance(&step, &baseline, index, true).await
    }

    pub async fn skip(&self) -> AdvanceResult {
        {
            let mut state = self.state();
            let Some(step) = state.current_step.clone() else { return AdvanceResult::NotPresenting };
            if state.current_step_index().is_none() {
                return AdvanceResult::NotPresenting;
            }
            state.progress.record_skipped(&step);
            state.planned_steps.clear();
        }
        let observation = match self.observer.observe().await {
            Ok(observation) => observation,
            Err(GuideError::Cancelled) => return AdvanceResult::NotPresenting,
            Err(_) => {
                self.state().wait_at_last();
                return AdvanceResult::Blocked { reason: "I couldn’t read the window for the next step.".into() };
            }
        };
        self.present_next(observation, false).await
    }

    pub async fn back(&self) -> AdvanceResult {
        let (planned, planned_against) = {
            let state = self.state();
            if state.current_step_index().is_none() || state.presented_steps.len() < 2 {
                return AdvanceResult::NotPresenting;
            }
            state.presented_steps[state.presented_steps.len() - 2].clone()
        };
        let observation = match self.observer.observe().await {
            Ok(observation) => observation,
            Err(GuideError::Cancelled) => return AdvanceResult::NotPresenting,
            Err(_) => {
                self.state().wait_at_last();
                return AdvanceResult::Blocked { reason: "I couldn’t read the window to go back.".into() };
            }
        };
        let mut state = self.state();
        let checked = GuideTargetValidator::require_unprotected(&observation)
            .and_then(|()| match &state.presentation_observation {
                Some(baseline) => require_same_target(&observation, baseline, false),
                None => Ok(()),
            })
            .and_then(|()| {
                GuideTargetValidator::validated(planned.rebound(&planned_against, &observation.snapshot), &observation)
            });
        let previous = match checked {
            Ok(previous) => previous,
            Err(error) => {
                state.wait_at_last();
                return AdvanceResult::Blocked { reason: error.to_string() };
            }
        };
        state.presented_steps.pop();
        if let Some(last) = state.presented_steps.last_mut() {
            *last = (previous.clone(), observation.snapshot.clone());
        }
        state.progress.record_unpresented();
        state.current_step = Some(previous.clone());
        state.presentation_observation = Some(observation.clone());
        state.action_baseline = Some(observation);
        state.has_repointed = false;
        let index = state.last_index();
        state.phase = Phase::Presenting { step_index: index };
        AdvanceResult::WentBack { to_step: previous, step_index: index }
    }

    pub async fn resume_with_answer(&self, answer: &str) -> AdvanceResult {
        {
            let mut state = self.state();
            if state.goal.is_empty() {
                return AdvanceResult::NotPresenting;
            }
            if !matches!(state.phase, Phase::Idle | Phase::WaitingForUser { .. }) {
                return AdvanceResult::NotPresenting;
            }
            state.input_answer = Some(answer.to_owned());
            state.planned_steps.clear();
        }
        let observation = match self.observer.observe().await {
            Ok(observation) => observation,
            Err(GuideError::Cancelled) => return AdvanceResult::NotPresenting,
            Err(_) => {
                self.state().wait_at_last();
                return AdvanceResult::Blocked { reason: "I couldn’t read the window to continue.".into() };
            }
        };
        self.present_next(observation, false).await
    }

    pub fn stop(&self) {
        self.state().stop();
    }

    async fn verify_and_advance(
        &self,
        step: &GuideStep,
        baseline: &GuideObservation,
        step_index: isize,
        user_confirmed: bool,
    ) -> AdvanceResult {
        let deadline = Instant::now() + VERIFICATION_WINDOW;
        let mut reads = 0;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if reads > 0 && remaining.is_zero() {
                break;
            }
            let nothing_to_wait_for = user_confirmed || step.postcondition.is_none();
            let window = if reads == 0 {
                if nothing_to_wait_for { Duration::ZERO } else { remaining.min(FIRST_SIGNAL_WINDOW) }
            } else {
                remaining
            };
            let signaled = self.observer.await_ui_change(window).await;
            if reads > 0 && !signaled {
                break;
            }
            let read = if step.postcondition.is_none() && !user_confirmed {
                self.observer.probe_target().await
            } else {
                self.observer.observe_elements().await
            };
            let checked = read.and_then(|observation| {
                GuideTargetValidator::require_unprotected(&observation)?;
                require_same_target(&observation, baseline, step.opens_window)?;
                Ok(observation)
            });
            let observation = match checked {
                Ok(observation) => observation,
                Err(GuideError::Cancelled) => return AdvanceResult::NotPresenting,
                Err(_) => {
                    self.state().phase = Phase::WaitingForUser { step_index };
                    return AdvanceResult::Blocked { reason: "I couldn’t confirm that step.".into() };
                }
            };
            reads += 1;
            match self.judge(step, baseline, &observation, step_index, user_confirmed, reads) {
                Verdict::Stale => return AdvanceResult::NotPresenting,
                Verdict::Advance => return self.present_next(observation, step.opens_window).await,
                Verdict::Wait => return AdvanceResult::StillWaiting { step_index },
                Verdict::ReadAgain => {}
            }
        }
        self.state().phase = Phase::WaitingForUser { step_index };
        AdvanceResult::StillWaiting { step_index }
    }

    fn judge(
        &self,
        step: &GuideStep,
        baseline: &GuideObservation,
        observation: &GuideObservation,
        step_index: isize,
        user_confirmed: bool,
        reads: usize,
    ) -> Verdict {
        let mut state = self.state();
        if state.current_step.as_ref().map(|current| current.id) != Some(step.id) {
            return Verdict::Stale;
        }
        let Some(postcondition) = &step.postcondition else {
            state.progress.record_user_confirmed(step);
            return Verdict::Advance;
        };
        let proof = postcondition.rebound(&baseline.snapshot, &observation.snapshot);
        if proof.is_satisfied(&observation.snapshot) {
            if postcondition.is_satisfied(&baseline.snapshot) {
                state.progress.record_user_confirmed(step);
            } else {
                state.progress.record_completed(step);
            }
            return Verdict::Advance;
        }
        if user_confirmed
            || proof.cites_vanished_element()
            || Self::clicked_control_changed(step, &baseline.snapshot, &observation.snapshot)
        {
            state.progress.record_user_confirmed(step);
            return Verdict::Advance;
        }
        if reads >= MAX_VERIFICATION_READS {
            state.phase = Phase::WaitingForUser { step_index };
            return Verdict::Wait;
        }
        Verdict::ReadAgain
    }

    pub fn clicked_control_changed(step: &GuideStep, before: &AXSnapshot, after: &AXSnapshot) -> bool {
        let Target::AxElement { stable_id } = &step.target else { return false };
        let Some(clicked) = before.element(stable_id) else { return false };
        if clicked.role == Role::Menu
            && !before.elements.iter().any(|e| e.role == Role::MenuItem)
            && after.elements.iter().any(|e| e.role == Role::MenuItem)
        {
            return true;
        }
        let Some(now) = crate::ax_models::counterpart(&after.elements, clicked, true) else { return true };
        now.label != clicked.label || now.value != clicked.value
    }

    async fn present_next(&self, observation: GuideObservation, allows_new_window: bool) -> AdvanceResult {
        let next = async {
            let observation = self.planning_observation(observation).await?;
            self.next_valid_step(observation, allows_new_window).await
        };
        match next.await {
            Ok(None) => {
                self.state().phase = Phase::Finished;
                AdvanceResult::Finished
            }
            Ok(Some((step, planned))) => {
                let mut state = self.state();
                state.present(step.clone(), planned);
                AdvanceResult::Advanced { to_step: step, step_index: state.last_index() }
            }
            Err(GuideError::Planner(GuidePlannerError::ExplanationEnded)) => {
                self.state().phase = Phase::Finished;
                AdvanceResult::ExplanationEnded
            }
            Err(GuideError::Planner(GuidePlannerError::NeedsInput { prompt, choices })) => {
                self.state().wait_at_last();
                AdvanceResult::NeedsInput { prompt, choices }
            }
            Err(GuideError::Cancelled) => AdvanceResult::NotPresenting,
            Err(error) => {
                self.state().wait_at_last();
                AdvanceResult::Blocked { reason: error.to_string() }
            }
        }
    }

    async fn planning_observation(&self, observation: GuideObservation) -> GuideResult<GuideObservation> {
        let reread = {
            let state = self.state();
            observation.screenshot_data.is_none()
                && (state.planned_steps.is_empty() || observation.snapshot.elements.is_empty())
        };
        if reread { self.observer.observe().await } else { Ok(observation) }
    }

    async fn next_valid_step(
        &self,
        mut observation: GuideObservation,
        allows_new_window: bool,
    ) -> GuideResult<Option<(GuideStep, GuideObservation)>> {
        let (answer, planned, presented) = {
            let mut state = self.state();
            GuideTargetValidator::require_unprotected(&observation)?;
            if let Some(baseline) = &state.presentation_observation {
                require_same_target(&observation, baseline, allows_new_window)?;
            }
            if let Some(maximum) = state.maximum_steps
                && state.progress.presented_count() >= maximum
            {
                return Err(GuidePlannerError::Blocked(
                    "The guide stopped at its step limit. Perry didn’t check that the task is done.".into(),
                )
                .into());
            }
            let answer = state.input_answer.take();
            let planned = if state.planned_steps.is_empty() {
                None
            } else {
                let planned = state.planned_steps.remove(0);
                Some(match &state.planned_from {
                    Some(from) => planned.rebound(from, &observation.snapshot),
                    None => planned,
                })
            };
            (answer, planned, state.presentation_observation.is_some())
        };
        if let Some(candidate) = planned {
            if !presented {
                return Ok(Some((GuideTargetValidator::validated(candidate, &observation)?, observation)));
            }
            if let Ok(validated) = GuideTargetValidator::validated(candidate, &observation) {
                return Ok(Some((validated, observation)));
            }
            self.state().planned_steps.clear();
            if observation.screenshot_data.is_none() {
                observation = self.observer.observe().await?;
                GuideTargetValidator::require_unprotected(&observation)?;
                if let Some(baseline) = &self.state().presentation_observation {
                    require_same_target(&observation, baseline, allows_new_window)?;
                }
            }
        }
        let (goal, progress, context) = {
            let state = self.state();
            let context = GuideContext {
                spatial_region_description: state.context.spatial_region_description.clone(),
                memory_context: state.context.memory_context.clone(),
                goal_postcondition: state.context.goal_postcondition.clone(),
                input_answer: answer,
            };
            (state.goal.clone(), state.progress.clone(), context)
        };
        let decision = self.planner.next_step(&goal, &observation, &progress, &context).await?;
        match decision {
            GuideDecision::Step(step) => Ok(Some((GuideTargetValidator::validated(step, &observation)?, observation))),
            GuideDecision::Complete { evidence: GuideCompletionEvidence::ExplanationOnly } => {
                Err(GuidePlannerError::ExplanationEnded.into())
            }
            GuideDecision::Complete { evidence: GuideCompletionEvidence::ObservedGoal(condition) } => {
                if context.goal_postcondition.as_ref() == Some(&condition)
                    && condition.is_satisfied(&observation.snapshot)
                {
                    Ok(None)
                } else {
                    Err(GuidePlannerError::Blocked(
                        "Perry couldn’t confirm the task finished the way you asked.".into(),
                    )
                    .into())
                }
            }
            GuideDecision::Blocked { reason } => Err(GuidePlannerError::Blocked(reason).into()),
            GuideDecision::NeedsInput { prompt, choices } => {
                Err(GuidePlannerError::NeedsInput { prompt, choices }.into())
            }
        }
    }
}
