//! `SessionController`: the one foreground session and its legal transitions.

use std::collections::BTreeSet;
use std::path::PathBuf;

use perry_brain::thread_store::WaitingInput;
use perry_core::date::Date;
use perry_core::trust_guard::TrustTier;
use perry_runtimes::do_supervisor::DoOutcome;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq)]
pub struct InvocationState {
    pub id: Uuid,
    pub started_at: Date,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GuideSessionState {
    pub id: Uuid,
    pub thread_id: Uuid,
    pub goal: String,
    pub started_at: Date,
    pub app_bundle_id: Option<String>,
    pub planned_steps: Vec<String>,
    pub steps: Vec<String>,
    pub presented_step_ids: BTreeSet<Uuid>,
    pub actionable_step_ids: BTreeSet<Uuid>,
}

impl GuideSessionState {
    pub fn new(id: Uuid, goal: impl Into<String>, started_at: Date, app_bundle_id: Option<String>) -> Self {
        Self {
            id,
            thread_id: Uuid::new_v4(),
            goal: goal.into(),
            started_at,
            app_bundle_id,
            planned_steps: Vec::new(),
            steps: Vec::new(),
            presented_step_ids: BTreeSet::new(),
            actionable_step_ids: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AskSessionState {
    pub id: Uuid,
    pub thread_id: Option<Uuid>,
    pub pending_guide_request: Option<WaitingInput>,
    pub started_at: Date,
    pub question: String,
    pub answer_text: Option<String>,
    pub follow_up_prompt: Option<String>,
    pub turn_count: i64,
    pub is_working: bool,
}

impl AskSessionState {
    pub fn new(id: Uuid, started_at: Date, question: impl Into<String>) -> Self {
        Self {
            id,
            thread_id: None,
            pending_guide_request: None,
            started_at,
            question: question.into(),
            answer_text: None,
            follow_up_prompt: None,
            turn_count: 0,
            is_working: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TalkSessionState {
    pub id: Uuid,
    pub thread_id: Option<Uuid>,
    pub started_at: Date,
    pub transcript: String,
    pub answer_text: Option<String>,
    pub turn_count: i64,
    pub is_listening: bool,
    pub is_working: bool,
}

impl TalkSessionState {
    pub fn new(id: Uuid, started_at: Date, transcript: impl Into<String>) -> Self {
        Self {
            id,
            thread_id: None,
            started_at,
            transcript: transcript.into(),
            answer_text: None,
            turn_count: 0,
            is_listening: false,
            is_working: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExecutionPhase {
    Starting,
    Running,
    Paused,
    AwaitingApproval,
    Verifying,
    Stopping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExecutionFinalizationPhase {
    Verifying,
    Stopping,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExecutionLifecycle {
    Starting,
    Running,
    Paused,
    AwaitingApproval(ExecutionApproval),
    Verifying,
    Stopping,
    Finalizing(ExecutionFinalizationPhase),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionApproval {
    pub id: Uuid,
    pub action_summary: String,
    pub tier: TrustTier,
}

impl ExecutionApproval {
    pub fn new(id: Uuid) -> Self {
        Self { id, action_summary: String::new(), tier: TrustTier::Green }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionStepEvidence {
    pub id: String,
    pub summary: String,
    pub tier: TrustTier,
    pub reversible: bool,
    pub started_at: Date,
    pub index: i64,
    verification_note: Option<String>,
}

impl ExecutionStepEvidence {
    /// The Swift initializer's defaults: green, reversible, `distantPast`, index 0.
    pub fn new(id: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            summary: summary.into(),
            tier: TrustTier::Green,
            reversible: true,
            started_at: Date::from_reference(-63_114_076_800.0),
            index: 0,
            verification_note: None,
        }
    }

    pub fn with(mut self, tier: TrustTier, reversible: bool, started_at: Date, index: i64) -> Self {
        self.tier = tier;
        self.reversible = reversible;
        self.started_at = started_at;
        self.index = index;
        self
    }

    pub fn verification_note(&self) -> Option<&str> {
        self.verification_note.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionVerificationEvidence {
    pub step_id: String,
    pub verified: bool,
    pub warning: Option<String>,
    pub evidence: Option<String>,
}

/// `ExecutionSessionState`. Fields Swift marks `fileprivate(set)` change only
/// through `SessionController`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionSessionState {
    pub task_id: Uuid,
    pub goal: String,
    pub started_at: Date,
    pub app_bundle_id: Option<String>,
    pub provider_route: Option<String>,
    pub workspace: PathBuf,
    lifecycle: ExecutionLifecycle,
    step_evidence: Vec<ExecutionStepEvidence>,
    verification_evidence: Vec<ExecutionVerificationEvidence>,
    initial_warnings: Vec<String>,
    total_steps: i64,
    stop_requested: bool,
    finalization_outcome: Option<DoOutcome>,
}

/// The fields of `ExecutionSessionState.init`.
#[derive(Debug, Clone)]
pub struct ExecutionParts {
    pub task_id: Uuid,
    pub goal: String,
    pub started_at: Date,
    pub app_bundle_id: Option<String>,
    pub provider_route: Option<String>,
    pub workspace: PathBuf,
    pub lifecycle: ExecutionLifecycle,
    pub step_evidence: Vec<ExecutionStepEvidence>,
    pub verification_evidence: Vec<ExecutionVerificationEvidence>,
    pub initial_warnings: Vec<String>,
    pub total_steps: i64,
    pub stop_requested: bool,
    pub finalization_outcome: Option<DoOutcome>,
}

impl ExecutionParts {
    pub fn new(
        task_id: Uuid,
        goal: impl Into<String>,
        started_at: Date,
        app_bundle_id: Option<String>,
        workspace: impl Into<PathBuf>,
        lifecycle: ExecutionLifecycle,
    ) -> Self {
        Self {
            task_id,
            goal: goal.into(),
            started_at,
            app_bundle_id,
            provider_route: None,
            workspace: workspace.into(),
            lifecycle,
            step_evidence: Vec::new(),
            verification_evidence: Vec::new(),
            initial_warnings: Vec::new(),
            total_steps: 0,
            stop_requested: false,
            finalization_outcome: None,
        }
    }
}

impl ExecutionSessionState {
    /// Panics on a negative `total_steps`, as Swift's `precondition` does.
    pub fn new(parts: ExecutionParts) -> Self {
        assert!(parts.total_steps >= 0, "total_steps must not be negative");
        Self {
            task_id: parts.task_id,
            goal: parts.goal,
            started_at: parts.started_at,
            app_bundle_id: parts.app_bundle_id,
            provider_route: parts.provider_route,
            workspace: parts.workspace,
            lifecycle: parts.lifecycle,
            step_evidence: parts.step_evidence,
            verification_evidence: parts.verification_evidence,
            initial_warnings: parts.initial_warnings,
            total_steps: parts.total_steps,
            stop_requested: parts.stop_requested,
            finalization_outcome: parts.finalization_outcome,
        }
    }

    pub fn lifecycle(&self) -> &ExecutionLifecycle {
        &self.lifecycle
    }

    pub fn step_evidence(&self) -> &[ExecutionStepEvidence] {
        &self.step_evidence
    }

    pub fn verification_evidence(&self) -> &[ExecutionVerificationEvidence] {
        &self.verification_evidence
    }

    pub fn initial_warnings(&self) -> &[String] {
        &self.initial_warnings
    }

    pub fn total_steps(&self) -> i64 {
        self.total_steps
    }

    pub fn stop_requested(&self) -> bool {
        self.stop_requested
    }

    pub fn finalization_outcome(&self) -> Option<&DoOutcome> {
        self.finalization_outcome.as_ref()
    }

    pub fn phase(&self) -> ExecutionPhase {
        match self.lifecycle {
            ExecutionLifecycle::Starting => ExecutionPhase::Starting,
            ExecutionLifecycle::Running => ExecutionPhase::Running,
            ExecutionLifecycle::Paused => ExecutionPhase::Paused,
            ExecutionLifecycle::AwaitingApproval(_) => ExecutionPhase::AwaitingApproval,
            ExecutionLifecycle::Verifying => ExecutionPhase::Verifying,
            ExecutionLifecycle::Stopping => ExecutionPhase::Stopping,
            ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying) => ExecutionPhase::Verifying,
            ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping) => ExecutionPhase::Stopping,
        }
    }

    pub fn is_finalized(&self) -> bool {
        matches!(self.lifecycle, ExecutionLifecycle::Finalizing(_))
    }

    pub fn pending_approval_id(&self) -> Option<Uuid> {
        match &self.lifecycle {
            ExecutionLifecycle::AwaitingApproval(approval) => Some(approval.id),
            _ => None,
        }
    }

    pub fn steps(&self) -> Vec<String> {
        self.step_evidence.iter().map(|step| step.summary.clone()).collect()
    }

    pub fn verification_results(&self) -> Vec<bool> {
        self.verification_evidence.iter().map(|evidence| evidence.verified).collect()
    }

    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = self.initial_warnings.clone();
        warnings.extend(self.verification_evidence.iter().filter_map(|evidence| evidence.warning.clone()));
        warnings
    }

    pub fn progress(&self) -> f64 {
        if self.step_evidence.is_empty() && self.total_steps <= 0 {
            return if self.lifecycle == ExecutionLifecycle::Starting { 0.0 } else { 1.0 };
        }
        if self.total_steps <= 0 {
            return 0.99;
        }
        let index = self.step_evidence.last().map_or(0, |step| step.index);
        (index as f64 / self.total_steps as f64).clamp(0.0, 0.99)
    }

    pub fn current_tier(&self) -> Option<TrustTier> {
        match &self.lifecycle {
            ExecutionLifecycle::AwaitingApproval(approval) => Some(approval.tier),
            _ => self.step_evidence.last().map(|step| step.tier),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReportOutcome {
    Completed,
    Stopped,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReportState {
    pub task_id: Uuid,
    pub summary: String,
    pub outcome: ReportOutcome,
}

impl ReportState {
    pub fn new(task_id: Uuid, summary: impl Into<String>, outcome: ReportOutcome) -> Self {
        Self { task_id, summary: summary.into(), outcome }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFailure {
    pub task_id: Option<Uuid>,
    pub goal: Option<String>,
    pub message: String,
}

impl SessionFailure {
    pub fn message(message: impl Into<String>) -> Self {
        Self { task_id: None, goal: None, message: message.into() }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum SessionState {
    #[default]
    Idle,
    Invoking(InvocationState),
    Guiding(GuideSessionState),
    Asking(AskSessionState),
    Talking(TalkSessionState),
    Executing(ExecutionSessionState),
    Reporting(ReportState),
    Failed(SessionFailure),
}

impl SessionState {
    pub fn is_talking_session(&self) -> bool {
        matches!(self, Self::Talking(_))
    }

    pub fn is_asking_session(&self) -> bool {
        matches!(self, Self::Asking(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DismissalDirective {
    Dismiss,
    StopExecution,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IllegalSessionTransitionError {
    pub state: Box<SessionState>,
    pub operation: String,
}

impl std::fmt::Display for IllegalSessionTransitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "illegal session transition: {}", self.operation)
    }
}

impl std::error::Error for IllegalSessionTransitionError {}

pub type TransitionResult<T = ()> = Result<T, IllegalSessionTransitionError>;

pub const STOP_WHILE_FINISHING: &str = "stop was requested while finishing; completed actions were not undone";

/// A guide step for `replace_guide_plan`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedGuideStep {
    pub id: Uuid,
    pub instruction: String,
    pub actionable: bool,
}

/// The arguments of `recordExecutionStep` after the step's ID and summary.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRecord {
    pub tier: TrustTier,
    pub reversible: bool,
    pub index: i64,
    pub started_at: Date,
    pub finished: bool,
}

impl Default for StepRecord {
    fn default() -> Self {
        Self { tier: TrustTier::Green, reversible: true, index: 0, started_at: Date::now(), finished: false }
    }
}

type Observer = Box<dyn Fn(&SessionState)>;

/// `SessionController`. Lives on the main actor; every method runs to
/// completion with no suspension point, so each transition is one atomic step.
#[derive(Default)]
pub struct SessionController {
    state: SessionState,
    on_transition_rejected: Option<Box<dyn Fn()>>,
    on_change: Option<Observer>,
}

fn illegal<T>(state: &SessionState, operation: impl Into<String>) -> TransitionResult<T> {
    Err(IllegalSessionTransitionError { state: Box::new(state.clone()), operation: operation.into() })
}

impl SessionController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    pub fn set_on_transition_rejected(&mut self, callback: impl Fn() + 'static) {
        self.on_transition_rejected = Some(Box::new(callback));
    }

    /// Called after every assignment of `state`, as `@Published` notifies observers.
    pub fn set_on_change(&mut self, callback: impl Fn(&SessionState) + 'static) {
        self.on_change = Some(Box::new(callback));
    }

    fn set(&mut self, state: SessionState) {
        self.state = state;
        if let Some(on_change) = &self.on_change {
            on_change(&self.state);
        }
    }

    pub fn transition(&mut self, operation: impl FnOnce(&mut Self) -> TransitionResult) -> bool {
        match operation(self) {
            Ok(()) => true,
            Err(_) => {
                if let Some(callback) = &self.on_transition_rejected {
                    callback();
                }
                false
            }
        }
    }

    pub fn debug_set(&mut self, state: SessionState) {
        self.set(state);
    }

    pub fn wake(&mut self, at: Date, attempt_id: Uuid) -> TransitionResult {
        if self.state != SessionState::Idle {
            return illegal(&self.state, "wake");
        }
        self.set(SessionState::Invoking(InvocationState { id: attempt_id, started_at: at }));
        Ok(())
    }

    pub fn retry(&mut self, at: Date, attempt_id: Uuid) -> TransitionResult<String> {
        let goal = match &self.state {
            SessionState::Failed(failure) => {
                failure.goal.clone().filter(|goal| !perry_core::text::trim(goal).is_empty())
            }
            _ => None,
        };
        let Some(goal) = goal else {
            return illegal(&self.state, "retry");
        };
        self.set(SessionState::Invoking(InvocationState { id: attempt_id, started_at: at }));
        Ok(goal)
    }

    pub fn cancel_invocation(&mut self, attempt_id: Uuid) -> TransitionResult {
        if !self.is_invoking(attempt_id) {
            return illegal(&self.state, "cancel invocation");
        }
        self.set(SessionState::Idle);
        Ok(())
    }

    pub fn current_or_fresh_attempt_id(&self) -> Uuid {
        match &self.state {
            SessionState::Invoking(invocation) => invocation.id,
            _ => Uuid::new_v4(),
        }
    }

    pub fn is_invoking(&self, attempt_id: Uuid) -> bool {
        matches!(&self.state, SessionState::Invoking(invocation) if invocation.id == attempt_id)
    }

    pub fn begin_invoking_if_needed(&mut self, attempt_id: Uuid) -> bool {
        match &self.state {
            SessionState::Idle => self.wake(Date::now(), attempt_id).is_ok(),
            SessionState::Reporting(_) | SessionState::Failed(_) => {
                self.complete_dismissal().is_ok() && self.wake(Date::now(), attempt_id).is_ok()
            }
            SessionState::Invoking(invocation) => invocation.id == attempt_id,
            _ => false,
        }
    }

    pub fn start_guide(&mut self, guide: GuideSessionState, attempt_id: Uuid) -> TransitionResult {
        if !self.is_invoking(attempt_id) {
            return illegal(&self.state, "start guide");
        }
        self.set(SessionState::Guiding(guide));
        Ok(())
    }

    pub fn start_ask(&mut self, ask: AskSessionState, attempt_id: Uuid) -> TransitionResult {
        if !self.is_invoking(attempt_id) {
            return illegal(&self.state, "start ask");
        }
        self.set(SessionState::Asking(ask));
        Ok(())
    }

    pub fn update_ask(&mut self, update: impl FnOnce(&mut AskSessionState)) {
        let SessionState::Asking(ask) = &self.state else { return };
        let mut ask = ask.clone();
        update(&mut ask);
        self.set(SessionState::Asking(ask));
    }

    pub fn start_talk(&mut self, talk: TalkSessionState, attempt_id: Uuid) -> TransitionResult {
        if !self.is_invoking(attempt_id) {
            return illegal(&self.state, "start talk");
        }
        self.set(SessionState::Talking(talk));
        Ok(())
    }

    pub fn update_talk(&mut self, update: impl FnOnce(&mut TalkSessionState)) {
        let SessionState::Talking(talk) = &self.state else { return };
        let mut talk = talk.clone();
        update(&mut talk);
        self.set(SessionState::Talking(talk));
    }

    pub fn start_execution(&mut self, execution: ExecutionSessionState, attempt_id: Uuid) -> TransitionResult {
        if !self.is_invoking(attempt_id)
            || execution.lifecycle != ExecutionLifecycle::Starting
            || !execution.step_evidence.is_empty()
            || !execution.verification_evidence.is_empty()
            || execution.total_steps != 0
        {
            return illegal(&self.state, "start execution");
        }
        self.set(SessionState::Executing(execution));
        Ok(())
    }

    fn unfinalized_execution(&self, operation: &str) -> TransitionResult<ExecutionSessionState> {
        match &self.state {
            SessionState::Executing(execution) if !execution.is_finalized() => Ok(execution.clone()),
            _ => illegal(&self.state, operation),
        }
    }

    pub fn set_execution_phase(&mut self, phase: ExecutionPhase) -> TransitionResult {
        let mut execution = self.unfinalized_execution("set execution phase")?;
        if phase == ExecutionPhase::AwaitingApproval {
            return illegal(&self.state, "set execution phase to awaiting approval");
        }
        if !Self::can_transition(execution.phase(), phase) {
            return illegal(&self.state, format!("set execution phase to {phase:?}"));
        }
        execution.lifecycle = match phase {
            ExecutionPhase::Starting => ExecutionLifecycle::Starting,
            ExecutionPhase::Running => ExecutionLifecycle::Running,
            ExecutionPhase::Paused => ExecutionLifecycle::Paused,
            ExecutionPhase::Verifying => ExecutionLifecycle::Verifying,
            ExecutionPhase::Stopping => ExecutionLifecycle::Stopping,
            ExecutionPhase::AwaitingApproval => return illegal(&self.state, "await approval without an ID"),
        };
        self.set(SessionState::Executing(execution));
        Ok(())
    }

    pub fn await_approval(
        &mut self,
        approval_id: Uuid,
        action_summary: impl Into<String>,
        tier: TrustTier,
    ) -> TransitionResult {
        let mut execution = self.unfinalized_execution("await approval")?;
        if !Self::can_transition(execution.phase(), ExecutionPhase::AwaitingApproval) {
            return illegal(&self.state, "await approval");
        }
        execution.lifecycle = ExecutionLifecycle::AwaitingApproval(ExecutionApproval {
            id: approval_id,
            action_summary: action_summary.into(),
            tier,
        });
        self.set(SessionState::Executing(execution));
        Ok(())
    }

    pub fn approval_is_current(&self, approval_id: Uuid) -> bool {
        match &self.state {
            SessionState::Executing(execution) => {
                execution.phase() == ExecutionPhase::AwaitingApproval
                    && execution.pending_approval_id() == Some(approval_id)
            }
            _ => false,
        }
    }

    pub fn accept_approval(&mut self, approval_id: Uuid) -> TransitionResult {
        let mut execution = match &self.state {
            SessionState::Executing(execution) if matches!(&execution.lifecycle, ExecutionLifecycle::AwaitingApproval(approval) if approval.id == approval_id) => {
                execution.clone()
            }
            _ => return illegal(&self.state, "accept stale approval"),
        };
        execution.lifecycle = ExecutionLifecycle::Running;
        self.set(SessionState::Executing(execution));
        Ok(())
    }

    pub fn replace_guide_plan(&mut self, steps: &[PlannedGuideStep]) -> TransitionResult {
        let SessionState::Guiding(guide) = &self.state else {
            return illegal(&self.state, "replace guide plan");
        };
        let mut guide = guide.clone();
        guide.planned_steps = steps.iter().map(|step| step.instruction.clone()).collect();
        self.set(SessionState::Guiding(guide));
        Ok(())
    }

    pub fn record_guide_step(
        &mut self,
        id: Uuid,
        instruction: impl Into<String>,
        actionable: bool,
    ) -> TransitionResult {
        let SessionState::Guiding(guide) = &self.state else {
            return illegal(&self.state, "record guide step");
        };
        let mut guide = guide.clone();
        if guide.presented_step_ids.insert(id) {
            guide.steps.push(instruction.into());
            if actionable {
                guide.actionable_step_ids.insert(id);
            }
        }
        self.set(SessionState::Guiding(guide));
        Ok(())
    }

    pub fn set_planned_step_count(&mut self, count: i64) -> TransitionResult {
        if count < 0 {
            return illegal(&self.state, "set planned step count");
        }
        let mut execution = self.unfinalized_execution("set planned step count")?;
        execution.total_steps = count;
        self.set(SessionState::Executing(execution));
        Ok(())
    }

    pub fn record_execution_step(&mut self, id: &str, summary: &str, record: StepRecord) -> TransitionResult {
        let mut execution = match &self.state {
            SessionState::Executing(execution)
                if execution.lifecycle == ExecutionLifecycle::Running
                    || (record.finished
                        && matches!(
                            execution.lifecycle,
                            ExecutionLifecycle::Paused | ExecutionLifecycle::Stopping | ExecutionLifecycle::Verifying
                        )) =>
            {
                execution.clone()
            }
            _ => return illegal(&self.state, "record execution step"),
        };
        if record.index < 0 {
            return illegal(&self.state, "record execution step with negative index");
        }
        if let Some(existing) = execution.step_evidence.iter().find(|step| step.id == id) {
            if existing.summary != summary {
                return illegal(&self.state, "record conflicting execution step");
            }
            return Ok(());
        }
        execution.step_evidence.push(ExecutionStepEvidence {
            id: id.into(),
            summary: summary.into(),
            tier: record.tier,
            reversible: record.reversible,
            started_at: record.started_at,
            index: record.index,
            verification_note: None,
        });
        self.set(SessionState::Executing(execution));
        Ok(())
    }

    pub fn record_verification(
        &mut self,
        step_id: &str,
        verified: bool,
        warning: Option<&str>,
        evidence: Option<&str>,
    ) -> TransitionResult {
        let mut execution = self.unfinalized_execution("record verification")?;
        let verification = ExecutionVerificationEvidence {
            step_id: step_id.into(),
            verified,
            warning: warning.filter(|text| !text.is_empty()).map(str::to_owned),
            evidence: evidence.filter(|text| !text.is_empty()).map(str::to_owned),
        };
        if let Some(existing) = execution.verification_evidence.iter().find(|existing| existing.step_id == step_id) {
            if *existing != verification {
                return illegal(&self.state, "record conflicting verification");
            }
            return Ok(());
        }
        if !execution.step_evidence.iter().any(|step| step.id == step_id) {
            return illegal(&self.state, "record verification for unknown step");
        }
        execution.verification_evidence.push(verification);
        self.set(SessionState::Executing(execution));
        Ok(())
    }

    pub fn record_verification_note(&mut self, step_id: &str, note: &str) -> TransitionResult {
        let mut execution = self.unfinalized_execution("record verification note")?;
        let Some(index) = execution.step_evidence.iter().position(|step| step.id == step_id) else {
            return illegal(&self.state, "record verification note for unknown step");
        };
        let current = &execution.step_evidence[index].verification_note;
        if current.as_deref().is_some_and(|existing| existing != note) {
            return illegal(&self.state, "record conflicting verification note");
        }
        execution.step_evidence[index].verification_note = Some(note.into());
        self.set(SessionState::Executing(execution));
        Ok(())
    }

    pub fn begin_finalization(
        &mut self,
        reported_outcome: DoOutcome,
    ) -> TransitionResult<(ExecutionSessionState, DoOutcome)> {
        let mut execution = self.unfinalized_execution("begin finalization")?;
        let outcome = match reported_outcome {
            DoOutcome::Completed { .. } => match execution.lifecycle {
                ExecutionLifecycle::Stopping if execution.stop_requested => {
                    execution.lifecycle = ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping);
                    DoOutcome::blocked(STOP_WHILE_FINISHING)
                }
                ExecutionLifecycle::Running | ExecutionLifecycle::Paused | ExecutionLifecycle::Verifying => {
                    execution.lifecycle = ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying);
                    reported_outcome
                }
                ExecutionLifecycle::Stopping => {
                    execution.lifecycle = ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping);
                    DoOutcome::Failed {
                        step_summary: "completion".into(),
                        reason: "completion arrived while execution was stopping".into(),
                    }
                }
                ExecutionLifecycle::Starting
                | ExecutionLifecycle::AwaitingApproval(_)
                | ExecutionLifecycle::Finalizing(_) => {
                    execution.lifecycle = ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping);
                    DoOutcome::Failed {
                        step_summary: "completion".into(),
                        reason: "completion arrived before execution was allowed to finish".into(),
                    }
                }
            },
            DoOutcome::Blocked { .. } | DoOutcome::Failed { .. } => {
                execution.lifecycle = ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping);
                reported_outcome
            }
        };
        self.set(SessionState::Executing(execution.clone()));
        Ok((execution, outcome))
    }

    pub fn commit_finalization(
        &mut self,
        task_id: Uuid,
        reported_outcome: DoOutcome,
    ) -> TransitionResult<(ExecutionSessionState, DoOutcome)> {
        let mut execution = match &self.state {
            SessionState::Executing(execution)
                if execution.task_id == task_id
                    && execution.is_finalized()
                    && execution.finalization_outcome.is_none() =>
            {
                execution.clone()
            }
            _ => return illegal(&self.state, "commit finalization"),
        };
        let outcome = if execution.stop_requested {
            execution.lifecycle = ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping);
            DoOutcome::blocked(STOP_WHILE_FINISHING)
        } else {
            reported_outcome
        };
        execution.finalization_outcome = Some(outcome.clone());
        self.set(SessionState::Executing(execution.clone()));
        Ok((execution, outcome))
    }

    pub fn report(&mut self, summary: impl Into<String>, outcome: ReportOutcome) -> TransitionResult {
        let execution = match &self.state {
            SessionState::Executing(execution)
                if execution.is_finalized()
                    && matches!(execution.phase(), ExecutionPhase::Verifying | ExecutionPhase::Stopping) =>
            {
                execution.clone()
            }
            _ => return illegal(&self.state, "report"),
        };
        let effective = match &execution.finalization_outcome {
            Some(DoOutcome::Completed { .. }) => ReportOutcome::Completed,
            Some(DoOutcome::Blocked { .. }) => ReportOutcome::Stopped,
            Some(DoOutcome::Failed { .. }) => return illegal(&self.state, "report failed finalization"),
            None if execution.stop_requested => ReportOutcome::Stopped,
            None => outcome,
        };
        self.set(SessionState::Reporting(ReportState::new(execution.task_id, summary, effective)));
        Ok(())
    }

    pub fn finish_guide(&mut self, summary: impl Into<String>, outcome: ReportOutcome) -> TransitionResult {
        let SessionState::Guiding(guide) = &self.state else {
            return illegal(&self.state, "finish guide");
        };
        let id = guide.id;
        self.set(SessionState::Reporting(ReportState::new(id, summary, outcome)));
        Ok(())
    }

    pub fn fail(&mut self, failure: SessionFailure) -> TransitionResult {
        match self.state {
            SessionState::Invoking(_)
            | SessionState::Guiding(_)
            | SessionState::Asking(_)
            | SessionState::Talking(_)
            | SessionState::Executing(_) => {
                self.set(SessionState::Failed(failure));
                Ok(())
            }
            SessionState::Idle | SessionState::Reporting(_) | SessionState::Failed(_) => illegal(&self.state, "fail"),
        }
    }

    pub fn request_dismissal(&mut self) -> DismissalDirective {
        if !matches!(self.state, SessionState::Executing(_)) {
            self.set(SessionState::Idle);
            return DismissalDirective::Dismiss;
        }
        self.request_stop()
    }

    pub fn request_stop(&mut self) -> DismissalDirective {
        let SessionState::Executing(execution) = &self.state else {
            return DismissalDirective::Dismiss;
        };
        if execution.finalization_outcome.is_some() {
            return DismissalDirective::Dismiss;
        }
        let mut execution = execution.clone();
        match execution.lifecycle {
            ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying) => {
                execution.stop_requested = true;
                execution.lifecycle = ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping);
                self.set(SessionState::Executing(execution));
            }
            ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping) => {}
            _ => {
                execution.stop_requested = true;
                execution.lifecycle = ExecutionLifecycle::Stopping;
                self.set(SessionState::Executing(execution));
            }
        }
        DismissalDirective::StopExecution
    }

    pub fn complete_dismissal(&mut self) -> TransitionResult {
        match self.state {
            SessionState::Executing(_) => illegal(&self.state, "complete dismissal"),
            _ => {
                self.set(SessionState::Idle);
                Ok(())
            }
        }
    }

    fn can_transition(current: ExecutionPhase, next: ExecutionPhase) -> bool {
        use ExecutionPhase::{AwaitingApproval, Paused, Running, Starting, Stopping, Verifying};
        matches!(
            (current, next),
            (Starting, Running)
                | (Starting, Stopping)
                | (Running, Paused)
                | (Running, AwaitingApproval)
                | (Running, Verifying)
                | (Running, Stopping)
                | (Paused, Running)
                | (Paused, AwaitingApproval)
                | (Paused, Stopping)
                | (AwaitingApproval, Stopping)
                | (Verifying, Running)
                | (Verifying, Stopping)
        ) || current == next
    }
}
