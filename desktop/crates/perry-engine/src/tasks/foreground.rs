//! `ForegroundTaskController`: one task at a time in front of the person, with its activity strip,
//! Pause, Resume, Take over, Steer, Stop and Retry, and its report.

use std::cell::{Ref, RefCell, RefMut};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, LocalBoxFuture, Shared};
use perry_brain::model_types::{ModelContentPart, ToolCall};
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_contract::card::{NotchCard, NotchPriority};
use perry_core::TrustTier;
use perry_core::activity_log::ActivityLog;
use perry_core::date::Date;
use perry_core::trust_guard::WindowContext;
use perry_drivers::models::screen::{BackgroundTaskResource, ScreenTargetHint, ScreenWorkerScope};
use perry_drivers::screen_worker::ScreenWorker;
use perry_guide::guide_plan::GuideObservation;
use perry_guide::routine_replay::RoutineReplayError;
use perry_guide::task_coordinator::TaskCoordinator;
use perry_overlay::state::BuddyState;
use perry_runtimes::do_supervisor::{ConfirmationRequest, Confirmer, DoOutcome};
use perry_runtimes::runtime_types::TypedActionVerifier;
use perry_runtimes::{BoxFuture as RuntimeBoxFuture, CancellationToken};
use uuid::Uuid;

use crate::agent::coordinator::{AgentCoordinator, RunKind, do_outcome};
use crate::agent::worker_lease::{ForegroundWorkerLease, ScreenWorkers};
use crate::integrations::writes::RemoteIntegrationActionRuntime;
use crate::notch::presentation::{NotchPresentation, Present};
use crate::session::controller::{
    ExecutionLifecycle, ExecutionParts, ExecutionPhase, ExecutionSessionState, ReportOutcome, SessionController,
    SessionFailure, SessionState, StepRecord,
};
use crate::tasks::activity::AgentActivityStripState;
use crate::tasks::environment::EnvironmentProbe;
use crate::tasks::finalizer::{ExecutionFinalizationIssue, ExecutionFinalizer};
use crate::tasks::run_control::{RunControl, RunTarget};
use crate::tasks::typed_router::{AskUser, RunCodingTask};

/// The calls a foreground task makes into the rest of the app (`ForegroundTaskController.Hooks`
/// plus the `VoiceController` and `SoundPlayer` calls the Swift controller makes directly).
#[derive(Clone)]
pub struct Hooks {
    pub set_status: Rc<dyn Fn(&str)>,
    pub set_transcript_preview: Rc<dyn Fn(&str)>,
    pub is_erasure_in_progress: Rc<dyn Fn() -> bool>,
    pub request_onboarding: Rc<dyn Fn()>,
    pub hide_panel: Rc<dyn Fn()>,
    pub dismiss_intent_card: Rc<dyn Fn()>,
    pub stop_spatial_monitoring: Rc<dyn Fn()>,
    pub stop_guide_observation: Rc<dyn Fn()>,
    pub make_confirmer: Rc<dyn Fn() -> Arc<dyn Confirmer>>,
    pub routine_verified: Rc<dyn Fn(Uuid)>,
    pub gui_task_completed: Rc<dyn Fn()>,
    pub speak: Rc<dyn Fn(&str)>,
    pub deliver_answer: Rc<dyn Fn(&str)>,
    pub deliver_voice_reply: Rc<dyn Fn(&str)>,
    pub retire_overlay: Rc<dyn Fn() -> bool>,
    pub refresh_wake_word_listener: Rc<dyn Fn()>,
    pub play_send_cue: Rc<dyn Fn()>,
    pub present_failure: Rc<dyn Fn(&str)>,
}

/// `InteractiveConfirmer(controller: nil)`: with no surface to ask on, nothing is approved.
pub struct DenyingConfirmer;

impl Confirmer for DenyingConfirmer {
    fn request_confirmation<'a>(
        &'a self,
        _request: &'a ConfirmationRequest,
        _cancel: CancellationToken,
    ) -> RuntimeBoxFuture<'a, bool> {
        Box::pin(async { false })
    }
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            set_status: Rc::new(|_| {}),
            set_transcript_preview: Rc::new(|_| {}),
            is_erasure_in_progress: Rc::new(|| false),
            request_onboarding: Rc::new(|| {}),
            hide_panel: Rc::new(|| {}),
            dismiss_intent_card: Rc::new(|| {}),
            stop_spatial_monitoring: Rc::new(|| {}),
            stop_guide_observation: Rc::new(|| {}),
            make_confirmer: Rc::new(|| Arc::new(DenyingConfirmer)),
            routine_verified: Rc::new(|_| {}),
            gui_task_completed: Rc::new(|| {}),
            speak: Rc::new(|_| {}),
            deliver_answer: Rc::new(|_| {}),
            deliver_voice_reply: Rc::new(|_| {}),
            retire_overlay: Rc::new(|| true),
            refresh_wake_word_listener: Rc::new(|| {}),
            play_send_cue: Rc::new(|| {}),
            present_failure: Rc::new(|_| {}),
        }
    }
}

