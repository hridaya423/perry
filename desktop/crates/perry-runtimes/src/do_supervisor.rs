//! `DoSupervisor`: runs an approved plan one action at a time, with pause, steer, cancel,
//! per-action timeouts, independent verification and an activity record of every step.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

use perry_core::TrustTier;
use perry_core::action_policy::{ActionId, ApprovalScope, IdempotencyPolicy};
use perry_core::activity_log::{ActivityEntry, ActivityLog, ActivityOutcome};
use perry_core::transcript_store::TranscriptOutcome;
use perry_core::trust_guard::{TrustGuard, WindowContext};
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

use crate::BoxFuture;
use crate::action_policy_table::OperationKind;
use crate::agent_runtime::{ActionExecutionResult, ExecutableActionExecutor};
use crate::errors::{ExecutionApprovalError, RuntimeError};
use crate::execution_approval_grant::{ApprovedExecutableAction, ExecutionApprovalGrant, GrantScope};
use crate::execution_plan::{ExecutableAction, ExecutionPlan, canonical_json};
use crate::runtime_types::{
    DoEvent, NoOpTypedActionVerifier, ScreenContext, TypedActionVerifier, TypedDoEvent, VerificationStatus,
};
use crate::swift_text::{debug_string, double_description, same_text};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmationRequest {
    pub id: Uuid,
    pub action_summary: String,
    pub tier: TrustTier,
    pub reason: String,
    pub target_summary: Option<String>,
    pub required_text: Option<String>,
    pub reversible: bool,
}

/// Asks the person to approve one step. `cancel` fires when the supervisor stops.
pub trait Confirmer: Send + Sync {
    fn request_confirmation<'a>(
        &'a self,
        request: &'a ConfirmationRequest,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, bool>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoOutcome {
    Completed { steps_run: usize },
    Blocked { reason: String },
    Failed { step_summary: String, reason: String },
}

impl DoOutcome {
    pub fn is_completed(&self) -> bool {
        matches!(self, Self::Completed { .. })
    }

    pub fn transcript_outcome(&self) -> TranscriptOutcome {
        match self {
            Self::Completed { .. } => TranscriptOutcome::Completed,
            Self::Blocked { .. } => TranscriptOutcome::Stopped,
            Self::Failed { .. } => TranscriptOutcome::Failed,
        }
    }

    pub fn blocked(reason: impl Into<String>) -> Self {
        Self::Blocked { reason: reason.into() }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum ActionExecutionError {
    TimedOut { action_id: ActionId, timeout: f64 },
    DuplicateAction { action_id: ActionId, policy: IdempotencyPolicy },
    ConflictingIdempotencyKey(String),
    TypedResultActionMismatch { expected: ActionId, actual: ActionId },
    TypedResultOperationMismatch,
    VerificationFailed(String),
}

fn policy_description(policy: &IdempotencyPolicy) -> String {
    match policy {
        IdempotencyPolicy::Idempotent => "idempotent".into(),
        IdempotencyPolicy::NonIdempotent => "nonIdempotent".into(),
        IdempotencyPolicy::Keyed(key) => format!("keyed({})", debug_string(key)),
    }
}

impl fmt::Display for ActionExecutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TimedOut { action_id, timeout } => {
                write!(f, "action {action_id} exceeded its {}-second timeout", double_description(*timeout))
            }
            Self::DuplicateAction { action_id, policy } => {
                write!(f, "action {action_id} cannot be executed again under {}", policy_description(policy))
            }
            Self::ConflictingIdempotencyKey(key) => {
                write!(f, "idempotency key {key} was reused for a different action")
            }
            Self::TypedResultActionMismatch { expected, actual } => {
                write!(f, "executor returned result for action {actual}, expected {expected}")
            }
            Self::TypedResultOperationMismatch => {
                f.write_str("executor returned a different operation than the planned action")
            }
            Self::VerificationFailed(reason) => write!(f, "verification failed: {reason}"),
        }
    }
}

enum StepError {
    Cancelled,
    Failed(String),
}

