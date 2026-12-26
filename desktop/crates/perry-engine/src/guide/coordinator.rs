//! `GuideSessionCoordinator` (with `+FullPath`): shows the person where to click, one step at a
//! time or the whole path at once, and advances when they act.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use futures::future::LocalBoxFuture;
use perry_brain::thread_store::PerryThread;
use perry_brain::tools::agent_loop::AgentFinish;
use perry_contract::card::{NotchCard, NotchPriority};
use perry_contract::state::guide_controls::GuideControlsSlice;
use perry_contract::ui::Cue;
use perry_core::date::Date;
use perry_core::transcript_store::TranscriptOutcome;
use perry_drivers::models::screen::{ScreenCapturedWindow, ScreenDriverError, ScreenTargetHint, ScreenWorkerScope};
use perry_drivers::screen_worker::ScreenWorker;
use perry_guide::ax_models::{AXElementFrame, Point as AxPoint};
use perry_guide::guide_engine::{AdvanceResult, GuideEngine};
use perry_guide::guide_plan::{
    AXGuidePlanner, GuideContext, GuideObservation, GuidePlanner, GuidePlannerError, GuideStep, GuideTargetValidator,
};
use perry_guide::guide_support::{EverythingViewBuilder, EverythingViewPlan, Marker};
use perry_guide::memory_store::MemoryStore;
use perry_overlay::state::BuddyState;
use perry_platform::geometry::Point;
use perry_platform::input::InputMonitor;
use perry_platform::workspace::Workspace;
use perry_runtimes::CancellationToken;
use uuid::Uuid;

use crate::agent::coordinator::{AgentCoordinator, failure_reason};
use crate::agent::worker_lease::ScreenWorkers;
use crate::guide::click_advance::ClickAdvanceObserver;
use crate::guide::controls::GuideControlsState;
use crate::guide::finalizer::GuideFinalizer;
use crate::guide::ports::{GuideHandoff, GuideOutput, GuideSpeechIdentity};
use crate::guide::tree_reader::ScreenGuideTreeReader;
use crate::guide::voice_commands::{Command, GuideVoiceCommands};
use crate::guide::worker_session::{GuideFinalizationRequest, GuideWorkerSession, Slot, Transcripts};
use crate::notch::presentation::{NotchPresentation, Present};
use crate::session::controller::{GuideSessionState, PlannedGuideStep, ReportOutcome, SessionController, SessionState};
use crate::voice::dictation::DictationAudio;

pub const STOPPED_BEFORE_FINISH: &str = "Guide stopped before it finished.";
pub const EXPLANATION_ENDED: &str = "I finished explaining. I didn’t check that the task is done.";
pub const COULD_NOT_READ_AGAIN: &str = "I couldn’t read that window again. Try again.";

pub type FullGuideCaptureLoader = Rc<
    dyn Fn(Arc<dyn ScreenWorker>, ScreenTargetHint) -> LocalBoxFuture<'static, Result<ScreenCapturedWindow, String>>,
>;
pub type FullGuideContinuationBarrier = Rc<dyn Fn(Uuid) -> LocalBoxFuture<'static, ()>>;
pub type GuidePlannerProvider = Rc<dyn Fn(&GuideSessionState) -> Option<Arc<dyn GuidePlanner>>>;

pub fn still_waiting_status(has_postcondition: bool) -> &'static str {
    if has_postcondition {
        "I can’t see that done yet. Finish it and I’ll check again, or choose Skip this step."
    } else {
        "I can’t see that step done yet. Finish it, then choose Done."
    }
}

pub struct GuideServices {
    pub session: Rc<RefCell<SessionController>>,
    pub workers: Arc<dyn ScreenWorkers>,
    pub transcripts: Transcripts,
    pub memory: Arc<MemoryStore>,
    pub output: GuideOutput,
    pub notch: NotchPresentation,
    pub workspace: Arc<dyn Workspace>,
    pub input: Arc<dyn InputMonitor>,
    pub voice_audio: Option<DictationAudio>,
    pub voice_permitted: Rc<dyn Fn() -> bool>,
    pub full_guide_capture_loader: Option<FullGuideCaptureLoader>,
    pub full_guide_continuation_barrier: Option<FullGuideContinuationBarrier>,
    pub guide_planner_provider: Option<GuidePlannerProvider>,
    pub execution_owner: Option<AgentCoordinator>,
    /// Called after every change to the `guide_controls` slice.
    pub controls_changed: Rc<dyn Fn(&GuideControlsSlice)>,
}

#[derive(Clone)]
struct EverythingGuideSession {
    id: Uuid,
    view_plan: EverythingViewPlan,
    steps: Vec<GuideStep>,
    observation: GuideObservation,
    context: GuideContext,
    goal: String,
}

struct Inner {
    services: GuideServices,
    finalizer: GuideFinalizer,
    controls: RefCell<GuideControlsState>,
    step_position: Cell<i64>,
    active_step_id: Cell<Option<Uuid>>,
    everything: RefCell<Option<EverythingGuideSession>>,
    scopes: RefCell<HashMap<Uuid, Rc<GuideWorkerSession>>>,
    current_scope_id: Cell<Option<Uuid>>,
    last_speech_identity: RefCell<Option<GuideSpeechIdentity>>,
    controls_id: Uuid,
    admission_open: Cell<bool>,
    click_observer: RefCell<Option<ClickAdvanceObserver>>,
    voice_commands: RefCell<Option<GuideVoiceCommands>>,
}

/// Main actor only. Clones share one coordinator.
#[derive(Clone)]
pub struct GuideSessionCoordinator {
    inner: Rc<Inner>,
}

fn hypot(a: f64, b: f64) -> f64 {
    (a * a + b * b).sqrt()
}