pub type FinalizationBarrier = Rc<dyn Fn() -> LocalBoxFuture<'static, ()>>;
/// `ScreenGuideTreeReader(worker:targetStore:).observe()` for the routine's app.
pub type RoutineObserver = Arc<
    dyn Fn(Arc<dyn ScreenWorker>, ScreenTargetHint) -> BoxFuture<'static, Result<GuideObservation, String>>
        + Send
        + Sync,
>;

/// What the controller is built from. The overrides are the Swift initializer's test seams.
#[derive(Clone)]
pub struct ForegroundServices {
    pub session: Rc<RefCell<SessionController>>,
    pub workers: Arc<dyn ScreenWorkers>,
    pub probe: Rc<EnvironmentProbe>,
    pub remote_integrations: Option<RemoteIntegrationActionRuntime>,
    pub activity_log: Arc<Mutex<ActivityLog>>,
    pub finalizer: ExecutionFinalizer,
    pub overlay: Rc<crate::overlay_cell::SharedOverlay>,
    pub notch: NotchPresentation,
    pub workspace_coordinator: Option<Arc<TaskCoordinator>>,
    pub worker_lease: Arc<ForegroundWorkerLease>,
    /// `WorkspaceScope.root`, read as each task starts: each task gets a fresh directory under it.
    pub workspace_root: WorkspaceRoot,
    pub observe_routine: RoutineObserver,
    pub run_coding_task: Option<RunCodingTask>,
    /// Where typed runs execute, as the Swift `DoSupervisor` actor runs off the main actor.
    pub supervisor_runtime: tokio::runtime::Handle,
    pub finalization_barrier: Option<FinalizationBarrier>,
    pub confirmer: Option<Arc<dyn Confirmer>>,
    pub ask_user: Option<AskUser>,
    pub typed_verifier: Option<Arc<dyn TypedActionVerifier>>,
}

/// Why a task stopped before it reported.
#[derive(Debug, Clone, PartialEq)]
pub enum TaskError {
    Cancelled,
    Routine(RoutineReplayError),
    Other(String),
}

impl std::fmt::Display for TaskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Routine(error) => write!(f, "{error}"),
            Self::Other(message) => f.write_str(message),
        }
    }
}

struct StartTask {
    id: Uuid,
    token: CancellationToken,
    done: Shared<LocalBoxFuture<'static, ()>>,
}

#[derive(Default)]
struct State {
    active_run: Option<Rc<RunControl>>,
    handoff_to_human: bool,
    handoff_goal: Option<String>,
    start_task: Option<StartTask>,
    activity_generation: Uuid,
    observed_task_id: Option<Uuid>,
}

pub(crate) struct Inner {
    pub(crate) services: ForegroundServices,
    pub(crate) hooks: Hooks,
    agent_coordinator: RefCell<AgentCoordinator>,
    state: RefCell<State>,
    activity: Rc<RefCell<AgentActivityStripState>>,
    activity_strip_id: Uuid,
}

/// Main actor only. Clones share one controller.
#[derive(Clone)]
pub struct ForegroundTaskController {
    pub(crate) inner: Rc<Inner>,
}

/// Whether a failed tool result is the tool host's refusal from before the tool ran: a Stop or
/// a denial at its approval card, or a call it would not run at all.
fn refused_before_running(name: &str, first_line: &str) -> bool {
    use perry_brain::tools::tool_host::ToolHostError;
    first_line == ToolHostError::Cancelled.to_string()
        || first_line == ToolHostError::ApprovalDenied { name: name.to_owned() }.to_string()
        || first_line == ToolHostError::UnknownTool(name.to_owned()).to_string()
        || first_line.starts_with(&format!("{name} is not allowed on "))
        || first_line.starts_with(&format!("{name}: invalid arguments — "))
        || (first_line.starts_with(&format!("{name} needs ")) && first_line.ends_with(" confirmation"))
}

fn is_sentence(text: &str) -> bool {
    text.ends_with(['.', '!', '?'])
}

/// What a failed action tells the person: a sentence the tool wrote for them stands alone,
/// anything else is named by its step.
pub fn action_failure(name: &str, summary: &str, first_line: Option<&str>) -> String {
    let Some(first) = first_line else { return format!("{summary} failed") };
    match first.strip_prefix(&format!("{name} failed: ")) {
        Some(sentence) if is_sentence(sentence) => sentence.to_owned(),
        _ => format!("{summary} failed: {first}"),
    }
}

/// `WorkspaceScope.root`, read when it is needed so a newly chosen work folder applies to the next task.
pub type WorkspaceRoot = Arc<dyn Fn() -> PathBuf + Send + Sync>;

pub(crate) fn make_task_directory(root: &std::path::Path) -> Result<PathBuf, TaskError> {
    let directory = root.join(Uuid::new_v4().to_string().to_uppercase());
    std::fs::create_dir_all(&directory).map_err(|error| TaskError::Other(error.to_string()))?;
    Ok(directory)
}

pub(crate) fn workspace_resource(path: &std::path::Path) -> BackgroundTaskResource {
    BackgroundTaskResource::Workspace(path.to_string_lossy().into_owned())
}

