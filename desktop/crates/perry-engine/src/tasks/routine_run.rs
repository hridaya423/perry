//! `ForegroundTaskController+Routine`: replays a learned routine through a `DoSupervisor`.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use perry_core::action_policy::ApprovalScope;
use perry_core::date::Date;
use perry_core::task_id::TaskId;
use perry_core::trust_guard::WindowContext;
use perry_drivers::models::screen::{BackgroundTaskResource, ScreenTargetHint};
use perry_drivers::screen_worker::ScreenWorker;
use perry_guide::ax_models::{AXElement, AXSensitivity, element_with_stable_id};
use perry_guide::learned_routine::LearnedRoutine;
use perry_guide::routine_replay::{RoutineReplay, RoutineReplayError};
use perry_guide::workspace_run_journal::WorkspaceRunJournal;
use perry_overlay::state::BuddyState;
use perry_runtimes::CancellationToken;
use perry_runtimes::action_policy_table::{Capabilities, ExecutionPlanValidator, OperationKind, ResourceClaim};
use perry_runtimes::do_supervisor::{DoOutcome, DoSupervisor, EventHandler};
use perry_runtimes::errors::{ExecutablePlanError, RuntimeError};
use perry_runtimes::execution_plan::{
    ComputerCommand, ExecutableAction, ExecutionPlan, ExecutionScope, Operation, Selector,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::runtime_types::{DoEvent, TypedDoEvent, VerificationStatus};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::session::controller::{
    ExecutionLifecycle, ExecutionParts, ExecutionPhase, ExecutionSessionState, SessionState, StepRecord,
};
use crate::tasks::environment::EnvironmentProbe;
use crate::tasks::foreground::{ForegroundTaskController, TaskError, make_task_directory, workspace_resource};
use crate::tasks::run_control::RunTarget;
use crate::tasks::typed_router::{AskUser, TypedActionRouter};
use crate::tasks::verifier::CompositeActionVerifier;

pub enum RoutineOutcome {
    NotStarted,
    Finished { outcome: DoOutcome, headline: Option<String> },
}

#[derive(Default)]
pub(crate) struct RoutineRunTrace {
    last_started_step: Option<usize>,
    last_binding_error: Option<RoutineReplayError>,
}

pub(crate) enum RunMessage {
    Event(DoEvent),
    Typed(Box<TypedDoEvent>),
    Ask {
        prompt: String,
        choices: Vec<String>,
        cancel: CancellationToken,
        reply: oneshot::Sender<Result<(), RuntimeError>>,
    },
}

type Envelope = (RunMessage, Option<oneshot::Sender<()>>);

fn hop<E: Send + 'static>(sender: mpsc::UnboundedSender<Envelope>, wrap: fn(E) -> RunMessage) -> EventHandler<E> {
    Arc::new(move |event| {
        let (ack, done) = oneshot::channel();
        let _ = sender.send((wrap(event), Some(ack)));
        async move {
            let _ = done.await;
        }
        .boxed()
    })
}

fn routine_error(error: RoutineReplayError) -> TaskError {
    TaskError::Routine(error)
}

fn plan_error(error: ExecutablePlanError) -> TaskError {
    TaskError::Other(error.to_string())
}