impl From<ActionExecutionError> for StepError {
    fn from(error: ActionExecutionError) -> Self {
        Self::Failed(error.to_string())
    }
}

impl From<RuntimeError> for StepError {
    fn from(error: RuntimeError) -> Self {
        match error {
            RuntimeError::Cancelled => Self::Cancelled,
            error => Self::Failed(error.to_string()),
        }
    }
}

enum ActionExecutionOutcome {
    Succeeded,
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Running,
    Paused,
    AwaitingApproval,
    Finished,
}

struct State {
    phase: Phase,
    cancel_requested: bool,
    pause_requested: bool,
    active: CancellationToken,
    in_flight: Option<CancellationToken>,
    attempted_action_policies: HashMap<String, IdempotencyPolicy>,
    idempotency_key_signatures: HashMap<String, String>,
}

/// A run control from the person: [`DoSupervisor::control`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Pause,
    Resume,
    Cancel,
}

pub type EventHandler<E> = Arc<dyn Fn(E) -> BoxFuture<'static, ()> + Send + Sync>;

pub struct DoSupervisor {
    trust_guard: TrustGuard,
    activity_log: Arc<Mutex<ActivityLog>>,
    confirmer: Arc<dyn Confirmer>,
    typed_verifier: Arc<dyn TypedActionVerifier>,
    on_event: Option<EventHandler<DoEvent>>,
    on_typed_event: Option<EventHandler<TypedDoEvent>>,
    state: Mutex<State>,
}

fn normalized(text: &str) -> String {
    text.nfc().collect()
}

fn timeout_duration(timeout: f64) -> Duration {
    let nanoseconds = timeout * 1_000_000_000.0;
    let nanoseconds = if nanoseconds < u64::MAX as f64 { (nanoseconds as u64).max(1) } else { u64::MAX };
    Duration::from_nanos(nanoseconds)
}