impl ForegroundTaskController {
    pub fn new(services: ForegroundServices, hooks: Hooks, agent_coordinator: AgentCoordinator) -> Self {
        Self {
            inner: Rc::new(Inner {
                services,
                hooks,
                agent_coordinator: RefCell::new(agent_coordinator),
                state: RefCell::new(State { activity_generation: Uuid::new_v4(), ..State::default() }),
                activity: Rc::new(RefCell::new(AgentActivityStripState::new())),
                activity_strip_id: Uuid::new_v4(),
            }),
        }
    }

    pub(crate) fn session(&self) -> RefMut<'_, SessionController> {
        self.inner.services.session.borrow_mut()
    }

    pub(crate) fn session_state(&self) -> SessionState {
        self.inner.services.session.borrow().state().clone()
    }

    pub(crate) fn transition(
        &self,
        operation: impl FnOnce(&mut SessionController) -> crate::session::controller::TransitionResult,
    ) -> bool {
        self.session().transition(operation)
    }

    pub(crate) fn hooks(&self) -> &Hooks {
        &self.inner.hooks
    }

    pub(crate) fn services(&self) -> &ForegroundServices {
        &self.inner.services
    }

    pub fn agent_coordinator(&self) -> AgentCoordinator {
        self.inner.agent_coordinator.borrow().clone()
    }

    pub fn set_agent_coordinator(&self, coordinator: AgentCoordinator) {
        *self.inner.agent_coordinator.borrow_mut() = coordinator;
    }

    pub fn activity(&self) -> Ref<'_, AgentActivityStripState> {
        self.inner.activity.borrow()
    }

    pub fn activity_strip_id(&self) -> Uuid {
        self.inner.activity_strip_id
    }

    pub fn supervisor_active(&self) -> bool {
        self.inner.state.borrow().active_run.is_some()
    }

    pub fn start_is_in_flight(&self) -> bool {
        self.inner.state.borrow().start_task.is_some()
    }

    pub(crate) fn active_run(&self) -> Option<Rc<RunControl>> {
        self.inner.state.borrow().active_run.clone()
    }

    pub(crate) fn set_active_run(&self, run: Option<Rc<RunControl>>) {
        self.inner.state.borrow_mut().active_run = run;
    }

    fn start_token(&self) -> Option<CancellationToken> {
        self.inner.state.borrow().start_task.as_ref().map(|task| task.token.clone())
    }

    /// `Task.isCancelled` for the start task this code runs in.
    pub(crate) fn start_cancelled(&self) -> bool {
        self.start_token().is_some_and(|token| token.is_cancelled())
    }

    pub(crate) fn set_status(&self, status: &str) {
        (self.inner.hooks.set_status)(status);
    }

    pub(crate) fn capture_failed(&self, message: &str) {
        self.set_status(message);
        self.speak(message);
        (self.inner.hooks.present_failure)(message);
    }

    pub(crate) fn speak(&self, text: &str) {
        (self.inner.hooks.speak)(text);
    }

    pub(crate) fn overlay(&self) -> crate::overlay_cell::OverlayGuard<'_> {
        self.inner.services.overlay.borrow_mut()
    }

    pub fn handle_session_state(&self, state: &SessionState) {
        {
            let mut inner = self.inner.state.borrow_mut();
            match state {
                SessionState::Executing(execution) => {
                    if inner.observed_task_id != Some(execution.task_id) {
                        inner.activity_generation = Uuid::new_v4();
                        inner.observed_task_id = Some(execution.task_id);
                    }
                }
                SessionState::Invoking(_) => inner.activity_generation = Uuid::new_v4(),
                _ => inner.observed_task_id = None,
            }
        }
        self.inner.activity.borrow_mut().apply(state);
    }

    pub fn cancel_invocation_if_current(&self, attempt_id: Uuid) {
        let mut session = self.session();
        if session.is_invoking(attempt_id) {
            let _ = session.cancel_invocation(attempt_id);
        }
    }

    pub fn task_start_is_current(&self, attempt_id: Uuid) -> bool {
        !self.start_cancelled() && self.inner.services.session.borrow().is_invoking(attempt_id)
    }

    pub fn start(&self, goal: &str, thread_id: Option<Uuid>, target_hint: Option<ScreenTargetHint>) {
        let Some(attempt_id) = self.admit_start() else { return };
        self.start_goal(goal.to_owned(), attempt_id, thread_id, target_hint);
    }

    pub fn start_routine(
        &self,
        routine: perry_guide::learned_routine::LearnedRoutine,
        parameters: HashMap<String, String>,
    ) {
        let Some(attempt_id) = self.admit_start() else { return };
        self.spawn(attempt_id, move |controller| {
            async move {
                let failure_routine = routine.clone();
                let run_routine = routine.clone();
                let body = controller.clone();
                let _ = controller
                    .perform(
                        attempt_id,
                        move |error| {
                            perry_platform::log::warning(
                                "ai.perry.routines",
                                "run",
                                &format!("routine “{}” failed: {error}", failure_routine.name),
                            );
                            match error {
                                TaskError::Routine(replay) => match crate::routines::copy::step(replay) {
                                    Some(step) => crate::routines::copy::stopped(
                                        &failure_routine,
                                        Some(step),
                                        Some(replay),
                                        &replay.to_string(),
                                    ),
                                    None => "I couldn’t run the routine. Try again.".into(),
                                },
                                _ => "I couldn’t run the routine. Try again.".into(),
                            }
                        },
                        move |worker| {
                            async move {
                                match body.run_routine(&run_routine, &parameters, attempt_id, worker).await? {
                                    crate::tasks::routine_run::RoutineOutcome::NotStarted => Ok(None),
                                    crate::tasks::routine_run::RoutineOutcome::Finished { outcome, headline } => {
                                        if outcome.is_completed() {
                                            (body.inner.hooks.routine_verified)(run_routine.id);
                                        }
                                        Ok(Some(body.finalize_task(outcome, headline).await))
                                    }
                                }
                            }
                            .boxed_local()
                        },
                    )
                    .await;
            }
            .boxed_local()
        });
    }

    fn start_goal(
        &self,
        goal: String,
        attempt_id: Uuid,
        thread_id: Option<Uuid>,
        target_hint: Option<ScreenTargetHint>,
    ) {
        self.spawn(attempt_id, move |controller| {
            async move {
                let body = controller.clone();
                let _ = controller
                    .perform(
                        attempt_id,
                        |_| "I couldn’t finish the task. Try again.".into(),
                        move |worker| {
                            async move {
                                body.run_foreground_operation(&goal, attempt_id, worker, thread_id, target_hint).await
                            }
                            .boxed_local()
                        },
                    )
                    .await;
            }
            .boxed_local()
        });
    }

    fn admit_start(&self) -> Option<Uuid> {
        if (self.inner.hooks.is_erasure_in_progress)() {
            self.speak("I’m finishing a data erase before starting anything new.");
            return None;
        }
        if self.supervisor_active() || self.start_is_in_flight() {
            self.speak("I’m already working on a task. Stop or pause that one first.");
            return None;
        }
        let attempt_id = self.inner.services.session.borrow().current_or_fresh_attempt_id();
        if !self.session().begin_invoking_if_needed(attempt_id) {
            self.speak("Finish or stop the current session first.");
            self.set_status("Finish or stop the current session first.");
            return None;
        }
        Some(attempt_id)
    }

    fn spawn(
        &self,
        attempt_id: Uuid,
        body: impl FnOnce(ForegroundTaskController) -> LocalBoxFuture<'static, ()> + 'static,
    ) {
        let token = CancellationToken::new();
        let controller = self.clone();
        let id = Uuid::new_v4();
        let handle = tokio::task::spawn_local(async move {
            body(controller.clone()).await;
            controller.cancel_invocation_if_current(attempt_id);
            let mut state = controller.inner.state.borrow_mut();
            if state.start_task.as_ref().is_some_and(|task| task.id == id) {
                state.start_task = None;
            }
        });
        let done = async move {
            let _ = handle.await;
        }
        .boxed_local()
        .shared();
        self.inner.state.borrow_mut().start_task = Some(StartTask { id, token, done });
    }

    async fn perform(
        &self,
        attempt_id: Uuid,
        failure_message: impl Fn(&TaskError) -> String,
        operation: impl FnOnce(Arc<dyn ScreenWorker>) -> LocalBoxFuture<'static, Result<Option<DoOutcome>, TaskError>>,
    ) -> Option<DoOutcome> {
        if self.supervisor_active() {
            if !self.task_start_is_current(attempt_id) {
                return None;
            }
            self.speak("I’m already working on a task. Stop or pause that one first.");
            return None;
        }
        if !self.preflight(attempt_id).await {
            return None;
        }
        let workers = self.inner.services.workers.clone();
        let result = match workers.acquire(ScreenWorkerScope::Foreground, BTreeSet::new()).await {
            Ok(worker) => {
                let result = operation(worker.clone()).await;
                self.set_active_run(None);
                workers.release(worker).await;
                result
            }
            Err(error) => Err(TaskError::Other(error.to_string())),
        };
        match result {
            Ok(outcome) => outcome,
            Err(error) => {
                if error == TaskError::Cancelled || !self.task_start_is_current(attempt_id) {
                    return None;
                }
                let message = failure_message(&error);
                self.set_status(&message);
                self.speak(&message);
                None
            }
        }
    }

    async fn preflight(&self, attempt_id: Uuid) -> bool {
        if !self.task_start_is_current(attempt_id) {
            return false;
        }
        let permissions = self.inner.services.probe.permission_snapshot().await;
        if !self.task_start_is_current(attempt_id) {
            return false;
        }
        if !permissions.required_permissions_granted() {
            self.set_status("Accessibility and Screen Recording are required for a grounded task.");
            self.speak("I need Accessibility and Screen Recording permission before I can safely take that on.");
            (self.inner.hooks.request_onboarding)();
            return false;
        }
        let health = self.inner.services.probe.screen_health().await;
        if !self.task_start_is_current(attempt_id) {
            return false;
        }
        if !health.ready {
            self.set_status(&health.summary);
            self.speak(&health.summary);
            return false;
        }
        true
    }

    pub fn present_run_start(&self, execution: ExecutionSessionState, attempt_id: Uuid, bubble: &str) -> bool {
        let goal = execution.goal.clone();
        let started = {
            let mut session = self.session();
            session.begin_invoking_if_needed(attempt_id)
                && session.transition(|session| session.start_execution(execution, attempt_id))
        };
        if !started {
            return false;
        }
        (self.inner.hooks.set_transcript_preview)(&goal);
        (self.inner.hooks.stop_spatial_monitoring)();
        (self.inner.hooks.stop_guide_observation)();
        (self.inner.hooks.hide_panel)();
        (self.inner.hooks.play_send_cue)();
        {
            let mut overlay = self.overlay();
            overlay.buddy_state = BuddyState::Acting;
            overlay.agent_task_bubble_text = Some(bubble.to_owned());
        }
        self.inner.activity.borrow_mut().slice.is_expanded = false;
        self.set_active_run(Some(Rc::new(RunControl::default())));
        self.show_activity_strip();
        true
    }

    async fn run_foreground_operation(
        &self,
        goal: &str,
        attempt_id: Uuid,
        worker: Arc<dyn ScreenWorker>,
        thread_id: Option<Uuid>,
        target_hint: Option<ScreenTargetHint>,
    ) -> Result<Option<DoOutcome>, TaskError> {
        if !self.task_start_is_current(attempt_id) {
            return Ok(None);
        }
        let workspace = make_task_directory(&(self.inner.services.workspace_root)())?;
        worker
            .claim_resources(&BTreeSet::from([workspace_resource(&workspace)]))
            .await
            .map_err(|error| TaskError::Other(error.to_string()))?;
        let captured = self.inner.services.probe.resolve_task_window(worker.clone(), target_hint.clone()).await;
        if !self.task_start_is_current(attempt_id) {
            return Ok(None);
        }
        if !EnvironmentProbe::capture_is_usable(&captured.context) {
            self.capture_failed("I couldn’t capture that window, so I stopped before planning.");
            return Ok(None);
        }
        let target_window = match &captured.target {
            Some(target) => Some(WindowContext {
                app_bundle_id: target.bundle_id.clone(),
                title: if target.title.is_empty() { "Frontmost window".into() } else { target.title.clone() },
            }),
            None => self.inner.services.probe.target_window(&captured.context),
        };
        let target = captured.target.as_ref().map(|target| target.hint()).or(target_hint);
        Ok(self.execute_agent_run(goal, attempt_id, target_window, target, thread_id, worker, workspace).await)
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_agent_run(
        &self,
        goal: &str,
        attempt_id: Uuid,
        target_window: Option<WindowContext>,
        target: Option<ScreenTargetHint>,
        conversation_id: Option<Uuid>,
        worker: Arc<dyn ScreenWorker>,
        workspace: PathBuf,
    ) -> Option<DoOutcome> {
        let coordinator = self.agent_coordinator();
        let task_id = Uuid::new_v4();
        let mut parts = ExecutionParts::new(
            task_id,
            goal,
            Date::now(),
            target_window.map(|window| window.app_bundle_id),
            workspace,
            ExecutionLifecycle::Starting,
        );
        parts.provider_route = Some("agent-loop".into());
        if !self.present_run_start(ExecutionSessionState::new(parts), attempt_id, &format!("Working on {goal}…"))
            || !self.transition(|session| session.set_execution_phase(ExecutionPhase::Running))
        {
            return None;
        }
        self.set_status("Working…");

        let thread_id = conversation_id.unwrap_or_else(Uuid::new_v4);
        let run_id = Uuid::new_v4();
        let lease = self.inner.services.worker_lease.clone();
        lease.set(Some(worker), run_id);
        let events = coordinator.run(thread_id, goal, RunKind::DoTask, run_id, target, None);
        if let Some(control) = self.active_run() {
            control.attach(RunTarget::Agent { coordinator: coordinator.clone(), thread_id });
        }

        let mut answer = String::new();
        let mut step_index = 0i64;
        let mut action_calls: HashMap<String, (String, String, TrustTier, i64)> = HashMap::new();
        let mut actions_done = 0usize;
        let mut last_action_failure: Option<String> = None;
        let mut used_gui = false;
        let result = events
            .to_end(|event| {
                if !self.execution_is_current(task_id) || self.start_cancelled() {
                    coordinator.stop(thread_id);
                    return;
                }
                match event {
                    AgentLoopEvent::TextDelta(delta) => {
                        answer += delta;
                        (self.inner.hooks.set_transcript_preview)(&answer);
                    }
                    AgentLoopEvent::ToolCallStarted(call) => {
                        used_gui = used_gui || Self::is_gui_tool(&call.name);
                        let summary = Self::tool_step_summary(call);
                        self.overlay().agent_task_bubble_text = Some(summary.clone());
                        self.set_status(&summary);
                        if coordinator.tool_is_read_only(&call.name) {
                            return;
                        }
                        let tier = coordinator.tool_tier(&call.name).unwrap_or(TrustTier::Yellow);
                        action_calls.insert(call.id.clone(), (call.name.clone(), summary, tier, step_index));
                        step_index += 1;
                    }
                    AgentLoopEvent::ToolCallFinished(result) => {
                        let first = result.content.iter().find_map(|part| match part {
                            ModelContentPart::Text(text) => {
                                Some(text.split(['\n', '\r']).next().unwrap_or("").to_owned())
                            }
                            _ => None,
                        });
                        if !action_calls.contains_key(&result.call_id)
                            && let Some(first) = &first
                        {
                            self.set_status(first);
                        }
                        if let Some((name, summary, tier, index)) = action_calls.get(&result.call_id).cloned() {
                            let failure = result.is_error.then(|| action_failure(&name, &summary, first.as_deref()));
                            self.set_status(failure.as_deref().or(first.as_deref()).unwrap_or_default());
                            if result.is_error
                                && first.as_deref().is_some_and(|first| refused_before_running(&name, first))
                            {
                                last_action_failure = failure;
                                return;
                            }
                            let record =
                                StepRecord { tier, reversible: false, index, finished: true, ..StepRecord::default() };
                            self.transition(|session| session.record_execution_step(&result.call_id, &summary, record));
                            if result.is_error {
                                last_action_failure = failure;
                            } else {
                                actions_done += 1;
                                last_action_failure = None;
                            }
                        }
                    }
                    AgentLoopEvent::Note(note) => self.set_status(note),
                    AgentLoopEvent::Draw(command) => {
                        crate::agent::tools::draw::apply_command(&mut self.overlay(), command);
                    }
                    AgentLoopEvent::Finished(_) => {}
                }
            })
            .await;
        let outcome = self
            .finish_agent_run(
                &coordinator,
                thread_id,
                task_id,
                result.finish,
                actions_done,
                last_action_failure,
                &answer,
                used_gui,
            )
            .await;
        self.set_active_run(None);
        lease.set(None, run_id);
        Some(outcome)
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_agent_run(
        &self,
        coordinator: &AgentCoordinator,
        thread_id: Uuid,
        task_id: Uuid,
        finish: AgentFinish,
        actions_done: usize,
        last_action_failure: Option<String>,
        answer: &str,
        used_gui: bool,
    ) -> DoOutcome {
        let cancelled = self.start_cancelled();
        let finish = if cancelled { AgentFinish::Interrupted } else { finish };
        if cancelled {
            coordinator.stop(thread_id);
        }
        if !self.execution_is_current(task_id) {
            return DoOutcome::blocked("the execution session changed");
        }
        let headline = (finish == AgentFinish::Completed)
            .then(|| Self::do_headline(actions_done, last_action_failure.as_deref(), answer))
            .flatten();
        let outcome = self.finalize_task(do_outcome(&finish, actions_done), headline).await;
        if used_gui && outcome.is_completed() {
            (self.inner.hooks.gui_task_completed)();
        }
        outcome
    }

    pub fn execution_is_current(&self, task_id: Uuid) -> bool {
        match self.inner.services.session.borrow().state() {
            SessionState::Executing(current) => current.task_id == task_id && !current.is_finalized(),
            _ => false,
        }
    }

    pub fn is_gui_tool(name: &str) -> bool {
        name.starts_with("ui.")
    }

    fn tool_step_summary(call: &ToolCall) -> String {
        let object = call.arguments.as_object();
        let label = ["label", "path", "bundleID", "elementID"]
            .iter()
            .find_map(|key| object.and_then(|object| object.get(*key)).and_then(|value| value.as_str()));
        match label {
            Some(label) => format!("{} {label}", call.name),
            None => call.name.clone(),
        }
    }

    pub fn do_headline(actions_done: usize, last_action_failure: Option<&str>, answer: &str) -> Option<String> {
        if let Some(failure) = last_action_failure {
            return Some(if is_sentence(failure) {
                failure.to_owned()
            } else {
                format!("I finished, but my last action failed: {failure}.")
            });
        }
        if actions_done != 0 {
            return None;
        }
        let reply = perry_core::text::trim(answer);
        Some(if reply.is_empty() { "I didn’t change anything.".into() } else { reply.chars().take(240).collect() })
    }

    pub fn show_activity_strip(&self) {
        let reveal = self.inner.activity.borrow().slice.is_expanded;
        let mut present = Present::new(self.inner.activity_strip_id, NotchPriority::Activity, NotchCard::ActivityStrip);
        present.reveal = reveal;
        self.inner.services.notch.present(present);
    }

    pub fn pause(&self) {
        let Some(run) = self.active_run() else { return };
        let SessionState::Executing(execution) = self.session_state() else { return };
        let starting = *execution.lifecycle() == ExecutionLifecycle::Starting;
        if !starting && !self.transition(|session| session.set_execution_phase(ExecutionPhase::Paused)) {
            return;
        }
        self.set_status("Pausing before the next step.");
        self.handle_run_event(run.pause(), execution.task_id);
    }

    pub fn resume(&self) {
        if self.inner.state.borrow().handoff_to_human {
            self.continue_from_human();
            return;
        }
        let Some(run) = self.active_run() else { return };
        let SessionState::Executing(execution) = self.session_state() else { return };
        let starting = *execution.lifecycle() == ExecutionLifecycle::Starting;
        if !starting && !self.transition(|session| session.set_execution_phase(ExecutionPhase::Running)) {
            return;
        }
        self.set_status("Resuming the task.");
        self.handle_run_event(run.resume(), execution.task_id);
    }

    fn handle_run_event(&self, event: Option<perry_runtimes::runtime_types::DoEvent>, task_id: Uuid) {
        if let Some(event) = event {
            self.handle_do_event(event, task_id);
        }
    }

    pub fn take_over(&self) {
        let Some(run) = self.active_run() else { return };
        if self.inner.state.borrow().handoff_to_human {
            return;
        }
        if !self.transition(|session| session.set_execution_phase(ExecutionPhase::Paused)) {
            return;
        }
        if let SessionState::Executing(execution) = self.session_state() {
            self.inner.state.borrow_mut().handoff_goal = Some(execution.goal);
        }
        self.inner.state.borrow_mut().handoff_to_human = true;
        self.inner.activity.borrow_mut().slice.handed_to_human = true;
        self.set_status("You’re in control. Do the step yourself, then choose Resume.");
        self.speak("You’re in control. Choose Resume when you’re done.");
        if let SessionState::Executing(execution) = self.session_state() {
            self.handle_run_event(run.pause(), execution.task_id);
        }
    }

    fn continue_from_human(&self) {
        let (goal, run) = {
            let state = self.inner.state.borrow();
            match (state.handoff_to_human, state.handoff_goal.clone(), state.active_run.clone()) {
                (true, Some(goal), Some(run)) => (goal, run),
                _ => return,
            }
        };
        {
            let mut state = self.inner.state.borrow_mut();
            state.handoff_to_human = false;
            state.handoff_goal = None;
        }
        self.inner.activity.borrow_mut().slice.handed_to_human = false;
        if run.continues_in_place() {
            if !self.transition(|session| session.set_execution_phase(ExecutionPhase::Running)) {
                return;
            }
            self.set_status("Continuing. I’ll check what you did.");
            let _ = run.resume();
            run.steer(
                "The user took over and did the current step themselves. Verify the result on screen, then continue the goal.",
            );
            return;
        }
        self.set_status("Planning the rest from the current screen.");
        let controller = self.clone();
        if let SessionState::Executing(execution) = self.session_state() {
            self.handle_run_event(run.stop(), execution.task_id);
        }
        tokio::task::spawn_local(async move {
            for _ in 0..100 {
                if !controller.supervisor_active() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if controller.supervisor_active() {
                controller.set_status("I’m still stopping the paused task. Try Resume again in a moment.");
                return;
            }
            controller.start(&goal, None, None);
        });
    }

    pub fn cancel(&self) {
        let Some(run) = self.active_run() else { return };
        if self.session().request_stop() != crate::session::controller::DismissalDirective::StopExecution {
            return;
        }
        self.set_status("Stopping safely…");
        (self.inner.hooks.dismiss_intent_card)();
        self.stop_run(&run);
    }

    /// The Stop half of `AppController.dismiss`: stops the run, if one is showing.
    pub fn cancel_active_supervisor(&self) {
        if let Some(run) = self.active_run() {
            self.stop_run(&run);
        }
    }

    fn stop_run(&self, run: &RunControl) {
        let event = run.stop();
        if let SessionState::Executing(execution) = self.session_state() {
            self.handle_run_event(event, execution.task_id);
        }
    }

    pub fn steer(&self, instruction: &str) {
        if self.inner.state.borrow().handoff_to_human {
            return;
        }
        let trimmed = perry_core::text::trim(instruction).to_owned();
        if trimmed.is_empty() {
            return;
        }
        let SessionState::Executing(execution) = self.session_state() else { return };
        if !matches!(execution.lifecycle(), ExecutionLifecycle::Running | ExecutionLifecycle::Paused) {
            return;
        }
        let Some(run) = self.active_run() else { return };
        run.steer(&trimmed);
        if run.continues_in_place() {
            self.set_status(&format!("Steering: {trimmed}"));
            return;
        }
        if !self.transition(|session| session.set_execution_phase(ExecutionPhase::Paused)) {
            return;
        }
        {
            let mut state = self.inner.state.borrow_mut();
            state.handoff_goal = Some(format!("{} — user steered: {trimmed}", execution.goal));
            state.handoff_to_human = true;
        }
        self.set_status("Replanning with your instruction…");
        self.handle_run_event(run.pause(), execution.task_id);
        self.continue_from_human();
    }

    pub fn retry(&self) {
        if self.supervisor_active() || self.start_is_in_flight() {
            self.speak("I’m still working on the current task.");
            return;
        }
        if !matches!(self.session_state(), SessionState::Failed(_)) {
            self.speak("There isn’t a finished task to retry yet.");
            return;
        }
        let attempt_id = Uuid::new_v4();
        let goal = match self.session().retry(Date::now(), attempt_id) {
            Ok(goal) => goal,
            Err(_) => return,
        };
        self.inner.state.borrow_mut().activity_generation = Uuid::new_v4();
        self.start_goal(goal, attempt_id, None, None);
    }

    pub fn cancel_start_task(&self) {
        if let Some(task) = self.inner.state.borrow_mut().start_task.take() {
            task.token.cancel();
        }
    }

    pub async fn join_start_task(&self) {
        let done = self.inner.state.borrow().start_task.as_ref().map(|task| task.done.clone());
        if let Some(done) = done {
            done.await;
        }
    }

    pub async fn finalize_task(&self, reported: DoOutcome, headline: Option<String>) -> DoOutcome {
        if !matches!(self.session_state(), SessionState::Executing(_)) {
            return reported;
        }
        let Ok((execution, outcome)) = self.session().begin_finalization(reported) else {
            return DoOutcome::Failed {
                step_summary: "finalization".into(),
                reason: "the session no longer accepts finalization".into(),
            };
        };
        let task_id = execution.task_id;
        if let Some(barrier) = self.inner.services.finalization_barrier.clone() {
            barrier().await;
        }
        let Ok((committed, finalization_outcome)) = self.session().commit_finalization(task_id, outcome.clone()) else {
            return outcome;
        };
        let finalization = self
            .inner
            .services
            .finalizer
            .finalize(&committed, &finalization_outcome, Date::now(), headline.as_deref())
            .await;
        match self.session_state() {
            SessionState::Executing(current)
                if current.task_id == task_id && current.finalization_outcome() == Some(&finalization_outcome) => {}
            _ => return finalization_outcome,
        }
        let completion = &finalization.completion;
        let history_saved = finalization.history_saved();
        let completed = completion.outcome() == perry_core::transcript_store::TranscriptOutcome::Completed;
        let failed = completion.outcome() == perry_core::transcript_store::TranscriptOutcome::Failed;
        let saved_only_failed = completed && !history_saved;
        let summary = if finalization.issues.contains(&ExecutionFinalizationIssue::TranscriptPersistence) {
            if saved_only_failed {
                "Done, but I couldn’t save it to History.".to_owned()
            } else {
                format!("{} I couldn’t save this task to History.", completion.summary())
            }
        } else if finalization.issues.contains(&ExecutionFinalizationIssue::MemoryPersistence) {
            format!("{} I couldn’t update my notes.", completion.summary())
        } else {
            completion.summary().to_owned()
        };
        {
            let mut overlay = self.overlay();
            overlay.agent_task_bubble_text = Some(summary.clone());
            overlay.buddy_state = if failed || !history_saved { BuddyState::Blocked } else { BuddyState::Success };
        }
        self.set_status(&summary);
        if failed || !history_saved {
            let failure = SessionFailure {
                task_id: Some(task_id),
                goal: (!saved_only_failed).then(|| execution.goal.clone()),
                message: summary.clone(),
            };
            self.transition(|session| session.fail(failure));
        } else {
            let report =
                if finalization_outcome.is_completed() { ReportOutcome::Completed } else { ReportOutcome::Stopped };
            self.transition(|session| session.report(summary.clone(), report));
        }
        if completed && finalization.issues.is_empty() {
            (self.inner.hooks.deliver_answer)(&summary);
        } else {
            (self.inner.hooks.deliver_voice_reply)(&summary);
        }
        {
            let mut state = self.inner.state.borrow_mut();
            state.active_run = None;
            state.handoff_to_human = false;
            state.handoff_goal = None;
        }
        self.inner.activity.borrow_mut().slice.handed_to_human = false;
        (self.inner.hooks.refresh_wake_word_listener)();
        let generation = self.inner.state.borrow().activity_generation;
        self.schedule_activity_retirement(task_id, generation, Duration::from_secs(8));
        finalization_outcome
    }

    pub fn activity_generation(&self) -> Uuid {
        self.inner.state.borrow().activity_generation
    }

    pub fn schedule_activity_retirement(&self, task_id: Uuid, generation: Uuid, delay: Duration) {
        let controller = self.clone();
        tokio::task::spawn_local(async move {
            tokio::time::sleep(delay).await;
            if controller.inner.state.borrow().activity_generation != generation {
                return;
            }
            match controller.session_state() {
                SessionState::Reporting(report) if report.task_id == task_id => {}
                SessionState::Failed(failure) if failure.task_id == Some(task_id) => {}
                _ => return,
            }
            controller.inner.activity.borrow_mut().slice.is_expanded = false;
            controller.inner.services.notch.remove(controller.inner.activity_strip_id);
            if controller.transition(|session| session.complete_dismissal()) {
                while controller.activity_generation() == generation
                    && controller.session_state() == SessionState::Idle
                    && !(controller.inner.hooks.retire_overlay)()
                {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        });
    }

    /// `debugInvokeActivityStop`: the strip's Stop, only while the strip is shown.
    pub fn invoke_activity_stop(&self) {
        if self.inner.services.notch.contains(self.inner.activity_strip_id) {
            self.cancel();
        }
    }

    /// `debugRun(goal:)`: runs a goal in place, without the start task.
    pub async fn debug_run(&self, goal: &str) -> Option<DoOutcome> {
        let attempt_id = self.inner.services.session.borrow().current_or_fresh_attempt_id();
        if !self.session().begin_invoking_if_needed(attempt_id) {
            return None;
        }
        let workers = self.inner.services.workers.clone();
        let outcome = match workers.acquire(ScreenWorkerScope::Foreground, BTreeSet::new()).await {
            Ok(worker) => {
                let outcome = self.run_foreground_operation(goal, attempt_id, worker.clone(), None, None).await;
                workers.release(worker).await;
                outcome.ok().flatten()
            }
            Err(_) => None,
        };
        self.cancel_invocation_if_current(attempt_id);
        outcome
    }
}