impl ForegroundTaskController {
    pub(crate) async fn run_routine(
        &self,
        routine: &LearnedRoutine,
        parameters: &HashMap<String, String>,
        attempt_id: Uuid,
        worker: Arc<dyn ScreenWorker>,
    ) -> Result<RoutineOutcome, TaskError> {
        if !self.task_start_is_current(attempt_id) {
            return Ok(RoutineOutcome::NotStarted);
        }
        let services = self.services().clone();
        let workspace = make_task_directory(&(services.workspace_root)())?;
        worker
            .claim_resources(&BTreeSet::from([workspace_resource(&workspace)]))
            .await
            .map_err(|error| TaskError::Other(error.to_string()))?;
        let captured = services.probe.capture_screen_context(worker.clone(), None).await;
        if !self.task_start_is_current(attempt_id) {
            return Ok(RoutineOutcome::NotStarted);
        }
        if !EnvironmentProbe::capture_is_usable(&captured.context) {
            self.capture_failed("I couldn’t capture that window, so I stopped before replaying.");
            return Ok(RoutineOutcome::NotStarted);
        }
        let target_hint = ScreenTargetHint {
            bundle_id: Some(routine.bundle_id().to_owned()),
            process_id: None,
            window_id: None,
            window_title: None,
        };
        let observer = services.observe_routine.clone();
        let observe_worker = worker.clone();
        let observe = move || observer(observe_worker.clone(), target_hint.clone());
        let observation = observe().await.map_err(TaskError::Other)?;
        let parameters = parameters.iter().map(|(key, value)| (key.clone(), value.clone())).collect();
        let plan = RoutineReplay::plan(
            routine,
            &observation,
            TaskId::new(Uuid::new_v4().to_string().to_uppercase()),
            &parameters,
        )
        .map_err(routine_error)?;
        let title = observation.snapshot.window_title.clone();
        let target_window = WindowContext {
            app_bundle_id: routine.bundle_id().to_owned(),
            title: if title.is_empty() { "Routine target".into() } else { title },
        };
        let execution_plan =
            masking_sensitive_inputs(&plan, &observation.snapshot.elements).unwrap_or_else(|_| plan.clone());
        let workspace_url = FileUrl::from_native(&workspace, true);
        let sandbox_label = format!("learned routine “{}”", routine.name);
        let trace = Arc::new(Mutex::new(RoutineRunTrace::default()));
        let capabilities =
            Capabilities::new(OperationKind::ALL).with_workspace(workspace_url.clone()).with_integration_accounts(
                services.remote_integrations.as_ref().map(|remote| remote.executable_account_ids()).unwrap_or_default(),
            );
        ExecutionPlanValidator::validate(&plan, &capabilities).map_err(plan_error)?;
        if !self.task_start_is_current(attempt_id) {
            return Ok(RoutineOutcome::NotStarted);
        }
        worker
            .claim_resources(&typed_task_resources(&plan, &workspace))
            .await
            .map_err(|error| TaskError::Other(error.to_string()))?;
        if !self.task_start_is_current(attempt_id) {
            return Ok(RoutineOutcome::NotStarted);
        }
        let task_id = Uuid::parse_str(plan.task_id().raw_value()).unwrap_or_else(|_| Uuid::new_v4());
        let mut parts = ExecutionParts::new(
            task_id,
            routine.name.clone(),
            Date::now(),
            Some(target_window.app_bundle_id.clone()),
            workspace.clone(),
            ExecutionLifecycle::Starting,
        );
        parts.provider_route = Some(sandbox_label.clone());
        if !self.present_run_start(
            ExecutionSessionState::new(parts),
            attempt_id,
            &format!("Preparing {}…", routine.name),
        ) {
            return Ok(RoutineOutcome::NotStarted);
        }
        self.set_status(&format!("Getting ready with {sandbox_label}."));
        let confirmer = services.confirmer.clone().unwrap_or_else(|| (self.hooks().make_confirmer)());
        let typed_verifier = services
            .typed_verifier
            .clone()
            .unwrap_or_else(|| Arc::new(CompositeActionVerifier::new(&workspace, Some(worker.clone()))));
        let (sender, mut receiver) = mpsc::unbounded_channel::<Envelope>();
        let supervisor = Arc::new(
            DoSupervisor::new(confirmer)
                .with_activity_log(services.activity_log.clone())
                .with_typed_verifier(typed_verifier)
                .with_event_handler(hop(sender.clone(), RunMessage::Event))
                .with_typed_event_handler(hop(sender.clone(), |event| RunMessage::Typed(Box::new(event)))),
        );
        let journal =
            match (workspace_effects_plan(&execution_plan).map_err(plan_error)?, &services.workspace_coordinator) {
                (Some(effects), Some(coordinator)) => {
                    Some(Arc::new(WorkspaceRunJournal::new(effects, &workspace_url, coordinator.clone(), None)))
                }
                _ => None,
            };
        let ask_user: AskUser = match services.ask_user.clone() {
            Some(ask) => ask,
            None => {
                let sender = sender.clone();
                Arc::new(move |prompt, choices, cancel| {
                    let (reply, answer) = oneshot::channel();
                    let _ = sender.send((RunMessage::Ask { prompt, choices, cancel, reply }, None));
                    async move { answer.await.unwrap_or(Err(RuntimeError::Cancelled)) }.boxed()
                })
            }
        };
        let bind_routine = routine.clone();
        let bind_trace = trace.clone();
        let bind_observe = observe.clone();
        let router = TypedActionRouter {
            worker: Some(worker.clone()),
            workspace: Some(workspace.clone()),
            remote_integrations: services.remote_integrations.clone(),
            ask_user: Some(ask_user),
            run_coding_task: services.run_coding_task.clone(),
            journaled_transforms: journal.clone().map(|journal| {
                Arc::new(move |action: ExecutableAction, cancel: CancellationToken| {
                    let journal = journal.clone();
                    async move {
                        journal
                            .perform(&action, &cancel)
                            .await
                            .map_err(|error| RuntimeError::execution(error.to_string()))
                    }
                    .boxed()
                }) as crate::tasks::typed_router::JournaledTransforms
            }),
            bind_computer_command: Some(Arc::new(move |action: ExecutableAction| {
                let routine = bind_routine.clone();
                let trace = bind_trace.clone();
                let observe = bind_observe.clone();
                async move {
                    let observation = observe().await.map_err(RuntimeError::execution)?;
                    RoutineReplay::binding(&action, &routine, &observation).map_err(|error| {
                        trace.lock().unwrap().last_binding_error = Some(error.clone());
                        RuntimeError::execution(error.to_string())
                    })
                }
                .boxed()
            })),
        };
        drop(sender);
        let consumer = {
            let controller = self.clone();
            let trace = trace.clone();
            tokio::task::spawn_local(async move {
                while let Some((message, ack)) = receiver.recv().await {
                    match message {
                        RunMessage::Event(event) => controller.handle_do_event(event, task_id),
                        RunMessage::Typed(event) => controller.handle_typed_do_event(*event, task_id, &trace),
                        RunMessage::Ask { prompt, choices, cancel, reply } => {
                            let notch = controller.services().notch.clone();
                            tokio::task::spawn_local(async move {
                                let answered =
                                    crate::notch::task_question::ask_choice(&notch, &prompt, &choices, &cancel).await;
                                let _ = reply.send(answered.map_err(|_| RuntimeError::Cancelled));
                            });
                        }
                    }
                    if let Some(ack) = ack {
                        let _ = ack.send(());
                    }
                }
            })
        };
        if let Some(control) = self.active_run() {
            control.attach(RunTarget::Supervisor(supervisor.clone()));
        }
        let run_supervisor = supervisor.clone();
        let context = captured.context.clone();
        let run = services
            .supervisor_runtime
            .spawn(async move { run_supervisor.run(&execution_plan, &context, Some(&target_window), &router).await });
        let outcome = run.await.unwrap_or_else(|_| DoOutcome::blocked("the run ended unexpectedly"));
        drop(supervisor);
        consumer.abort();
        if let Some(journal) = journal {
            journal.settle();
        }
        let headline = headline(&outcome, routine, &trace.lock().unwrap());
        Ok(RoutineOutcome::Finished { outcome, headline })
    }