impl GuideSessionCoordinator {
    pub fn new(services: GuideServices) -> Self {
        let finalizer = GuideFinalizer::new(services.transcripts.clone(), services.memory.clone());
        let this = Self {
            inner: Rc::new(Inner {
                services,
                finalizer,
                controls: RefCell::new(GuideControlsState::default()),
                step_position: Cell::new(0),
                active_step_id: Cell::new(None),
                everything: RefCell::new(None),
                scopes: RefCell::new(HashMap::new()),
                current_scope_id: Cell::new(None),
                last_speech_identity: RefCell::new(None),
                controls_id: Uuid::new_v4(),
                admission_open: Cell::new(true),
                click_observer: RefCell::new(None),
                voice_commands: RefCell::new(None),
            }),
        };
        let weak = Rc::downgrade(&this.inner);
        let click_weak = weak.clone();
        *this.inner.click_observer.borrow_mut() = Some(ClickAdvanceObserver::new(
            this.inner.services.input.clone(),
            Rc::new(move |point| {
                if let Some(inner) = click_weak.upgrade() {
                    Self { inner }.handle_session_click(point);
                }
            }),
        ));
        let command_weak = weak.clone();
        let speaking = this.inner.services.output.is_speaking.clone();
        *this.inner.voice_commands.borrow_mut() = Some(GuideVoiceCommands::new(
            this.inner.services.voice_audio.clone(),
            this.inner.services.voice_permitted.clone(),
            Rc::new(move |command| {
                if let Some(inner) = command_weak.upgrade() {
                    Self { inner }.handle_voice_command(command);
                }
            }),
            speaking,
        ));
        this
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.inner)
    }

    fn upgrade(weak: &Weak<Inner>) -> Option<Self> {
        weak.upgrade().map(|inner| Self { inner })
    }

    fn out(&self) -> &GuideOutput {
        &self.inner.services.output
    }

    fn set_status(&self, status: &str) {
        (self.out().set_status)(status);
    }

    fn session_state(&self) -> SessionState {
        self.inner.services.session.borrow().state().clone()
    }

    fn transition(
        &self,
        operation: impl FnOnce(&mut SessionController) -> crate::session::controller::TransitionResult,
    ) -> bool {
        self.inner.services.session.borrow_mut().transition(operation)
    }

    fn request_dismissal(&self) {
        self.inner.services.session.borrow_mut().request_dismissal();
    }

    fn controls_changed(&self) {
        let slice = self.inner.controls.borrow().slice();
        (self.inner.services.controls_changed)(&slice);
    }

    fn edit_controls(&self, edit: impl FnOnce(&mut GuideControlsState)) {
        edit(&mut self.inner.controls.borrow_mut());
        self.controls_changed();
    }

    pub fn controls(&self) -> GuideControlsSlice {
        self.inner.controls.borrow().slice()
    }

    pub fn controls_id(&self) -> Uuid {
        self.inner.controls_id
    }

    pub fn current_scope(&self) -> Option<Rc<GuideWorkerSession>> {
        let id = self.inner.current_scope_id.get()?;
        self.inner.scopes.borrow().get(&id).cloned()
    }

    pub fn scope_count(&self) -> usize {
        self.inner.scopes.borrow().len()
    }

    pub fn last_speech_identity(&self) -> Option<GuideSpeechIdentity> {
        self.inner.last_speech_identity.borrow().clone()
    }

    pub fn active_guide_id(&self) -> Option<Uuid> {
        match self.session_state() {
            SessionState::Guiding(guide) => Some(guide.id),
            _ => None,
        }
    }

    pub fn guide_is_current(&self, id: Uuid) -> bool {
        self.active_guide_id() == Some(id)
            && self.inner.current_scope_id.get() == Some(id)
            && self.inner.scopes.borrow().contains_key(&id)
    }

    fn make_guide_planner(&self, guide: &GuideSessionState) -> Arc<dyn GuidePlanner> {
        self.inner
            .services
            .guide_planner_provider
            .as_ref()
            .and_then(|provider| provider(guide))
            .unwrap_or_else(|| Arc::new(AXGuidePlanner))
    }

    fn click_observer_start(&self) {
        if let Some(observer) = &*self.inner.click_observer.borrow() {
            observer.start();
        }
    }

    pub fn stop_click_observation(&self) {
        if let Some(observer) = &*self.inner.click_observer.borrow() {
            observer.stop();
        }
    }

    fn voice_commands(&self) -> Option<GuideVoiceCommands> {
        self.inner.voice_commands.borrow().clone()
    }

    /// Starts a guide. The returned future resolves to how its conversation turn ended.
    pub fn start_guiding(
        &self,
        goal: &str,
        thread_id: Uuid,
        target_hint: Option<ScreenTargetHint>,
        full: bool,
        waiting_input: Option<Uuid>,
    ) -> Option<LocalBoxFuture<'static, AgentFinish>> {
        if !self.inner.admission_open.get() {
            return None;
        }
        let attempt_id = self.inner.services.session.borrow().current_or_fresh_attempt_id();
        if !self.inner.services.session.borrow_mut().begin_invoking_if_needed(attempt_id) {
            self.set_status("Finish or stop what I’m doing first.");
            return None;
        }
        let scope = self.start_guide_session(goal, full, thread_id, target_hint, attempt_id, waiting_input)?;
        let task = scope.scope_task.borrow().clone()?;
        Some(
            async move {
                task.await;
                scope.saved_outcome.borrow().clone().unwrap_or(AgentFinish::Interrupted)
            }
            .boxed_local(),
        )
    }

    pub fn show_everything(&self, goal: &str, thread_id: Uuid, target_hint: Option<ScreenTargetHint>) {
        self.start_guiding(goal, thread_id, target_hint, true, None);
    }

    pub fn dismiss_if_active(&self) -> bool {
        let SessionState::Guiding(guide) = self.session_state() else { return false };
        let scope = self.current_scope();
        self.teardown(scope.as_deref());
        if let Some(scope) = &scope
            && scope.id == guide.id
        {
            scope.request_finalization(GuideFinalizationRequest::new(
                &guide,
                TranscriptOutcome::Stopped,
                "Guide stopped before it finished.",
            ));
            if !scope.worker_body_active.get() {
                self.inner.finalizer.schedule(scope);
            }
        }
        if let Some(scope) = &scope {
            scope.abort();
        }
        self.request_dismissal();
        (self.out().stop_spatial_input)();
        (self.out().set_buddy_state)(BuddyState::Idle);
        self.set_status("Ready when you are.");
        (self.out().clear_presentation)();
        true
    }

    pub fn prepare_for_termination(&self) {
        self.inner.admission_open.set(false);
        self.teardown(self.current_scope().as_deref());
        for scope in self.inner.scopes.borrow().values() {
            scope.abort();
        }
    }

    pub async fn join_after_worker_shutdown(&self) {
        let scopes: Vec<_> = self.inner.scopes.borrow().values().cloned().collect();
        wait_for_scope_completion(&scopes).await;
        for scope in scopes.iter().filter(|scope| scope.is_finished.get()) {
            let task = scope.scope_task.borrow().clone();
            if let Some(task) = task {
                task.await;
            }
        }
        for scope in scopes.iter().filter(|scope| !scope.is_finished.get()) {
            scope.suppress_finalization();
            scope.abort();
        }
        self.inner.scopes.borrow_mut().clear();
        self.inner.current_scope_id.set(None);
    }

    pub async fn stop_for_erasure(&self) {
        self.inner.admission_open.set(false);
        self.teardown(self.current_scope().as_deref());
        self.inner.current_scope_id.set(None);
        self.inner.finalizer.suppress_in_flight();
        let scopes: Vec<_> = self.inner.scopes.borrow().values().cloned().collect();
        for scope in &scopes {
            scope.suppress_finalization();
            scope.abort();
        }
        for scope in &scopes {
            let task = scope.scope_task.borrow().clone();
            if let Some(task) = task {
                task.await;
            }
        }
        self.inner.finalizer.settle(&scopes).await;
        self.inner.scopes.borrow_mut().clear();
        *self.inner.last_speech_identity.borrow_mut() = None;
        self.inner.admission_open.set(true);
    }

    pub fn advance_guide(&self) {
        self.perform(|| {}, |engine| async move { engine.user_acted().await }.boxed_local());
    }

    pub fn answer_guide_input(&self, index: usize) {
        let Some(answer) = self.inner.controls.borrow().pending_choices.get(index).cloned() else { return };
        let this = self.clone();
        self.perform(
            move || {
                this.edit_controls(|controls| {
                    controls.pending_prompt = None;
                    controls.pending_choices.clear();
                })
            },
            move |engine| async move { engine.resume_with_answer(&answer).await }.boxed_local(),
        );
    }

    pub fn take_over_guide(&self) {
        let Some(scope) = self.current_scope() else { return };
        let SessionState::Guiding(guide) = self.session_state() else { return };
        if scope.takeover_requested.get() || self.inner.services.execution_owner.is_none() {
            return;
        }
        scope.takeover_requested.set(true);
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let Some(this) = Self::upgrade(&weak) else {
                scope.takeover_requested.set(false);
                return;
            };
            let Some(target) = scope.target_store.current().filter(|_| this.guide_is_current(guide.id)) else {
                scope.takeover_requested.set(false);
                return;
            };
            let handoff = GuideHandoff { thread_id: guide.thread_id, goal: guide.goal.clone(), target };
            let attempt_id = Uuid::new_v4();
            if !this.dismiss_if_active()
                || !this.inner.services.session.borrow_mut().begin_invoking_if_needed(attempt_id)
            {
                return;
            }
            this.set_status("Saving the guide before continuing…");
            let task = scope.scope_task.borrow().clone();
            if let Some(task) = task {
                task.await;
            }
            if !this.inner.admission_open.get() || !this.inner.services.session.borrow().is_invoking(attempt_id) {
                return;
            }
            let saved = scope.saved_outcome.borrow().clone();
            if saved != Some(AgentFinish::Interrupted) {
                let _ = this.inner.services.session.borrow_mut().cancel_invocation(attempt_id);
                let message = saved
                    .as_ref()
                    .and_then(failure_reason)
                    .unwrap_or_else(|| "I couldn’t save the guide. Review it before continuing.".into());
                this.set_status(&message);
                return;
            }
            (this.out().request_take_over)(handoff);
        });
    }

    pub fn show_guide_controls(&self) {
        if let Some(commands) = self.voice_commands() {
            commands.start_if_permitted();
        }
        (self.out().set_buddy_state)(BuddyState::Guiding);
        let notch = &self.inner.services.notch;
        if notch.contains(self.inner.controls_id) {
            return;
        }
        let weak = self.weak();
        notch.present(Present::new(self.inner.controls_id, NotchPriority::Guide, NotchCard::GuideControls).on_dismiss(
            move || {
                if let Some(this) = Self::upgrade(&weak) {
                    this.dismiss_if_active();
                }
            },
        ));
    }

    pub fn speak(&self, text: &str, guide_id: Uuid, step_id: Option<Uuid>) {
        let Some(scope) = self.current_scope() else { return };
        let identity = GuideSpeechIdentity { guide_id, scope_id: scope.id, step_id, text: text.to_owned() };
        *self.inner.last_speech_identity.borrow_mut() = Some(identity.clone());
        (self.out().speak)(text, &identity);
    }

    fn planning_context(&self, app_bundle_id: Option<&str>) -> GuideContext {
        GuideContext {
            spatial_region_description: (self.out().spatial_region_description)(),
            memory_context: self.inner.services.memory.prompt_context(app_bundle_id, None, 12),
            ..GuideContext::default()
        }
    }

    fn schedule(
        &self,
        slot: Slot,
        delay: Duration,
        body: impl FnOnce(Self, Uuid, CancellationToken) -> LocalBoxFuture<'static, ()> + 'static,
    ) {
        let (Some(guide_id), Some(scope)) = (self.active_guide_id(), self.current_scope()) else { return };
        let weak = self.weak();
        scope.start(slot, move |cancel| async move {
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                () = cancel.cancelled() => return,
            }
            let Some(this) = Self::upgrade(&weak).filter(|this| this.active_guide_id() == Some(guide_id)) else {
                return;
            };
            body(this, guide_id, cancel).await;
        });
    }

    pub fn present(&self, step: &GuideStep) {
        let Some(scope) = self.current_scope() else { return };
        let Some(engine) = scope.engine() else { return };
        self.inner.active_step_id.set(Some(step.id));
        self.set_status(&step.instruction);
        let position = self.inner.step_position.get();
        self.edit_controls(|controls| {
            controls.marker_captions.clear();
            controls.pending_prompt = None;
            controls.pending_choices.clear();
            controls.step_position = position;
            controls.target_label = None;
            controls.has_postcondition = step.postcondition.is_some();
        });
        self.show_guide_controls();
        let actionable = !step.target.is_verbal();
        self.transition(|session| session.record_guide_step(step.id, step.instruction.clone(), actionable));
        let guide_id = scope.id;
        let step_id = step.id;
        let weak = self.weak();
        scope.start(Slot::Presentation, move |_| async move {
            let Some(presentation) =
                engine.current_presentation().filter(|presentation| presentation.step.id == step_id)
            else {
                return;
            };
            let Some(this) = Self::upgrade(&weak).filter(|this| this.active_guide_id() == Some(guide_id)) else {
                return;
            };
            (this.out().present)(&presentation);
            let label = presentation
                .target
                .as_ref()
                .and_then(|target| target.label.clone().or_else(|| Some(target.role.raw_value().to_owned())));
            let can_go_back = engine.can_go_back();
            this.edit_controls(|controls| {
                controls.target_label = label;
                controls.can_go_back = can_go_back;
            });
        });
    }

    pub fn finish_guide(&self, guide_id: Uuid, outcome: TranscriptOutcome, summary: Option<&str>) {
        if !self.guide_is_current(guide_id) {
            return;
        }
        let SessionState::Guiding(guide) = self.session_state() else { return };
        let scope = self.current_scope();
        self.teardown(scope.as_deref());
        let complete = outcome == TranscriptOutcome::Completed;
        let final_summary = summary.unwrap_or("I checked that it worked.").to_owned();
        if let Some(scope) = &scope
            && scope.worker_body_active.get()
        {
            scope.request_finalization(GuideFinalizationRequest::new(&guide, outcome, &final_summary));
        }
        self.set_status(if complete { "Guide complete." } else { &final_summary });
        (self.out().play)(if complete { Cue::Done } else { Cue::Fail });
        (self.out().set_buddy_state)(if complete {
            BuddyState::Success
        } else if outcome == TranscriptOutcome::Stopped {
            BuddyState::Idle
        } else {
            BuddyState::Blocked
        });
        let report = if complete { ReportOutcome::Completed } else { ReportOutcome::Stopped };
        if !self.transition(|session| session.finish_guide(final_summary.clone(), report)) {
            return;
        }
        if let Some(scope) = &scope {
            scope.finish();
        }
        self.request_dismissal();
        (self.out().clear_presentation)();
        self.speak(if complete { "That’s the whole flow." } else { &final_summary }, guide.id, None);
    }

    fn teardown(&self, scope: Option<&GuideWorkerSession>) {
        if let Some(scope) = scope {
            scope.close_and_cancel();
        }
        self.stop_click_observation();
        self.inner.active_step_id.set(None);
        *self.inner.everything.borrow_mut() = None;
        self.hide_guide_controls();
    }

    fn hide_guide_controls(&self) {
        if let Some(commands) = self.voice_commands() {
            commands.stop();
        }
        self.inner.services.notch.remove(self.inner.controls_id);
        self.edit_controls(GuideControlsState::reset);
        self.inner.step_position.set(0);
    }

    fn perform(
        &self,
        on_start: impl FnOnce(),
        operation: impl FnOnce(Arc<GuideEngine>) -> LocalBoxFuture<'static, AdvanceResult> + 'static,
    ) {
        let (Some(guide_id), Some(scope)) = (self.active_guide_id(), self.current_scope()) else { return };
        let Some(engine) = scope.engine() else { return };
        let weak = self.weak();
        let started = scope.start_action(move |cancel| async move {
            let result = operation(engine).await;
            if cancel.is_cancelled() {
                return;
            }
            let Some(this) = Self::upgrade(&weak).filter(|this| this.guide_is_current(guide_id)) else { return };
            this.handle_guide_result(result, guide_id);
        });
        if started {
            on_start();
        }
    }

    pub fn skip_guide_step(&self) {
        self.perform(|| {}, |engine| async move { engine.skip().await }.boxed_local());
    }

    pub fn go_back_guide_step(&self) {
        self.perform(|| {}, |engine| async move { engine.back().await }.boxed_local());
    }

    pub fn repoint_guide_step(&self) {
        let (Some(guide_id), Some(scope)) = (self.active_guide_id(), self.current_scope()) else { return };
        let Some(engine) = scope.engine() else { return };
        let weak = self.weak();
        scope.start_action(move |cancel| async move {
            let refreshed = engine.refresh_presentation(true).await;
            if cancel.is_cancelled() {
                return;
            }
            let Some(this) = Self::upgrade(&weak).filter(|this| this.guide_is_current(guide_id)) else { return };
            match refreshed {
                Ok(Some(presentation)) => {
                    (this.out().present)(&presentation);
                    this.set_status("Found it again.");
                }
                Ok(None) => {}
                Err(_) => this.finish_guide(guide_id, TranscriptOutcome::Failed, Some(COULD_NOT_READ_AGAIN)),
            }
        });
    }

    pub fn handle_voice_command(&self, command: Command) {
        match command {
            Command::Next => self.advance_guide(),
            Command::Back => self.go_back_guide_step(),
            Command::Skip => self.skip_guide_step(),
            Command::Stop => {
                self.dismiss_if_active();
            }
            Command::DoIt => self.take_over_guide(),
        }
    }

    /// A left click anywhere; `point` is in screen coordinates, top-left origin.
    pub fn handle_session_click(&self, point: Point) {
        if self.active_guide_id().is_none() {
            return;
        }
        let notch = &self.inner.services.notch;
        let controls_frame = notch.contains(self.inner.controls_id).then(|| notch.frame());
        let mut frames: Vec<_> = controls_frame.into_iter().collect();
        frames.extend((self.out().interactive_frames)());
        if frames.iter().any(|frame| frame.contains(point)) || self.select_marker_at(point) {
            return;
        }
        let ax = AxPoint { x: point.x, y: point.y };
        self.perform(|| {}, move |engine| async move { engine.accept_click(ax).await }.boxed_local());
    }

    pub fn handle_guide_result(&self, result: AdvanceResult, guide_id: Uuid) {
        if !self.guide_is_current(guide_id) {
            return;
        }
        match result {
            AdvanceResult::Advanced { to_step, .. } => {
                self.inner.step_position.set(self.inner.step_position.get() + 1);
                self.show(&to_step, guide_id);
            }
            AdvanceResult::WentBack { to_step, .. } => {
                self.inner.step_position.set((self.inner.step_position.get() - 1).max(1));
                self.show(&to_step, guide_id);
            }
            AdvanceResult::Finished => self.finish_guide(guide_id, TranscriptOutcome::Completed, None),
            AdvanceResult::ExplanationEnded => {
                self.finish_guide(guide_id, TranscriptOutcome::Stopped, Some(EXPLANATION_ENDED));
            }
            AdvanceResult::NeedsInput { prompt, choices } => self.present_guide_input(guide_id, &prompt, choices),
            AdvanceResult::StillWaiting { .. } => {
                let has_postcondition = self.inner.controls.borrow().has_postcondition;
                self.set_status(still_waiting_status(has_postcondition));
            }
            AdvanceResult::Blocked { reason } => self.finish_guide(guide_id, TranscriptOutcome::Failed, Some(&reason)),
            AdvanceResult::IgnoredClick { hit_label, .. } => match hit_label.filter(|label| !label.is_empty()) {
                Some(label) => {
                    self.set_status(&format!("That’s {label}. Click the highlighted control instead."));
                    self.speak(
                        &format!("That’s {label}. Try the highlighted one."),
                        guide_id,
                        self.inner.active_step_id.get(),
                    );
                }
                None => self.set_status("Not quite. Click the highlighted control."),
            },
            AdvanceResult::NotPresenting => {}
        }
    }

    fn show(&self, step: &GuideStep, guide_id: Uuid) {
        self.present(step);
        self.speak(&step.instruction, guide_id, Some(step.id));
        if !step.wait_for_user_action {
            self.schedule_explanation_end();
        }
    }

    fn present_guide_input(&self, guide_id: Uuid, prompt: &str, choices: Vec<String>) {
        self.edit_controls(|controls| {
            controls.pending_prompt = Some(prompt.to_owned());
            controls.pending_choices = choices;
        });
        self.set_status(prompt);
        self.speak(prompt, guide_id, None);
        self.show_guide_controls();
    }

    fn schedule_guide_repoint(&self) {
        let Some(engine) = self.current_scope().and_then(|scope| scope.engine()) else { return };
        self.schedule(Slot::Repoint, Duration::from_secs(90), move |this, guide_id, _| {
            async move {
                match engine.refresh_presentation(false).await {
                    Ok(Some(presentation)) => {
                        if this.active_guide_id() != Some(guide_id) {
                            return;
                        }
                        (this.out().present)(&presentation);
                        this.set_status("I looked again after a quiet minute.");
                        this.speak("I’ll try that step again.", guide_id, this.inner.active_step_id.get());
                    }
                    Ok(None) => {}
                    Err(_) => this.finish_guide(guide_id, TranscriptOutcome::Failed, Some(COULD_NOT_READ_AGAIN)),
                }
            }
            .boxed_local()
        });
    }

    fn schedule_explanation_end(&self) {
        self.schedule(Slot::Finish, Duration::from_millis(1500), |this, guide_id, cancel| {
            async move {
                while (this.out().is_speaking)() {
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_millis(200)) => {}
                        () = cancel.cancelled() => return,
                    }
                }
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(4)) => {}
                    () = cancel.cancelled() => return,
                }
                if this.active_guide_id() == Some(guide_id) {
                    this.finish_guide(guide_id, TranscriptOutcome::Stopped, Some(EXPLANATION_ENDED));
                }
            }
            .boxed_local()
        });
    }

    fn start_guide_session(
        &self,
        goal: &str,
        full: bool,
        thread_id: Uuid,
        target_hint: Option<ScreenTargetHint>,
        attempt_id: Uuid,
        waiting_input: Option<Uuid>,
    ) -> Option<Rc<GuideWorkerSession>> {
        if !self.inner.admission_open.get() || !self.inner.services.session.borrow().is_invoking(attempt_id) {
            return None;
        }
        self.set_status(if full { "Showing the full path." } else { "Finding two places to show you." });
        (self.out().stop_spatial_input)();
        let target_hint = target_hint.unwrap_or_else(|| (self.out().target_hint)());
        let app_bundle_id = (self.out().app_bundle_id)(&target_hint);
        let mut guide =
            GuideSessionState::new(waiting_input.unwrap_or_else(Uuid::new_v4), goal, Date::now(), app_bundle_id);
        guide.thread_id = thread_id;
        let started = guide.clone();
        if !self.transition(|session| session.start_guide(started, attempt_id)) {
            return None;
        }
        let scope = GuideWorkerSession::new(guide.id);
        self.inner.scopes.borrow_mut().insert(scope.id, scope.clone());
        self.inner.current_scope_id.set(Some(scope.id));
        (self.out().show_overlay)();
        let weak = self.weak();
        let task = match self.inner.services.execution_owner.clone() {
            Some(owner) => {
                let run_scope = scope.clone();
                let run_guide = guide.clone();
                let run_weak = weak.clone();
                let finish_scope = scope.clone();
                let finish_weak = weak.clone();
                let finish_guide_id = guide.id;
                owner
                    .run_guide(
                        thread_id,
                        goal,
                        guide.id,
                        waiting_input,
                        Box::new(move |_: PerryThread| {
                            async move {
                                let Some(this) = Self::upgrade(&run_weak) else {
                                    return Ok(("Guide stopped.".to_owned(), AgentFinish::Interrupted));
                                };
                                Ok(this.run_guide_scope(run_scope, run_guide, full, target_hint).await)
                            }
                            .boxed_local()
                        }),
                        move |finish| {
                            *finish_scope.saved_outcome.borrow_mut() = Some(finish.clone());
                            finish_scope.is_finished.set(true);
                            let Some(this) = Self::upgrade(&finish_weak) else { return };
                            if this.guide_is_current(finish_guide_id) {
                                let summary = failure_reason(&finish).unwrap_or_else(|| "Guide stopped.".into());
                                this.reset_guide_after_worker_failure(finish_guide_id, &summary);
                            }
                            this.clear_guide_scope(&finish_scope);
                        },
                    )
                    .map(|task| async move { task.wait().await }.boxed_local().shared())
            }
            None => {
                let run_scope = scope.clone();
                let handle = tokio::task::spawn_local(async move {
                    let Some(this) = Self::upgrade(&weak) else { return };
                    this.run_guide_scope(run_scope.clone(), guide, full, target_hint).await;
                    run_scope.is_finished.set(true);
                    this.clear_guide_scope(&run_scope);
                });
                Some(
                    async move {
                        let _ = handle.await;
                    }
                    .boxed_local()
                    .shared(),
                )
            }
        };
        *scope.scope_task.borrow_mut() = task;
        Some(scope)
    }

    async fn run_guide_scope(
        &self,
        scope: Rc<GuideWorkerSession>,
        guide: GuideSessionState,
        full: bool,
        target_hint: ScreenTargetHint,
    ) -> (String, AgentFinish) {
        let cancel = scope.scope_cancel();
        let others: Vec<_> =
            self.inner.scopes.borrow().values().filter(|other| !Rc::ptr_eq(other, &scope)).cloned().collect();
        wait_for_scope_completion(&others).await;
        let workers = self.inner.services.workers.clone();
        let acquired = if cancel.is_cancelled() {
            None
        } else {
            tokio::select! {
                worker = workers.acquire(ScreenWorkerScope::Guide, BTreeSet::new()) => Some(worker),
                () = cancel.cancelled() => None,
            }
        };
        match acquired {
            None => self.reset_guide_after_worker_failure(guide.id, "The guide stopped before it finished."),
            Some(Err(_)) => {
                let message = "I couldn’t start the guide. Try again.";
                *scope.conversation_outcome.borrow_mut() = Some((message.into(), AgentFinish::Failed(message.into())));
                self.reset_guide_after_worker_failure(guide.id, message);
            }
            Some(Ok(worker)) => {
                self.worker_body(&scope, &guide, full, target_hint, worker.clone(), &cancel).await;
                workers.release(worker).await;
                if !self.guide_is_current(guide.id) {
                    scope.finish();
                }
            }
        }
        self.close_guide_scope(&scope).await;
        let outcome = scope.conversation_outcome.borrow().clone();
        outcome.unwrap_or_else(|| (STOPPED_BEFORE_FINISH.to_owned(), AgentFinish::Interrupted))
    }

    async fn worker_body(
        &self,
        scope: &Rc<GuideWorkerSession>,
        guide: &GuideSessionState,
        full: bool,
        target_hint: ScreenTargetHint,
        worker: Arc<dyn ScreenWorker>,
        cancel: &CancellationToken,
    ) {
        scope.worker_body_active.set(true);
        let engine = Arc::new(GuideEngine::new(
            self.make_guide_planner(guide),
            Arc::new(ScreenGuideTreeReader::new(worker.clone(), scope.target_store.clone())),
        ));
        if self.inner.scopes.borrow().get(&scope.id).is_some_and(|current| Rc::ptr_eq(current, scope)) {
            scope.bind(engine.clone());
        }
        scope.target_store.set(Some(target_hint.clone()));
        let run = async {
            self.yield_frontmost(&target_hint).await?;
            if !self.guide_is_current(guide.id) || cancel.is_cancelled() {
                return Err(Failure::Cancelled);
            }
            if full {
                let capture = match &self.inner.services.full_guide_capture_loader {
                    Some(loader) => loader(worker.clone(), target_hint.clone())
                        .await
                        .map_err(|error| Failure::Other(error.to_string()))?,
                    None => worker
                        .capture(Some(&target_hint), true)
                        .await
                        .map_err(|error| Failure::Other(error.to_string()))?,
                };
                self.run_full_guide(guide, capture, cancel).await
            } else {
                self.run_two_step_guide(guide, &engine).await
            }
        };
        let result = tokio::select! {
            result = run => result,
            () = cancel.cancelled() => return,
        };
        match result {
            Ok(()) => {}
            Err(_) if cancel.is_cancelled() => return,
            Err(Failure::Cancelled) => return,
            Err(Failure::Planner(GuidePlannerError::ProtectedWindow)) => {
                self.finish_guide(
                    guide.id,
                    TranscriptOutcome::Failed,
                    Some("That window is protected, so I can’t guide inside it."),
                );
            }
            Err(Failure::Planner(GuidePlannerError::ExplanationEnded)) => {
                self.finish_guide(guide.id, TranscriptOutcome::Stopped, Some(EXPLANATION_ENDED));
            }
            Err(Failure::Planner(GuidePlannerError::NeedsInput { prompt, choices })) => {
                self.present_guide_input(guide.id, &prompt, choices);
            }
            Err(error) => {
                let cause = match &error {
                    Failure::Planner(planner) => planner.to_string(),
                    Failure::Other(cause) => cause.clone(),
                    Failure::Cancelled => String::new(),
                };
                perry_platform::log::warning("ai.perry.guide", "guide", &format!("guide failed: {cause}"));
                self.finish_guide(
                    guide.id,
                    TranscriptOutcome::Failed,
                    Some(if full {
                        "I couldn’t prepare the guide. Try again."
                    } else {
                        "I couldn’t continue the guide. Try again."
                    }),
                );
            }
        }
        tokio::select! {
            () = scope.wait_for_finish() => {}
            () = cancel.cancelled() => {}
        }
    }

    async fn yield_frontmost(&self, target: &ScreenTargetHint) -> Result<(), Failure> {
        use tokio::time::{Instant, sleep_until};

        if target.process_id.is_none() && target.bundle_id.is_none() {
            return Ok(());
        }
        let workspace = &self.inner.services.workspace;
        let matches_target = |app: &perry_platform::workspace::AppRef| match target.process_id {
            Some(pid) => pid as u32 == app.process_id,
            None => target.bundle_id.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(&app.id)),
        };
        let not_in_front = || Failure::Other(ScreenDriverError::WindowNotInFront.to_string());
        let front = workspace.frontmost().ok_or_else(not_in_front)?;
        if matches_target(&front) {
            return Ok(());
        }
        if front.process_id != workspace.current_process_id() {
            return Err(not_in_front());
        }
        let app = workspace.running_apps().into_iter().find(matches_target).ok_or_else(not_in_front)?;
        let deadline = Instant::now() + Duration::from_secs(1);
        workspace.activate(&app).map_err(|_| not_in_front())?;
        while Instant::now() < deadline {
            let front = workspace.frontmost();
            if front.is_some_and(|front| front.process_id == app.process_id) && Instant::now() < deadline {
                return Ok(());
            }
            sleep_until(deadline.min(Instant::now() + Duration::from_millis(25))).await;
        }
        Err(not_in_front())
    }

    async fn run_two_step_guide(&self, guide: &GuideSessionState, engine: &Arc<GuideEngine>) -> Result<(), Failure> {
        let context = self.planning_context(guide.app_bundle_id.as_deref());
        if !self.guide_is_current(guide.id) {
            return Ok(());
        }
        let first = engine.start(&guide.goal, Some(25), context).await.map_err(Failure::from_guide)?;
        if !self.guide_is_current(guide.id) {
            return Ok(());
        }
        let Some(first) = first else {
            self.finish_guide(guide.id, TranscriptOutcome::Failed, Some("I couldn’t see anything to point at."));
            return Ok(());
        };
        self.click_observer_start();
        self.schedule_guide_repoint();
        self.inner.step_position.set(1);
        self.show(&first, guide.id);
        Ok(())
    }

    async fn run_full_guide(
        &self,
        guide: &GuideSessionState,
        capture: ScreenCapturedWindow,
        cancel: &CancellationToken,
    ) -> Result<(), Failure> {
        let Some(snapshot) = capture.accessibility_snapshot_model.clone() else {
            self.finish_guide(guide.id, TranscriptOutcome::Failed, Some("I couldn’t read that window. Try again."));
            return Ok(());
        };
        let target = capture.target.clone();
        let Some(scope) = self.current_scope().filter(|_| self.guide_is_current(guide.id)) else { return Ok(()) };
        scope.target_store.set(Some(target.hint()));
        let mut observation = GuideObservation::new(snapshot.clone())
            .identified(Some(target.process_id), Some(target.window_id), Some(target.connection_generation))
            .with_window_bounds(AXElementFrame {
                x: target.x,
                y: target.y,
                width: target.width,
                height: target.height,
            });
        if !capture.screenshot_data.is_empty() {
            observation = observation.with_screenshot(capture.screenshot_data.clone(), &capture.screenshot_mime_type);
        }
        if let Some(id) = &capture.snapshot_id {
            observation = observation.with_observation_id(id.clone());
        }
        if GuideTargetValidator::require_unprotected(&observation).is_err() {
            self.finish_guide(
                guide.id,
                TranscriptOutcome::Failed,
                Some("That window is protected, so I can’t guide inside it."),
            );
            return Ok(());
        }
        let context = self.planning_context(Some(&snapshot.app_bundle_id));
        if !self.guide_is_current(guide.id) {
            return Ok(());
        }
        let steps = self
            .make_guide_planner(guide)
            .visible_path(&guide.goal, &observation, &context)
            .await
            .map_err(Failure::from_guide)?;
        if let Some(barrier) = &self.inner.services.full_guide_continuation_barrier {
            barrier(guide.id).await;
        }
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let plan = EverythingViewBuilder::build(&steps, &snapshot);
        let Some(view_plan) = plan.filter(|_| self.guide_is_current(guide.id)) else {
            self.finish_guide(guide.id, TranscriptOutcome::Failed, Some("I can’t see anything to point at yet."));
            return Ok(());
        };
        let planned: Vec<PlannedGuideStep> = steps
            .iter()
            .map(|step| PlannedGuideStep {
                id: step.id,
                instruction: step.instruction.clone(),
                actionable: !step.target.is_verbal(),
            })
            .collect();
        if !self.transition(|session| session.replace_guide_plan(&planned)) {
            return Ok(());
        }
        let count = view_plan.markers.len();
        *self.inner.everything.borrow_mut() = Some(EverythingGuideSession {
            id: guide.id,
            view_plan: view_plan.clone(),
            steps,
            observation,
            context,
            goal: guide.goal.clone(),
        });
        self.click_observer_start();
        self.paint_everything(&view_plan);
        self.speak(&format!("Here’s the path: {count} steps."), guide.id, None);
        Ok(())
    }

    pub fn select_marker(&self, index: usize) {
        let marker = {
            let everything = self.inner.everything.borrow();
            let Some(session) = everything.as_ref().filter(|session| Some(session.id) == self.active_guide_id()) else {
                return;
            };
            let Some(marker) = session.view_plan.markers.get(index) else { return };
            marker.clone()
        };
        self.select(&marker);
    }

    pub fn select_marker_at(&self, point: Point) -> bool {
        let marker = {
            let everything = self.inner.everything.borrow();
            let Some(session) = everything.as_ref().filter(|session| Some(session.id) == self.active_guide_id()) else {
                return false;
            };
            let Some(marker) = session
                .view_plan
                .markers
                .iter()
                .find(|marker| hypot(marker.position.x - point.x, marker.position.y - point.y) <= 32.0)
            else {
                return false;
            };
            marker.clone()
        };
        self.select(&marker);
        true
    }

    fn paint_everything(&self, plan: &EverythingViewPlan) {
        if self.active_guide_id().is_none() {
            return;
        }
        (self.out().show_full_path)(plan);
        let captions = plan.markers.iter().map(|marker| marker.caption.clone()).collect();
        self.edit_controls(|controls| {
            controls.marker_captions = captions;
            controls.target_label = None;
        });
        self.show_guide_controls();
    }

    fn select(&self, marker: &Marker) {
        let Some(session) =
            self.inner.everything.borrow().clone().filter(|session| Some(session.id) == self.active_guide_id())
        else {
            return;
        };
        let Some(scope) = self.current_scope() else { return };
        let Some(engine) = scope.engine() else { return };
        let guide_id = session.id;
        let weak = self.weak();
        let index = marker.id;
        let started = scope.start_action(move |cancel| async move {
            let Some(this) = Self::upgrade(&weak).filter(|this| this.guide_is_current(guide_id)) else { return };
            if cancel.is_cancelled() {
                return;
            }
            match engine.start_at(
                &session.goal,
                session.observation.clone(),
                &session.steps,
                index,
                None,
                session.context.clone(),
            ) {
                Ok(Some(first)) => {
                    if cancel.is_cancelled() || !this.guide_is_current(guide_id) {
                        return;
                    }
                    this.inner.step_position.set(index as i64 + 1);
                    this.present(&first);
                    this.speak(&first.instruction, guide_id, Some(first.id));
                }
                Ok(None) => {}
                Err(_) => {
                    if this.guide_is_current(guide_id) {
                        this.finish_guide(
                            guide_id,
                            TranscriptOutcome::Failed,
                            Some("That step moved. Tap Find it again."),
                        );
                    }
                }
            }
        });
        if !started {
            return;
        }
        *self.inner.everything.borrow_mut() = None;
        self.edit_controls(|controls| controls.marker_captions.clear());
    }

    fn reset_guide_after_worker_failure(&self, guide_id: Uuid, summary: &str) {
        if !self.guide_is_current(guide_id) {
            return;
        }
        let scope = self.current_scope();
        if let Some(scope) = &scope {
            scope.worker_body_active.set(false);
        }
        self.teardown(scope.as_deref());
        if let Some(scope) = &scope {
            scope.finish();
        }
        self.request_dismissal();
        self.set_status(summary);
        (self.out().clear_presentation)();
    }

    async fn close_guide_scope(&self, scope: &Rc<GuideWorkerSession>) {
        scope.close_and_cancel();
        if self.current_scope().is_some_and(|current| Rc::ptr_eq(&current, scope)) {
            self.stop_click_observation();
        }
        scope.drain().await;
        self.inner.finalizer.schedule(scope);
        let task = scope.finalization_task.borrow().clone();
        if let Some(task) = task {
            task.await;
        }
        if let Some(engine) = scope.engine() {
            engine.stop();
        }
        scope.worker_body_active.set(false);
    }

    fn clear_guide_scope(&self, scope: &GuideWorkerSession) {
        self.inner.scopes.borrow_mut().remove(&scope.id);
        if self.inner.current_scope_id.get() == Some(scope.id) {
            self.inner.current_scope_id.set(None);
        }
    }
}

enum Failure {
    Cancelled,
    Planner(GuidePlannerError),
    Other(String),
}

impl Failure {
    fn from_guide(error: perry_guide::guide_plan::GuideError) -> Self {
        match error.planner() {
            Some(planner) => Self::Planner(planner.clone()),
            None => Self::Other(error.to_string()),
        }
    }
}

async fn wait_for_scope_completion(scopes: &[Rc<GuideWorkerSession>]) {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    while scopes.iter().any(|scope| !scope.is_finished.get()) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