async fn sleep_for(duration: Duration) {
    match tokio::time::Instant::now().checked_add(duration) {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

impl DoSupervisor {
    pub fn new(confirmer: Arc<dyn Confirmer>) -> Self {
        Self {
            trust_guard: TrustGuard::default(),
            activity_log: Arc::new(Mutex::new(ActivityLog::new(None))),
            confirmer,
            typed_verifier: Arc::new(NoOpTypedActionVerifier),
            on_event: None,
            on_typed_event: None,
            state: Mutex::new(State {
                phase: Phase::Idle,
                cancel_requested: false,
                pause_requested: false,
                active: CancellationToken::new(),
                in_flight: None,
                attempted_action_policies: HashMap::new(),
                idempotency_key_signatures: HashMap::new(),
            }),
        }
    }

    pub fn with_trust_guard(mut self, trust_guard: TrustGuard) -> Self {
        self.trust_guard = trust_guard;
        self
    }

    pub fn with_activity_log(mut self, activity_log: Arc<Mutex<ActivityLog>>) -> Self {
        self.activity_log = activity_log;
        self
    }

    pub fn with_typed_verifier(mut self, typed_verifier: Arc<dyn TypedActionVerifier>) -> Self {
        self.typed_verifier = typed_verifier;
        self
    }

    pub fn with_event_handler(mut self, on_event: EventHandler<DoEvent>) -> Self {
        self.on_event = Some(on_event);
        self
    }

    pub fn with_typed_event_handler(mut self, on_typed_event: EventHandler<TypedDoEvent>) -> Self {
        self.on_typed_event = Some(on_typed_event);
        self
    }

    fn phase(&self) -> Phase {
        self.state.lock().unwrap().phase
    }

    fn set_phase(&self, phase: Phase) {
        self.state.lock().unwrap().phase = phase;
    }

    fn cancel_requested(&self) -> bool {
        self.state.lock().unwrap().cancel_requested
    }

    fn active_token(&self) -> CancellationToken {
        self.state.lock().unwrap().active.child_token()
    }

    /// Applies a run control at once, under the lock that admits each action, and returns
    /// the event to emit, if any. `run` clears the controls when it starts, so a caller that
    /// pressed one earlier applies it again once `run` has emitted `Planned`.
    pub fn control(&self, control: Control) -> Option<DoEvent> {
        let mut state = self.state.lock().unwrap();
        match control {
            Control::Pause => {
                state.pause_requested = true;
                (state.phase == Phase::Running).then(|| {
                    state.phase = Phase::Paused;
                    DoEvent::Paused
                })
            }
            Control::Resume => {
                state.pause_requested = false;
                (state.phase == Phase::Paused).then(|| {
                    state.phase = Phase::Running;
                    DoEvent::Resumed
                })
            }
            Control::Cancel => {
                state.cancel_requested = true;
                state.active.cancel();
                if let Some(in_flight) = &state.in_flight {
                    in_flight.cancel();
                }
                (!matches!(state.phase, Phase::Idle | Phase::Finished)).then(|| {
                    state.phase = Phase::Finished;
                    DoEvent::Stopped { reason: "user cancelled the task".into() }
                })
            }
        }
    }

    pub async fn pause(&self) {
        if let Some(event) = self.control(Control::Pause) {
            self.emit(event).await;
        }
    }

    pub async fn resume(&self) {
        if let Some(event) = self.control(Control::Resume) {
            self.emit(event).await;
        }
    }

    pub async fn steer(&self, instruction: &str) {
        let trimmed = perry_core::text::trim(instruction);
        if trimmed.is_empty() || !matches!(self.phase(), Phase::Running | Phase::Paused) {
            return;
        }
        self.emit(DoEvent::Steered(trimmed.to_owned())).await;
    }

    pub async fn cancel(&self) {
        if let Some(event) = self.control(Control::Cancel) {
            self.emit(event).await;
        }
    }

    pub async fn run(
        &self,
        plan: &ExecutionPlan,
        context: &ScreenContext,
        target_window: Option<&WindowContext>,
        typed_executor: &dyn ExecutableActionExecutor,
    ) -> DoOutcome {
        {
            let mut state = self.state.lock().unwrap();
            if !matches!(state.phase, Phase::Idle | Phase::Finished) {
                return DoOutcome::blocked("a run is already in progress");
            }
            state.phase = Phase::Running;
            state.cancel_requested = false;
            state.pause_requested = false;
            state.active = CancellationToken::new();
        }
        self.emit(DoEvent::Planned { steps: plan.actions().len() }).await;
        let outcome = self.execute(plan, context, target_window, typed_executor).await;
        self.set_phase(Phase::Finished);
        outcome
    }

    async fn execute(
        &self,
        plan: &ExecutionPlan,
        context: &ScreenContext,
        target_window: Option<&WindowContext>,
        typed_executor: &dyn ExecutableActionExecutor,
    ) -> DoOutcome {
        if self.cancel_requested() {
            self.stop("user cancelled before the task started").await;
            return DoOutcome::blocked("user cancelled before the task started");
        }
        self.emit(DoEvent::Started).await;

        let mut plan_approval_grant = None;
        if plan.actions().iter().any(|action| action.approval_requirement == ApprovalScope::Plan) {
            match ExecutionApprovalGrant::new(plan, GrantScope::Plan) {
                Ok(grant) => plan_approval_grant = Some(grant),
                Err(error) => {
                    let reason = format!("typed plan approval could not be issued: {error}");
                    self.mark_failed("approval", &reason).await;
                    return DoOutcome::Failed { step_summary: "approval".into(), reason };
                }
            }
        }

        let bundle_id = target_window.map(|window| window.app_bundle_id.as_str());
        let mut steps_run = 0;
        while steps_run < plan.actions().len() {
            if !self.wait_for_step_boundary().await {
                self.stop("user cancelled the task").await;
                return DoOutcome::blocked("user cancelled the task");
            }

            let action = &plan.actions()[steps_run];
            let policy = action.policy();
            if self.trust_guard.is_window_blocked(target_window) {
                self.finish_unsuccessfully(action, bundle_id).await;
                return DoOutcome::blocked("target window is on the blocked list");
            }
            let kind = action.operation.kind();
            if kind == OperationKind::Integration || kind == OperationKind::AskUser {
                let reason = if kind == OperationKind::Integration {
                    "writes to a connected service"
                } else {
                    "needs your answer"
                };
                if !self.confirm(action, policy.trust_tier, reason, target_window).await {
                    self.finish_unsuccessfully(action, bundle_id).await;
                    return if self.cancel_requested() {
                        DoOutcome::blocked("user cancelled the task")
                    } else {
                        DoOutcome::blocked(format!("user denied {}", action.summary))
                    };
                }
            }

            let approved_action = match approved_typed_action(action, plan, plan_approval_grant.as_ref()) {
                Ok(approved) => approved,
                Err(error) => {
                    let reason = format!("typed action approval failed: {error}");
                    self.fail_action(action, bundle_id, &reason).await;
                    return DoOutcome::Failed { step_summary: action.summary.clone(), reason };
                }
            };
            if let Err(error) = self.reserve(action) {
                let reason = error.to_string();
                self.fail_action(action, bundle_id, &reason).await;
                return DoOutcome::Failed { step_summary: action.summary.clone(), reason };
            }
            if !self.wait_for_step_boundary().await {
                self.stop("user cancelled the task").await;
                return DoOutcome::blocked("user cancelled the task");
            }
            self.emit_typed(TypedDoEvent::ActionStarted {
                index: steps_run,
                action: action.clone(),
                tier: policy.trust_tier,
            })
            .await;
            match self.perform(action, &approved_action, typed_executor, context, bundle_id, &mut steps_run).await {
                ActionExecutionOutcome::Succeeded => {}
                ActionExecutionOutcome::Cancelled => return DoOutcome::blocked("user cancelled the task"),
                ActionExecutionOutcome::Failed(reason) => {
                    return DoOutcome::Failed { step_summary: action.summary.clone(), reason };
                }
            }
        }

        if self.cancel_requested() {
            self.stop("user cancelled the task").await;
            return DoOutcome::blocked("user cancelled the task");
        }
        self.emit(DoEvent::Completed { steps_run }).await;
        DoOutcome::Completed { steps_run }
    }

    async fn confirm(
        &self,
        action: &ExecutableAction,
        tier: TrustTier,
        reason: &str,
        target_window: Option<&WindowContext>,
    ) -> bool {
        {
            let mut state = self.state.lock().unwrap();
            if !matches!(state.phase, Phase::Running | Phase::Paused) {
                return false;
            }
            state.phase = Phase::AwaitingApproval;
        }
        let action_target = target_window.map(|window| format!("{} ({})", window.title, window.app_bundle_id));
        let request = ConfirmationRequest {
            id: Uuid::new_v4(),
            action_summary: action.summary.clone(),
            tier,
            reason: reason.into(),
            required_text: (tier >= TrustTier::Red)
                .then(|| action_target.clone().unwrap_or_else(|| action.summary.clone())),
            target_summary: action_target,
            reversible: action.policy().reversible,
        };
        self.emit(DoEvent::ConfirmationRequested(request.clone())).await;
        if self.cancel_requested() {
            return false;
        }
        let approved = self.confirmer.request_confirmation(&request, self.active_token()).await;
        {
            let mut state = self.state.lock().unwrap();
            if !approved || state.cancel_requested || state.phase != Phase::AwaitingApproval {
                return false;
            }
            state.phase = Phase::Running;
        }
        self.emit(DoEvent::ConfirmationAccepted(request.id)).await;
        !self.cancel_requested()
    }

    fn reserve(&self, action: &ExecutableAction) -> Result<(), ActionExecutionError> {
        let signature = format!(
            "{}|{}|{}",
            action.id.raw_value(),
            action.summary,
            String::from_utf8_lossy(&canonical_json(&action.operation.to_json()))
        );
        let mut state = self.state.lock().unwrap();
        let id = normalized(action.id.raw_value());
        if let Some(previous) = state.attempted_action_policies.get(&id)
            && (*previous != action.idempotency || !action.idempotency.can_repeat())
        {
            return Err(ActionExecutionError::DuplicateAction {
                action_id: action.id.clone(),
                policy: action.idempotency.clone(),
            });
        }
        if let IdempotencyPolicy::Keyed(key) = &action.idempotency {
            let key_id = normalized(key);
            if let Some(previous) = state.idempotency_key_signatures.get(&key_id)
                && !same_text(previous, &signature)
            {
                return Err(ActionExecutionError::ConflictingIdempotencyKey(key.clone()));
            }
            state.idempotency_key_signatures.insert(key_id, signature);
        }
        state.attempted_action_policies.insert(id, action.idempotency.clone());
        Ok(())
    }

    async fn perform(
        &self,
        action: &ExecutableAction,
        approved_action: &ApprovedExecutableAction,
        typed_executor: &dyn ExecutableActionExecutor,
        context: &ScreenContext,
        bundle_id: Option<&str>,
        steps_run: &mut usize,
    ) -> ActionExecutionOutcome {
        match self.perform_steps(action, approved_action, typed_executor, context, bundle_id).await {
            Ok(Some(outcome)) => outcome,
            Ok(None) => {
                *steps_run += 1;
                ActionExecutionOutcome::Succeeded
            }
            Err(StepError::Cancelled) => {
                self.stop("user cancelled the task").await;
                ActionExecutionOutcome::Cancelled
            }
            Err(StepError::Failed(reason)) => self.fail_action(action, bundle_id, &reason).await,
        }
    }

    async fn perform_steps(
        &self,
        action: &ExecutableAction,
        approved_action: &ApprovedExecutableAction,
        typed_executor: &dyn ExecutableActionExecutor,
        context: &ScreenContext,
        bundle_id: Option<&str>,
    ) -> Result<Option<ActionExecutionOutcome>, StepError> {
        let result = self.execute_with_timeout(approved_action, typed_executor).await?;
        if self.cancel_requested() {
            self.stop("user cancelled the task").await;
            return Ok(Some(ActionExecutionOutcome::Cancelled));
        }
        if !same_text(result.action_id.raw_value(), action.id.raw_value()) {
            return Err(ActionExecutionError::TypedResultActionMismatch {
                expected: action.id.clone(),
                actual: result.action_id.clone(),
            }
            .into());
        }
        if result.operation != action.operation {
            return Err(ActionExecutionError::TypedResultOperationMismatch.into());
        }
        let verification = self.typed_verifier.verify(approved_action, &result, context, self.active_token()).await;
        if self.cancel_requested() {
            self.stop("user cancelled the task").await;
            return Ok(Some(ActionExecutionOutcome::Cancelled));
        }
        self.emit_typed(TypedDoEvent::Verification { action: action.clone(), status: verification.clone() }).await;
        let verified = match verification {
            VerificationStatus::Verified { .. } => Some(true),
            VerificationStatus::NotRequired => {
                return Err(ActionExecutionError::VerificationFailed(
                    "typed action postcondition was not independently verified".into(),
                )
                .into());
            }
            VerificationStatus::Unverified { reason } => {
                return Err(ActionExecutionError::VerificationFailed(reason).into());
            }
        };
        let policy = action.policy();
        let recorded = self.record(
            &action.summary,
            bundle_id,
            policy.trust_tier,
            ActivityOutcome::Confirmed,
            policy.reversible,
            verified,
        );
        if !recorded {
            let reason = "could not persist activity log";
            self.mark_failed(&action.summary, reason).await;
            return Ok(Some(ActionExecutionOutcome::Failed(reason.into())));
        }
        if self.cancel_requested() {
            self.stop("user cancelled the task").await;
            return Ok(Some(ActionExecutionOutcome::Cancelled));
        }
        Ok(None)
    }

    async fn fail_action(
        &self,
        action: &ExecutableAction,
        bundle_id: Option<&str>,
        reason: &str,
    ) -> ActionExecutionOutcome {
        let policy = action.policy();
        self.record(
            &action.summary,
            bundle_id,
            policy.trust_tier,
            ActivityOutcome::Denied,
            policy.reversible,
            Some(false),
        );
        self.mark_failed(&action.summary, reason).await;
        ActionExecutionOutcome::Failed(reason.into())
    }

    /// Runs an admitted action. Its executor is first polled with a token no Stop has reached,
    /// so an action announced as started always begins; a Stop after that cancels it in flight.
    async fn execute_with_timeout(
        &self,
        approved_action: &ApprovedExecutableAction,
        executor: &dyn ExecutableActionExecutor,
    ) -> Result<ActionExecutionResult, StepError> {
        let action = &approved_action.action;
        let token = CancellationToken::new();
        let mut execution = executor.execute(approved_action, token.clone());
        let first = std::future::poll_fn(|cx| Poll::Ready(execution.as_mut().poll(cx))).await;
        {
            let mut state = self.state.lock().unwrap();
            if state.cancel_requested {
                token.cancel();
            }
            state.in_flight = Some(token.clone());
        }
        let result = match first {
            Poll::Ready(result) => Ok(result?),
            Poll::Pending => tokio::select! {
                result = &mut execution => Ok(result?),
                () = sleep_for(timeout_duration(action.timeout)) => {
                    token.cancel();
                    let _ = execution.await;
                    Err(ActionExecutionError::TimedOut { action_id: action.id.clone(), timeout: action.timeout }.into())
                }
            },
        };
        self.state.lock().unwrap().in_flight = None;
        result
    }

    async fn finish_unsuccessfully(&self, action: &ExecutableAction, bundle_id: Option<&str>) {
        self.stop("operation denied").await;
        self.record(&action.summary, bundle_id, action.policy().trust_tier, ActivityOutcome::Denied, false, None);
    }

    async fn stop(&self, reason: &str) {
        let stopped = {
            let mut state = self.state.lock().unwrap();
            let running = state.phase != Phase::Finished;
            state.phase = Phase::Finished;
            running
        };
        if stopped {
            self.emit(DoEvent::Stopped { reason: reason.into() }).await;
        }
    }

    async fn mark_failed(&self, step_summary: &str, reason: &str) {
        self.set_phase(Phase::Finished);
        self.emit(DoEvent::Failed { step_summary: step_summary.into(), reason: reason.into() }).await;
    }

    async fn wait_for_step_boundary(&self) -> bool {
        loop {
            let paused = {
                let mut state = self.state.lock().unwrap();
                if !state.pause_requested {
                    return !state.cancel_requested;
                }
                if state.cancel_requested {
                    return false;
                }
                let running = state.phase == Phase::Running;
                if running {
                    state.phase = Phase::Paused;
                }
                running
            };
            if paused {
                self.emit(DoEvent::Paused).await;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn emit(&self, event: DoEvent) {
        if let Some(handler) = &self.on_event {
            handler(event).await;
        }
    }

    async fn emit_typed(&self, event: TypedDoEvent) {
        if let Some(handler) = &self.on_typed_event {
            handler(event).await;
        }
    }

    fn record(
        &self,
        summary: &str,
        bundle_id: Option<&str>,
        tier: TrustTier,
        outcome: ActivityOutcome,
        reversible: bool,
        verified: Option<bool>,
    ) -> bool {
        let entry = ActivityEntry { verified, ..ActivityEntry::new(summary, bundle_id, tier, outcome, reversible) };
        self.activity_log.lock().unwrap().record(entry)
    }
}

fn approved_typed_action(
    action: &ExecutableAction,
    plan: &ExecutionPlan,
    plan_approval_grant: Option<&ExecutionApprovalGrant>,
) -> Result<ApprovedExecutableAction, ExecutionApprovalError> {
    let grant = match action.approval_requirement {
        ApprovalScope::Action => ExecutionApprovalGrant::new(plan, GrantScope::Action(action.id.clone()))?,
        ApprovalScope::Plan => plan_approval_grant.cloned().ok_or(ExecutionApprovalError::GrantRequired)?,
        ApprovalScope::None => return Err(ExecutionApprovalError::GrantRequired),
    };
    ApprovedExecutableAction::new(plan, &action.id, grant)
}