    pub(crate) fn handle_do_event(&self, event: DoEvent, task_id: Uuid) {
        let execution = match self.session_state() {
            SessionState::Executing(execution) if execution.task_id == task_id && !execution.is_finalized() => {
                execution
            }
            _ => return,
        };
        match event {
            DoEvent::Planned { steps } => {
                if let Some(control) = self.active_run() {
                    control.apply_intents();
                }
                self.transition(|session| session.set_planned_step_count(steps as i64));
            }
            DoEvent::Started => {
                if !self.transition(|session| session.set_execution_phase(ExecutionPhase::Running)) {
                    return;
                }
                if self.active_run().is_some_and(|control| control.pause_intent())
                    && self.transition(|session| session.set_execution_phase(ExecutionPhase::Paused))
                {
                    self.set_status("Paused before the next step.");
                    return;
                }
                self.set_status("Working…");
            }
            DoEvent::Paused => {
                if self.transition(|session| session.set_execution_phase(ExecutionPhase::Paused)) {
                    self.set_status("Paused before the next step.");
                }
            }
            DoEvent::Resumed => {
                self.transition(|session| session.set_execution_phase(ExecutionPhase::Running));
            }
            DoEvent::Steered(instruction) => {
                if matches!(execution.lifecycle(), ExecutionLifecycle::Running | ExecutionLifecycle::Paused) {
                    self.set_status(&format!("Steering: {instruction}"));
                }
            }
            DoEvent::ConfirmationRequested(request) => {
                if self.transition(|session| {
                    session.await_approval(request.id, request.action_summary.clone(), request.tier)
                }) {
                    self.overlay().buddy_state = BuddyState::AwaitingApproval;
                    self.set_status("Waiting for your OK.");
                }
            }
            DoEvent::ConfirmationAccepted(approval_id) => {
                if self.transition(|session| session.accept_approval(approval_id)) {
                    self.overlay().buddy_state = BuddyState::Acting;
                    self.set_status("Continuing the approved task.");
                }
            }
            DoEvent::Completed { .. } => {
                self.transition(|session| session.set_execution_phase(ExecutionPhase::Verifying));
            }
            DoEvent::Stopped { reason } => {
                if self.transition(|session| session.set_execution_phase(ExecutionPhase::Stopping)) {
                    self.set_status(&reason);
                }
            }
            DoEvent::Failed { step_summary, .. } => {
                if self.transition(|session| session.set_execution_phase(ExecutionPhase::Stopping)) {
                    self.set_status(&format!("I stopped at {step_summary}."));
                }
            }
        }
    }

    pub(crate) fn handle_typed_do_event(&self, event: TypedDoEvent, task_id: Uuid, trace: &Mutex<RoutineRunTrace>) {
        match self.session_state() {
            SessionState::Executing(execution) if execution.task_id == task_id && !execution.is_finalized() => {}
            _ => return,
        }
        match event {
            TypedDoEvent::ActionStarted { index, action, tier } => {
                trace.lock().unwrap().last_started_step = RoutineReplay::step_index(&action);
                let record = StepRecord {
                    tier,
                    reversible: action.policy().reversible,
                    index: index as i64,
                    finished: true,
                    ..StepRecord::default()
                };
                if !self
                    .transition(|session| session.record_execution_step(action.id.raw_value(), &action.summary, record))
                {
                    return;
                }
                self.overlay().agent_task_bubble_text = Some(action.summary.clone());
                self.set_status(&action.summary);
            }
            TypedDoEvent::Verification { action, status } => {
                let step_id = action.id.raw_value().to_owned();
                match status {
                    VerificationStatus::Verified { evidence } => {
                        self.transition(|session| session.record_verification(&step_id, true, None, Some(&evidence)));
                    }
                    VerificationStatus::Unverified { reason } => {
                        let warning = format!("{}: {reason}", action.summary);
                        self.transition(|session| session.record_verification(&step_id, false, Some(&warning), None));
                    }
                    VerificationStatus::NotRequired => {
                        self.transition(|session| session.record_verification_note(&step_id, "No read-back required"));
                    }
                }
            }
        }
    }
}

fn headline(outcome: &DoOutcome, routine: &LearnedRoutine, trace: &RoutineRunTrace) -> Option<String> {
    match outcome {
        DoOutcome::Completed { .. } => crate::routines::copy::success(routine.verified_runs),
        DoOutcome::Failed { reason, .. } => Some(crate::routines::copy::stopped(
            routine,
            trace.last_binding_error.as_ref().and_then(crate::routines::copy::step).or(trace.last_started_step),
            trace.last_binding_error.as_ref(),
            reason,
        )),
        DoOutcome::Blocked { .. } => None,
    }
}

fn typed_task_resources(plan: &ExecutionPlan, workspace: &std::path::Path) -> BTreeSet<BackgroundTaskResource> {
    let mut resources = BTreeSet::from([workspace_resource(workspace)]);
    for action in plan.actions() {
        for claim in action.policy().claims {
            resources.insert(match claim {
                ResourceClaim::Application { bundle_id } => BackgroundTaskResource::Application(bundle_id),
                ResourceClaim::Integration { account_id } => BackgroundTaskResource::Integration(account_id),
                ResourceClaim::Workspace(url) => BackgroundTaskResource::Workspace(url.standardized_path()),
            });
        }
    }
    resources
}

/// `ExecutionPlan.workspaceEffectsPlan()`: the plan's file transforms, each approved on its own.
pub fn workspace_effects_plan(plan: &ExecutionPlan) -> Result<Option<ExecutionPlan>, ExecutablePlanError> {
    let transforms: Vec<&ExecutableAction> =
        plan.actions().iter().filter(|action| matches!(action.operation, Operation::Transform { .. })).collect();
    if transforms.is_empty() {
        return Ok(None);
    }
    let actions = transforms
        .into_iter()
        .map(|action| {
            ExecutableAction::create(
                action.id.clone(),
                action.summary.clone(),
                action.timeout,
                ApprovalScope::Action,
                action.idempotency.clone(),
                action.operation.clone(),
                action.postcondition.clone(),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    ExecutionPlan::new(plan.task_id().clone(), plan.goal(), actions, [ExecutionScope::WorkspaceWrite]).map(Some)
}

fn primary_selector(command: &ComputerCommand) -> Option<&Selector> {
    match command {
        ComputerCommand::Click(selector)
        | ComputerCommand::RightClick(selector)
        | ComputerCommand::DoubleClick(selector)
        | ComputerCommand::TypeText { target: selector, .. }
        | ComputerCommand::Drag { from: selector, .. } => Some(selector),
        ComputerCommand::Scroll { target, .. }
        | ComputerCommand::PressKey { target, .. }
        | ComputerCommand::Hotkey { target, .. } => target.as_ref(),
    }
}

/// `ExecutionPlan.maskingSensitiveInputs(in:)`: an action aimed at a secure field, or typing into a
/// field that may be secure, is summarized as "Enter sensitive input".
pub fn masking_sensitive_inputs(
    plan: &ExecutionPlan,
    elements: &[AXElement],
) -> Result<ExecutionPlan, ExecutablePlanError> {
    let sensitive: BTreeSet<String> = plan
        .actions()
        .iter()
        .filter_map(|action| {
            let Operation::Computer { command, .. } = &action.operation else { return None };
            let Some(Selector::AccessibilityId(identifier)) = primary_selector(command) else { return None };
            let element = element_with_stable_id(elements, identifier)?;
            let types_text = matches!(command, ComputerCommand::TypeText { .. });
            (element.sensitivity == AXSensitivity::Secure
                || (types_text && element.sensitivity != AXSensitivity::Ordinary))
                .then(|| action.id.raw_value().to_owned())
        })
        .collect();
    if sensitive.is_empty() {
        return Ok(plan.clone());
    }
    let actions = plan
        .actions()
        .iter()
        .map(|action| {
            if !sensitive.contains(action.id.raw_value()) {
                return Ok(action.clone());
            }
            ExecutableAction::create(
                action.id.clone(),
                "Enter sensitive input".into(),
                action.timeout,
                action.approval_requirement,
                action.idempotency.clone(),
                action.operation.clone(),
                action.postcondition.clone(),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    ExecutionPlan::create(
        plan.schema_version(),
        plan.plan_id(),
        plan.task_id().clone(),
        plan.goal().to_owned(),
        actions,
        plan.requested_scopes().clone(),
    )
}
