//! `HomeController`: takes the person's messages in the workspace, saves each
//! one before any provider work, runs it, and recovers what a stop, a failed
//! save or a crash left behind. Main actor only; clones share one controller.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::future::{FutureExt, LocalBoxFuture, Shared};
use futures::stream::{Stream, StreamExt};
use perry_brain::cancel::{self, CancelToken};
use perry_brain::error::BrainError;
use perry_brain::perrys::perry_store::Perry;
use perry_brain::perrys::suggestion_engine::SuggestionCard;
use perry_brain::prompt::prompt_assembler::PromptAssembler;
use perry_brain::thread_store::{PerryThread, ThreadStore, TurnOutcome, WaitingInput};
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_contract::event::ShellEvent;
use perry_contract::state::home::{ComposerMode, PendingQuestion, Selection, TargetChoice};
use perry_contract::wire::TargetHint;
use perry_core::date::Date;
use perry_drivers::models::screen::ScreenTargetHint;
use perry_guide::learned_routine::LearnedRoutine;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::agent::coordinator::{AgentCoordinator, RunKind, SpatialContext, failure_reason};
use crate::home::model::{HomeModel, UnsavedInput};
use crate::home::suggestions::SuggestionController;
use crate::maintenance::perf_log;
use crate::notch::presentation::NotchPresentation;
use crate::session::controller::{SessionController, SessionState};
use crate::talk::context::{TalkContextKey, TalkContextStore};
use crate::talk::session::{AcceptedInput, Completion, Saved, TalkError, TalkRun};
use crate::tasks::foreground::ForegroundTaskController;

/// `CocoaError(.fileWriteUnknown).localizedDescription`.
const FILE_WRITE_UNKNOWN: &str = "The file couldn’t be saved.";
/// `CocoaError(.fileReadUnknown).localizedDescription`.
const FILE_READ_UNKNOWN: &str = "The file couldn’t be opened.";

/// Streams a partial answer into the conversation.
pub type OnPartial = Rc<dyn Fn(String)>;
/// `HomeController.answerProvider`.
pub type AnswerProvider =
    Rc<dyn Fn(AcceptedInput, Option<ScreenTargetHint>, OnPartial) -> LocalBoxFuture<'static, AgentFinish>>;
pub type PerryListProvider = Rc<dyn Fn() -> LocalBoxFuture<'static, Vec<Perry>>>;

/// What the composer's Guide, Do and Do in background modes start
/// (`HomeModel.Deps.controller`, the app controller in Swift).
#[derive(Clone)]
pub struct ComposerStarts {
    pub session: Rc<RefCell<SessionController>>,
    pub foreground: ForegroundTaskController,
    /// `AppController.startGuiding(goal:)`.
    pub start_guiding: Rc<dyn Fn(String)>,
    /// `BackgroundTaskController.queue(goal:)`.
    pub queue_background: Rc<dyn Fn(String, tokio::sync::oneshot::Sender<()>)>,
}

impl ComposerStarts {
    fn start_is_blocked(&self) -> bool {
        match self.session.borrow().state() {
            SessionState::Guiding(_)
            | SessionState::Asking(_)
            | SessionState::Talking(_)
            | SessionState::Executing(_) => true,
            _ => self.foreground.supervisor_active() || self.foreground.start_is_in_flight(),
        }
    }
}

type Job = Box<dyn FnOnce(&ThreadStore) + Send>;

/// The thread store behind one worker thread, as the Swift `ThreadStore`
/// actor: calls run one at a time, in the order they were made, off the main actor.
#[derive(Clone)]
struct StoreActor {
    jobs: std::sync::mpsc::Sender<Job>,
}

impl StoreActor {
    fn new(store: Arc<ThreadStore>) -> Self {
        let (jobs, queue) = std::sync::mpsc::channel::<Job>();
        std::thread::spawn(move || {
            while let Ok(job) = queue.recv() {
                job(&store);
            }
        });
        Self { jobs }
    }

    async fn call<T: Send + 'static>(&self, operation: impl FnOnce(&ThreadStore) -> T + Send + 'static) -> T {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let job: Job = Box::new(move |store| {
            let _ = reply.send(operation(store));
        });
        self.jobs.send(job).expect("the store worker outlives its senders");
        answer.await.expect("the store worker answers every call")
    }
}

fn spawn_shared<T: Clone + 'static>(
    future: impl Future<Output = T> + 'static,
    aborted: T,
) -> Shared<LocalBoxFuture<'static, T>> {
    let handle = tokio::task::spawn_local(future);
    async move { handle.await.unwrap_or(aborted) }.boxed_local().shared()
}

fn talk_error(error: BrainError) -> TalkError {
    match error {
        BrainError::Cancelled => TalkError::Cancelled,
        error => TalkError::Localized(error.to_string()),
    }
}

fn description(error: &TalkError) -> String {
    match error {
        TalkError::Cancelled => "CancellationError()".into(),
        TalkError::Localized(text) | TalkError::Other(text) | TalkError::Response(text) => text.clone(),
        TalkError::Provider(error) => error.message.clone(),
    }
}

#[derive(Clone)]
struct WorkHandle {
    token: CancelToken,
    done: Completion,
}

struct Work {
    handle: WorkHandle,
    cancel_on_maintenance: bool,
}

type Slot<F> = RefCell<Option<Rc<F>>>;

type Typing = dyn Fn(Option<Uuid>, &str, bool);

#[derive(Default)]
struct Hooks {
    capture_target: Slot<dyn Fn() -> Option<ScreenTargetHint>>,
    available_targets: Slot<dyn Fn() -> Vec<(ScreenTargetHint, String)>>,
    answer_provider: RefCell<Option<AnswerProvider>>,
    on_stop: Slot<dyn Fn(Uuid)>,
    on_typing: Slot<Typing>,
    on_open_conversation: Slot<dyn Fn()>,
    on_close_home: Slot<dyn Fn()>,
    perry_list_provider: RefCell<Option<PerryListProvider>>,
    routine_list_provider: Slot<dyn Fn() -> Vec<LearnedRoutine>>,
    on_routine_run: Slot<dyn Fn(LearnedRoutine)>,
    on_routine_remove: Slot<dyn Fn(LearnedRoutine)>,
}

struct Inner {
    model: HomeModel,
    accepts_input: Cell<bool>,
    work: RefCell<HashMap<Uuid, Work>>,
    input_save_task: RefCell<Option<Saved>>,
    talk_context_store: RefCell<TalkContextStore>,
    welcome_draft_edited: Cell<bool>,
    welcome_draft_loaded: Cell<bool>,
    welcome_draft_save_task: RefCell<Option<WorkHandle>>,
    recovery_write_task: RefCell<Option<WorkHandle>>,
    draft_save_task: RefCell<Option<WorkHandle>>,
    store: RefCell<Option<StoreActor>>,
    suggestion_controller: RefCell<Option<SuggestionController>>,
    composer: RefCell<Option<ComposerStarts>>,
    presentation: RefCell<Option<NotchPresentation>>,
    hooks: Hooks,
}

/// `HomeController`.
#[derive(Clone)]
pub struct HomeController {
    inner: Rc<Inner>,
}

impl Default for HomeController {
    fn default() -> Self {
        Self::new()
    }
}

impl HomeController {
    pub fn new() -> Self {
        let controller = Self {
            inner: Rc::new(Inner {
                model: HomeModel::new(),
                accepts_input: Cell::new(true),
                work: RefCell::new(HashMap::new()),
                input_save_task: RefCell::new(None),
                talk_context_store: RefCell::new(TalkContextStore::default()),
                welcome_draft_edited: Cell::new(false),
                welcome_draft_loaded: Cell::new(false),
                welcome_draft_save_task: RefCell::new(None),
                recovery_write_task: RefCell::new(None),
                draft_save_task: RefCell::new(None),
                store: RefCell::new(None),
                suggestion_controller: RefCell::new(None),
                composer: RefCell::new(None),
                presentation: RefCell::new(None),
                hooks: Hooks::default(),
            }),
        };
        controller.wire_model();
        controller
    }

    pub fn model(&self) -> &HomeModel {
        &self.inner.model
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.inner)
    }

    fn upgrade(inner: &Weak<Inner>) -> Option<Self> {
        inner.upgrade().map(|inner| Self { inner })
    }

    fn accepts_input(&self) -> bool {
        self.inner.accepts_input.get()
    }

    fn store(&self) -> Option<StoreActor> {
        self.inner.store.borrow().clone()
    }

    /// `threadStore`: the store every message is saved in before it runs.
    pub fn set_thread_store(&self, store: Option<Arc<ThreadStore>>) {
        *self.inner.store.borrow_mut() = store.map(StoreActor::new);
    }

    pub fn set_capture_target(&self, capture: impl Fn() -> Option<ScreenTargetHint> + 'static) {
        *self.inner.hooks.capture_target.borrow_mut() = Some(Rc::new(capture));
    }

    /// `EnvironmentProbe.availableTargets()` for the target chooser, each target with its
    /// app's name.
    pub fn set_available_targets(&self, targets: impl Fn() -> Vec<(ScreenTargetHint, String)> + 'static) {
        *self.inner.hooks.available_targets.borrow_mut() = Some(Rc::new(targets));
    }

    pub fn set_answer_provider(&self, provider: AnswerProvider) {
        *self.inner.hooks.answer_provider.borrow_mut() = Some(provider);
    }

    /// Asks the agent coordinator to stop a conversation's run.
    pub fn set_on_stop(&self, on_stop: impl Fn(Uuid) + 'static) {
        *self.inner.hooks.on_stop.borrow_mut() = Some(Rc::new(on_stop));
    }

    /// A question is being typed, in the conversation given or a new one.
    pub fn set_on_typing(&self, on_typing: impl Fn(Option<Uuid>, &str, bool) + 'static) {
        *self.inner.hooks.on_typing.borrow_mut() = Some(Rc::new(on_typing));
    }

    fn typing(&self, thread_id: Option<Uuid>, draft: &str, task: bool) {
        let on_typing = self.inner.hooks.on_typing.borrow().clone();
        if let Some(on_typing) = on_typing {
            on_typing(thread_id, draft, task);
        }
    }

    /// Shows the workspace (`onOpenConversation`).
    pub fn set_on_open_conversation(&self, on_open: impl Fn() + 'static) {
        *self.inner.hooks.on_open_conversation.borrow_mut() = Some(Rc::new(on_open));
    }

    /// `controller.collapseNotch()`.
    pub fn set_on_close_home(&self, on_close: impl Fn() + 'static) {
        *self.inner.hooks.on_close_home.borrow_mut() = Some(Rc::new(on_close));
    }

    pub fn set_perry_list_provider(&self, provider: PerryListProvider) {
        *self.inner.hooks.perry_list_provider.borrow_mut() = Some(provider);
    }

    pub fn set_routine_list_provider(&self, provider: impl Fn() -> Vec<LearnedRoutine> + 'static) {
        *self.inner.hooks.routine_list_provider.borrow_mut() = Some(Rc::new(provider));
    }

    pub fn set_on_routine_run(&self, on_run: impl Fn(LearnedRoutine) + 'static) {
        *self.inner.hooks.on_routine_run.borrow_mut() = Some(Rc::new(on_run));
    }

    pub fn set_on_routine_remove(&self, on_remove: impl Fn(LearnedRoutine) + 'static) {
        *self.inner.hooks.on_routine_remove.borrow_mut() = Some(Rc::new(on_remove));
    }

    pub fn set_suggestion_controller(&self, suggestions: Option<SuggestionController>) {
        *self.inner.suggestion_controller.borrow_mut() = suggestions;
    }

    pub fn set_composer_starts(&self, starts: Option<ComposerStarts>) {
        *self.inner.composer.borrow_mut() = starts;
    }

    pub fn set_presentation(&self, presentation: Option<NotchPresentation>) {
        *self.inner.presentation.borrow_mut() = presentation;
    }

    pub async fn join_input_saves(&self) {
        let task = self.inner.input_save_task.borrow().clone();
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    /// Waits up to `timeout` for staged inputs and drafts to reach disk, before quitting.
    pub async fn join_pending_writes(&self, timeout: Duration) {
        let drafts: Vec<Completion> =
            [&self.inner.welcome_draft_save_task, &self.inner.draft_save_task, &self.inner.recovery_write_task]
                .iter()
                .filter_map(|task| task.borrow().as_ref().map(|work| work.done.clone()))
                .collect();
        let this = self.clone();
        let join = async move {
            this.join_input_saves().await;
            for task in drafts {
                task.await;
            }
        };
        tokio::select! {
            () = join => {}
            () = tokio::time::sleep(timeout) => {}
        }
    }

    /// The coordinator's running conversations, delivered on a later main-actor turn as Swift's `receive(on:)` does.
    pub fn bind_working_threads(&self, coordinator: &AgentCoordinator) {
        let weak = self.weak();
        coordinator.on_running_changed(move |threads| {
            let weak = weak.clone();
            let threads: HashSet<Uuid> = threads.iter().copied().collect();
            tokio::task::spawn_local(async move {
                if let Some(this) = Self::upgrade(&weak) {
                    this.working_threads_changed(threads);
                }
            });
        });
    }

    pub fn working_threads_changed(&self, threads: HashSet<Uuid>) {
        self.inner.model.set_working_threads(threads);
        let this = self.clone();
        self.perform_work(false, async move { this.refresh_threads().await });
    }

    pub fn close_admission(&self) {
        self.inner.accepts_input.set(false);
        for work in self.inner.work.borrow().values().filter(|work| work.cancel_on_maintenance) {
            work.handle.token.cancel();
        }
    }

    pub async fn join_all(&self) {
        let work: Vec<Completion> = self.inner.work.borrow().values().map(|work| work.handle.done.clone()).collect();
        for done in work {
            done.await;
        }
        self.join_input_saves().await;
    }

    pub fn reopen_admission(&self) {
        self.inner.accepts_input.set(true);
        self.inner.model.send_queued_follow_ups();
    }

    /// After complete erasure: forgets everything Home held about the erased conversations.
    pub async fn reload_after_erasure(&self) {
        if let Some(store) = self.store() {
            store.call(|store| store.reload()).await;
        }
        let model = &self.inner.model;
        model.update(|state| state.drafts.clear());
        model.clear_queues();
        model.set_pending_questions(HashMap::new());
        model.update(|state| {
            state.streaming_answers.clear();
            state.thread_errors.clear();
            state.storage_error = None;
            state.unsaved_inputs.clear();
            state.saving_inputs.clear();
        });
        model.set_working_threads(HashSet::new());
        model.update(|state| {
            state.stopping_threads.clear();
            state.conversation_positions.clear();
            state.conversation_targets.clear();
            state.new_conversation_target = None;
            state.new_conversation_draft.clear();
            state.sidebar_selection = None;
        });
        self.inner.welcome_draft_loaded.set(false);
        self.inner.welcome_draft_edited.set(false);
        self.restore_welcome_draft().await;
        self.refresh_threads().await;
        let provider = self.inner.hooks.perry_list_provider.borrow().clone();
        let perrys = match provider {
            Some(provider) => provider().await,
            None => Vec::new(),
        };
        model.update(|state| state.perrys = perrys);
        let routines = self.routine_list();
        model.update(|state| {
            state.routines = routines;
            state.suggestions.clear();
        });
    }

    fn perform_work(
        &self,
        cancel_on_maintenance: bool,
        operation: impl Future<Output = ()> + 'static,
    ) -> Option<WorkHandle> {
        if !self.accepts_input() {
            return None;
        }
        let id = Uuid::new_v4();
        let token = CancelToken::new();
        let weak = self.weak();
        let scoped = token.clone();
        let done = spawn_shared(
            async move {
                scoped.scope(operation).await;
                if let Some(inner) = weak.upgrade() {
                    inner.work.borrow_mut().remove(&id);
                }
            },
            (),
        );
        let handle = WorkHandle { token, done };
        self.inner.work.borrow_mut().insert(id, Work { handle: handle.clone(), cancel_on_maintenance });
        Some(handle)
    }

    pub fn update_perrys(&self, perrys: Vec<Perry>) {
        if self.inner.model.state().perrys == perrys {
            return;
        }
        self.inner.model.update(|state| state.perrys = perrys);
    }

    pub fn update_suggestions(&self, cards: Vec<SuggestionCard>) {
        self.inner.model.update(|state| state.suggestions = cards);
    }

    fn routine_list(&self) -> Vec<LearnedRoutine> {
        let provider = self.inner.hooks.routine_list_provider.borrow().clone();
        provider.map(|provider| provider()).unwrap_or_default()
    }

    pub fn refresh_routines(&self) {
        let routines = self.routine_list();
        self.inner.model.update(|state| state.routines = routines);
    }

    pub fn open_home(&self, selection: Option<Selection>) {
        if !self.accepts_input() {
            return;
        }
        let model = &self.inner.model;
        let capture_target = self.inner.hooks.capture_target.borrow().clone();
        let target = capture_target.and_then(|capture| capture());
        model.update(|state| state.new_conversation_target = target);
        if let Some(selection) = selection {
            model.update(|state| state.sidebar_selection = Some(selection));
        }
        self.refresh_routines();
        let this = self.clone();
        self.perform_work(false, async move {
            this.restore_welcome_draft().await;
            this.refresh_threads().await;
            let provider = this.inner.hooks.perry_list_provider.borrow().clone();
            if let Some(provider) = provider {
                let perrys = provider().await;
                this.inner.model.update(|state| state.perrys = perrys);
            }
        });
        if let Some(presentation) = self.inner.presentation.borrow().clone() {
            presentation.set_shows_interaction(false);
        }
        let on_open = self.inner.hooks.on_open_conversation.borrow().clone();
        if let Some(on_open) = on_open {
            on_open();
        }
        perf_log::mark("notch.workspace.opened");
    }

    pub fn close_home(&self) {
        let on_close = self.inner.hooks.on_close_home.borrow().clone();
        if let Some(on_close) = on_close {
            on_close();
        }
    }

    /// The workspace's events. Returns false for an event Home does not handle.
    pub fn handle(&self, event: &ShellEvent) -> bool {
        let model = &self.inner.model;
        match event {
            ShellEvent::NewDraftChanged { text } => model.update_new_draft(text),
            ShellEvent::SubmitComposer { text, background } => {
                let draft = model.state().new_conversation_draft.clone();
                if !draft.is_empty() && draft != *text {
                    return true;
                }
                self.start_conversation(text, composer_mode(text, *background));
            }
            ShellEvent::StartConversation { text } => model.on_start_conversation(text.clone()),
            ShellEvent::Send { thread, text } => model.send(*thread, text),
            ShellEvent::DraftChanged { thread, text } => model.draft_changed(*thread, text),
            ShellEvent::Stop { thread } => model.stop(*thread),
            ShellEvent::SendQueuedNow { thread, id } => model.send_queued_now(*thread, *id),
            ShellEvent::RemoveQueued { thread, id } => model.remove_queued(*thread, *id),
            ShellEvent::ResolveInterrupted { thread } => model.on_resolve_interrupted(*thread),
            ShellEvent::RestoreWaitingInput { thread, input } => model.on_restore_waiting_input(*thread, *input),
            ShellEvent::RemoveWaitingInput { thread, input } => model.on_remove_waiting_input(*thread, *input),
            ShellEvent::RetryInputSave { input } => model.on_retry_input_save(*input),
            ShellEvent::DiscardUnsavedInput { input } => model.on_discard_unsaved_input(*input),
            ShellEvent::SelectPerry { id } => {
                let perry = model.state().perrys.iter().find(|perry| perry.id == *id).cloned();
                if let Some(perry) = perry {
                    model.on_perry_selected(perry);
                }
            }
            ShellEvent::SuggestionAct { id } => {
                if let Some(card) = self.suggestion(*id) {
                    model.on_suggestion_act(card);
                }
            }
            ShellEvent::SuggestionAdjust { id, body } => {
                if let Some(mut card) = self.suggestion(*id) {
                    card.body = body.clone();
                    model.on_suggestion_adjust(card);
                }
            }
            ShellEvent::SuggestionDismiss { id } => {
                if let Some(card) = self.suggestion(*id) {
                    model.on_suggestion_dismiss(card);
                }
            }
            ShellEvent::SearchChanged { text } => model.update(|state| state.search = text.clone()),
            ShellEvent::Select { selection } => model.update(|state| state.sidebar_selection = selection.clone()),
            ShellEvent::ComposerMode { mode } => model.update(|state| state.composer_mode = *mode),
            ShellEvent::Scroll { thread, position } => {
                model.update(|state| state.conversation_positions.insert(*thread, position.clone()));
            }
            ShellEvent::OpenHome => self.open_home(None),
            ShellEvent::CloseHome => self.close_home(),
            ShellEvent::TargetChooserRefresh => {
                let available = self.inner.hooks.available_targets.borrow().clone();
                let choices = available.map(|targets| targets()).unwrap_or_default();
                model.update(|state| state.target_choices = choices.into_iter().map(target_choice).collect());
            }
            ShellEvent::ChooseTarget { target } => {
                let target = target.as_ref().map(|target| ScreenTargetHint {
                    bundle_id: target.bundle_id.clone(),
                    process_id: target.process_id,
                    window_id: target.window_id,
                    window_title: target.window_title.clone(),
                });
                let selection = model.state().sidebar_selection.clone();
                match selection {
                    Some(Selection::Thread { id }) => self.set_conversation_target(id, target),
                    _ => model.update(|state| state.new_conversation_target = target),
                }
            }
            _ => return false,
        }
        true
    }

    fn suggestion(&self, id: Uuid) -> Option<SuggestionCard> {
        self.inner.model.state().suggestions.iter().find(|card| card.id == id).cloned()
    }

    fn wire_model(&self) {
        let model = self.inner.model.clone();
        let weak = self.weak();
        model.set_on_retry_input_save(move |id| {
            let Some(this) = Self::upgrade(&weak) else { return };
            let input = {
                let state = this.inner.model.state();
                if !this.accepts_input() || state.saving_inputs.contains(&id) {
                    return;
                }
                state.unsaved_inputs.iter().find(|input| input.id() == id).cloned()
            };
            if let Some(input) = input {
                drop(this.save_input(input.request, input.thread_id));
            }
        });

        let weak = self.weak();
        model.set_on_discard_unsaved_input(move |id| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() || this.inner.model.state().saving_inputs.contains(&id) {
                return;
            }
            this.inner.model.update(|state| state.unsaved_inputs.retain(|input| input.id() != id));
        });

        let weak = self.weak();
        model.set_on_new_draft_changed(move |text| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() {
                return;
            }
            this.typing(None, &text, composer_mode(&text, false) == ComposerMode::Task);
            this.inner.welcome_draft_edited.set(true);
            if let Some(previous) = this.inner.welcome_draft_save_task.borrow().as_ref() {
                previous.token.cancel();
            }
            let saving = this.clone();
            let task = this.perform_work(false, async move {
                let saved = async {
                    cancel::sleep(Duration::from_millis(400)).await?;
                    let Some(store) = saving.store() else { return Ok(()) };
                    cancel::check()?;
                    store.call(move |store| store.set_welcome_draft(&text)).await
                }
                .await;
                match saved {
                    Ok(()) | Err(BrainError::Cancelled) => {}
                    Err(error) => saving.inner.model.set_storage_error(Some(format!(
                        "Couldn’t save your draft. Keep Perry open and try again. {error}"
                    ))),
                }
            });
            *this.inner.welcome_draft_save_task.borrow_mut() = task;
        });

        let weak = self.weak();
        model.set_on_restore_waiting_input(move |(id, input_id)| {
            let Some(this) = Self::upgrade(&weak) else { return };
            let input = {
                let state = this.inner.model.state();
                if !this.accepts_input() {
                    return;
                }
                let Some(thread) = state.thread(id) else { return };
                if !state.draft(thread).is_empty()
                    || thread.pending_turn.is_some()
                    || state.working_threads().contains(&id)
                {
                    return;
                }
                let Some(input) = thread.waiting_inputs.iter().flatten().find(|input| input.id == input_id) else {
                    return;
                };
                input.clone()
            };
            this.inner.model.update(|state| state.drafts.insert(id, input.text.clone()));
            let previous = this.inner.recovery_write_task.borrow().clone();
            let writing = this.clone();
            let task = this.perform_work(false, async move {
                if let Some(previous) = previous {
                    previous.done.await;
                }
                let restored = match writing.store() {
                    Some(store) => store.call(move |store| store.restore_waiting_input(input_id, id)).await,
                    None => Err(BrainError::other(FILE_READ_UNKNOWN)),
                };
                match restored {
                    Ok(()) => {
                        writing.inner.model.set_storage_error(None);
                        writing.refresh_threads().await;
                    }
                    Err(error) => writing.inner.model.set_storage_error(Some(format!(
                        "Couldn’t put that message back. It’s still listed here. {error}"
                    ))),
                }
            });
            *this.inner.recovery_write_task.borrow_mut() = task;
        });

        let weak = self.weak();
        model.set_on_remove_waiting_input(move |(id, input_id)| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() {
                return;
            }
            let previous = this.inner.recovery_write_task.borrow().clone();
            let writing = this.clone();
            let task = this.perform_work(false, async move {
                if let Some(previous) = previous {
                    previous.done.await;
                }
                writing.join_input_saves().await;
                let removed = match writing.store() {
                    Some(store) => store.call(move |store| store.remove_waiting_input(input_id, id)).await,
                    None => Err(BrainError::other(FILE_READ_UNKNOWN)),
                };
                match removed {
                    Ok(()) => {
                        writing.inner.model.set_storage_error(None);
                        writing.refresh_threads().await;
                    }
                    Err(error) => writing
                        .inner
                        .model
                        .set_storage_error(Some(format!("Couldn’t remove that message. Try again. {error}"))),
                }
            });
            *this.inner.recovery_write_task.borrow_mut() = task;
        });

        let weak = self.weak();
        model.set_on_resolve_interrupted(move |id| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() || this.inner.model.state().working_threads().contains(&id) {
                return;
            }
            let resolving = this.clone();
            this.perform_work(false, async move {
                let Some(store) = resolving.store() else { return };
                let Some(pending) =
                    store.call(move |store| store.thread(id)).await.and_then(|thread| thread.pending_turn)
                else {
                    return;
                };
                let answer = resolving.inner.model.state().streaming_answers.get(&id).cloned().unwrap_or_default();
                let finished = store
                    .call(move |store| {
                        store.finish_turn(
                            id,
                            pending.id,
                            &answer,
                            TurnOutcome::Interrupted,
                            Vec::new(),
                            Some("You reviewed this task. I haven’t confirmed its changes.".into()),
                        )
                    })
                    .await;
                match finished {
                    Ok(()) => {
                        resolving.inner.model.update(|state| state.streaming_answers.remove(&id));
                        resolving.refresh_threads().await;
                    }
                    Err(error) => resolving
                        .inner
                        .model
                        .set_storage_error(Some(format!("Couldn’t mark this task as reviewed. Try again. {error}"))),
                }
            });
        });

        let weak = self.weak();
        model.set_on_stop(move |id| {
            let Some(this) = Self::upgrade(&weak) else { return };
            let inserted = this.accepts_input()
                && this.inner.model.update(|state| {
                    (state.pending_questions().contains_key(&id) || state.working_threads().contains(&id))
                        && state.stopping_threads.insert(id)
                });
            if !inserted {
                return;
            }
            let on_stop = this.inner.hooks.on_stop.borrow().clone();
            if let Some(on_stop) = on_stop {
                on_stop(id);
            }
        });

        let weak = self.weak();
        model.set_on_start_conversation(move |text| {
            let Some(this) = Self::upgrade(&weak) else { return };
            let mode = this.inner.model.state().composer_mode;
            this.start_conversation(&text, mode);
        });

        let weak = self.weak();
        model.set_on_queue_follow_up(move |(thread_id, request)| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if this.accepts_input() {
                this.stage_queued_follow_up(request, thread_id);
            }
        });

        let weak = self.weak();
        model.set_on_send(move |(thread_id, text, waiting_input_id)| {
            let Some(this) = Self::upgrade(&weak) else { return false };
            if !this.accepts_input() {
                return false;
            }
            let target = this.inner.model.state().new_conversation_target.clone();
            let input = this.accept_input(&text, Some(thread_id), None, waiting_input_id);
            this.set_conversation_target(input.thread_id, target.clone());
            this.submit_home_input(input, target, None);
            true
        });

        let weak = self.weak();
        model.set_on_draft_changed(move |(id, draft)| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() {
                return;
            }
            // A follow-up in a conversation is always asked, never run as a task.
            this.typing(Some(id), &draft, false);
            let saving = this.clone();
            let task = this.perform_work(false, async move {
                let saved = match saving.store() {
                    Some(store) => store.call(move |store| store.set_draft(&draft, id)).await,
                    None => Ok(()),
                };
                match saved {
                    Ok(()) => saving.inner.model.set_storage_error(None),
                    Err(error) => saving.inner.model.set_storage_error(Some(format!(
                        "Couldn’t save your draft. Keep Perry open and try again. {error}"
                    ))),
                }
            });
            *this.inner.draft_save_task.borrow_mut() = task;
        });

        let weak = self.weak();
        model.set_on_suggestion_act(move |card| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() {
                return;
            }
            let acting = this.clone();
            this.perform_work(false, async move { acting.act_on_suggestion(card).await });
        });

        let weak = self.weak();
        model.set_on_suggestion_adjust(move |card| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() {
                return;
            }
            let suggestions = this.inner.suggestion_controller.borrow().clone();
            if let Some(suggestions) = suggestions {
                suggestions.adjust(&card);
            }
        });

        let weak = self.weak();
        model.set_on_suggestion_dismiss(move |card| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() {
                return;
            }
            let suggestions = this.inner.suggestion_controller.borrow().clone();
            if let Some(suggestions) = suggestions {
                suggestions.dismiss(&card);
            }
        });

        let weak = self.weak();
        model.set_on_routine_run(move |routine| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() {
                return;
            }
            let on_run = this.inner.hooks.on_routine_run.borrow().clone();
            if let Some(on_run) = on_run {
                on_run(routine);
            }
        });

        let weak = self.weak();
        model.set_on_routine_remove(move |routine| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() {
                return;
            }
            let on_remove = this.inner.hooks.on_routine_remove.borrow().clone();
            if let Some(on_remove) = on_remove {
                on_remove(routine);
            }
            this.refresh_routines();
        });

        let weak = self.weak();
        model.set_on_perry_selected(move |perry| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if !this.accepts_input() {
                return;
            }
            let Ok(uuid) = Uuid::parse_str(&perry.thread_id) else { return };
            let opening = this.clone();
            this.perform_work(false, async move {
                if let Some(store) = opening.store()
                    && store.call(move |store| store.thread(uuid)).await.is_none()
                {
                    let mut thread = PerryThread::new(uuid);
                    thread.title = perry.name.clone();
                    thread.perry_id = Some(perry_core::uuid_string(perry.id));
                    if let Err(error) = store.call(move |store| store.upsert(thread)).await {
                        opening.inner.model.set_storage_error(Some(format!(
                            "Couldn’t open a conversation with {}. Try again. {error}",
                            perry.name
                        )));
                        return;
                    }
                }
                opening.refresh_threads().await;
                opening.inner.model.update(|state| state.sidebar_selection = Some(Selection::Thread { id: uuid }));
            });
        });
    }

    async fn act_on_suggestion(&self, card: SuggestionCard) {
        let Some(store) = self.store() else {
            self.inner
                .model
                .set_storage_error(Some("Conversation storage is unavailable. The suggestion is still here.".into()));
            return;
        };
        let thread_id = Uuid::new_v4();
        let mut thread = PerryThread::new(thread_id);
        thread.title = card.title.clone();
        thread.source_service_id = card.source_service_id.clone();
        thread.draft = card.body.clone();
        match store.call(move |store| store.upsert(thread)).await {
            Ok(_) => {
                self.refresh_threads().await;
                self.inner.model.update(|state| state.sidebar_selection = Some(Selection::Thread { id: thread_id }));
                let suggestions = self.inner.suggestion_controller.borrow().clone();
                if let Some(suggestions) = suggestions {
                    let model = self.inner.model.clone();
                    suggestions.act(&card, |card| model.send(thread_id, &card.body));
                }
            }
            Err(error) => self.inner.model.set_storage_error(Some(format!(
                "Couldn’t start a conversation from that suggestion. It’s still here. {error}"
            ))),
        }
    }

    fn set_conversation_target(&self, thread_id: Uuid, target: Option<ScreenTargetHint>) {
        self.inner.model.update(|state| match target {
            Some(target) => state.conversation_targets.insert(thread_id, target),
            None => state.conversation_targets.remove(&thread_id),
        });
    }

    fn start_conversation(&self, text: &str, mode: ComposerMode) {
        let model = &self.inner.model;
        if !self.accepts_input() || model.state().is_creating_conversation || perry_core::text::trim(text).is_empty() {
            return;
        }
        if mode != ComposerMode::Ask {
            let Some(composer) = self.inner.composer.borrow().clone() else {
                model.set_composer_notice(Some("I couldn’t start this task. Try again.".into()));
                return;
            };
            let goal = perry_core::text::trim(text).to_owned();
            if mode == ComposerMode::Background {
                let (queued, receipt) = tokio::sync::oneshot::channel();
                model.update(|state| state.is_creating_conversation = true);
                (composer.queue_background)(goal, queued);
                let draft = text.to_owned();
                let weak = self.weak();
                tokio::task::spawn_local(async move {
                    let success = receipt.await.is_ok();
                    let Some(this) = Self::upgrade(&weak) else { return };
                    let model = &this.inner.model;
                    model.update(|state| state.is_creating_conversation = false);
                    if !success {
                        model.set_composer_notice(Some("I couldn’t queue this background task. Try again.".into()));
                    } else if model.state().new_conversation_draft == draft {
                        model.update(|state| state.composer_mode = ComposerMode::Ask);
                        model.update_new_draft("");
                    }
                });
                return;
            }
            if composer.start_is_blocked() {
                model.set_composer_notice(Some("I’m still working on something. Stop it first, or wait.".into()));
                return;
            }
            let target = model.state().new_conversation_target.clone();
            model.set_composer_notice(None);
            model.update(|state| state.composer_mode = ComposerMode::Ask);
            model.update_new_draft("");
            if mode == ComposerMode::Guide {
                (composer.start_guiding)(goal);
            } else {
                composer.foreground.start(&goal, None, target);
            }
            return;
        }
        model.update(|state| state.is_creating_conversation = true);
        let target = model.state().new_conversation_target.clone();
        let input = self.accept_input(text, Some(Uuid::new_v4()), None, None);
        self.set_conversation_target(input.thread_id, target.clone());
        self.submit_home_input(input, target, Some(text.to_owned()));
    }

    fn submit_home_input(&self, input: AcceptedInput, target: Option<ScreenTargetHint>, welcome_draft: Option<String>) {
        let thread_id = input.thread_id;
        let model = &self.inner.model;
        let turn_index = model.state().thread(thread_id).map_or(0, |thread| thread.turns.len() as i64);
        model.set_pending_question(
            thread_id,
            Some(PendingQuestion { text: input.request.text.clone(), turn_index, input_id: Some(input.request.id) }),
        );
        model.update(|state| state.thread_errors.remove(&thread_id));
        if welcome_draft.is_some() {
            let saved = input.saved.clone();
            let creating = self.clone();
            self.perform_work(false, async move {
                let _ = saved.await;
                creating.inner.model.update(|state| state.is_creating_conversation = false);
            });
        }
        let this = self.clone();
        self.perform_work(true, async move {
            let text = input.request.text.clone();
            let request_id = input.request.id;
            let running = this.clone();
            let finish = this
                .present_run(thread_id, &text, move |on_partial| {
                    async move {
                        match input.saved.clone().await {
                            Ok(()) => perf_log::mark("home.input.saved"),
                            Err(TalkError::Cancelled) => return AgentFinish::Interrupted,
                            Err(_) => {
                                return AgentFinish::Failed(
                                    "Couldn’t save your message. Open Messages not saved to recover it.".into(),
                                );
                            }
                        }
                        if cancel::is_cancelled() {
                            return AgentFinish::Interrupted;
                        }
                        if !running.accepts_input() || running.inner.model.state().stopping_threads.contains(&thread_id)
                        {
                            return AgentFinish::Interrupted;
                        }
                        if let Some(welcome_draft) = &welcome_draft
                            && running.inner.model.state().new_conversation_draft == *welcome_draft
                        {
                            running.inner.model.update_new_draft("");
                        }
                        let provider = running.inner.hooks.answer_provider.borrow().clone();
                        match provider {
                            Some(provider) => provider(input, target, on_partial).await,
                            None => AgentFinish::Failed(PromptAssembler::NO_BRAIN_ANSWER.into()),
                        }
                    }
                    .boxed_local()
                })
                .await;
            if finish == AgentFinish::Interrupted {
                this.restore_after_interruption(request_id, thread_id).await;
            }
        });
    }

    async fn restore_after_interruption(&self, input_id: Uuid, thread_id: Uuid) {
        if let Some(store) = self.store() {
            let _ = store.call(move |store| store.restore_waiting_input(input_id, thread_id)).await;
        }
        self.refresh_threads().await;
    }

    /// `acceptInput`: picks the conversation, starts saving the message, and shows it at once.
    pub fn accept_input(
        &self,
        text: &str,
        requested_thread_id: Option<Uuid>,
        context_key: Option<TalkContextKey>,
        waiting_input_id: Option<Uuid>,
    ) -> AcceptedInput {
        if !self.accepts_input() {
            return AcceptedInput::new(
                requested_thread_id.unwrap_or_else(Uuid::new_v4),
                WaitingInput::new(Uuid::new_v4(), text, Date::now()),
                async { Err(TalkError::Cancelled) },
            );
        }
        let model = &self.inner.model;
        let thread_id = if TalkContextStore::is_reset_phrase(text) {
            if let Some(key) = context_key {
                self.inner.talk_context_store.borrow_mut().reset(key);
            }
            Uuid::new_v4()
        } else if let Some(requested) = requested_thread_id {
            requested
        } else if let Some(key) = context_key {
            let mapped = self.inner.talk_context_store.borrow_mut().thread(key);
            mapped.filter(|mapped| model.state().thread(*mapped).is_some()).unwrap_or_else(Uuid::new_v4)
        } else if let Some(Selection::Thread { id }) = model.state().sidebar_selection.clone() {
            id
        } else {
            Uuid::new_v4()
        };
        if let Some(key) = context_key {
            self.inner.talk_context_store.borrow_mut().record(key, thread_id);
        }
        let request = WaitingInput::new(waiting_input_id.unwrap_or_else(Uuid::new_v4), text, Date::now());
        perf_log::mark("home.question.sent");
        let saved = self.save_input(request.clone(), thread_id);
        if model.state().thread(thread_id).is_none() {
            let mut thread = PerryThread::new(thread_id);
            thread.title = ThreadStore::derived_title(text);
            model.insert_thread(thread);
        }
        if waiting_input_id.is_none() {
            model.update(|state| state.sidebar_selection = Some(Selection::Thread { id: thread_id }));
        }
        AcceptedInput { thread_id, request, saved }
    }

    fn save_input(&self, request: WaitingInput, thread_id: Uuid) -> Saved {
        let model = &self.inner.model;
        let is_retry = model.state().unsaved_inputs.iter().any(|input| input.id() == request.id);
        model.update(|state| state.saving_inputs.insert(request.id));
        let previous = self.inner.input_save_task.borrow().clone();
        let this = self.clone();
        let saved = spawn_shared(
            async move {
                if let Some(previous) = previous {
                    let _ = previous.await;
                }
                let request_id = request.id;
                let result = this.stage(request.clone(), thread_id, is_retry).await;
                if let Err(error) = &result {
                    this.retain_unsaved_input(request, thread_id, description(error));
                }
                this.inner.model.update(|state| state.saving_inputs.remove(&request_id));
                result
            },
            Err(TalkError::Cancelled),
        );
        *self.inner.input_save_task.borrow_mut() = Some(saved.clone());
        saved
    }

    async fn stage(&self, request: WaitingInput, thread_id: Uuid, is_retry: bool) -> Result<(), TalkError> {
        let Some(store) = self.store() else { return Err(TalkError::Localized(FILE_WRITE_UNKNOWN.into())) };
        if is_retry {
            store.call(|store| store.reload()).await;
        }
        let request_id = request.id;
        store.call(move |store| store.stage_input(request, thread_id)).await.map_err(talk_error)?;
        self.inner.model.update(|state| state.unsaved_inputs.retain(|input| input.id() != request_id));
        self.refresh_threads().await;
        if is_retry {
            self.inner.model.update(|state| state.sidebar_selection = Some(Selection::Thread { id: thread_id }));
        }
        Ok(())
    }

    fn stage_queued_follow_up(&self, request: WaitingInput, thread_id: Uuid) {
        let previous = self.inner.input_save_task.borrow().clone();
        let this = self.clone();
        let task = spawn_shared(
            async move {
                if let Some(previous) = previous {
                    let _ = previous.await;
                }
                let staged = match this.store() {
                    Some(store) => store.call(move |store| store.stage_input(request, thread_id)).await,
                    None => Err(BrainError::other(FILE_WRITE_UNKNOWN)),
                };
                match staged {
                    Ok(()) => this.refresh_threads().await,
                    Err(error) => this.inner.model.set_storage_error(Some(format!(
                        "Couldn’t save your queued message. Keep Perry open until it sends. {error}"
                    ))),
                }
                Ok(())
            },
            Ok(()),
        );
        *self.inner.input_save_task.borrow_mut() = Some(task);
    }

    fn retain_unsaved_input(&self, request: WaitingInput, thread_id: Uuid, error: String) {
        self.inner.model.update(|state| match state.unsaved_inputs.iter_mut().find(|input| input.id() == request.id) {
            Some(input) => input.error = error,
            None => state.unsaved_inputs.push(UnsavedInput { thread_id, request, error }),
        });
    }

    /// `runSpokenTurn`: a spoken or circled question, answered in its Home conversation.
    pub fn run_spoken_turn(
        &self,
        input: AcceptedInput,
        spatial: Option<SpatialContext>,
        coordinator: &AgentCoordinator,
    ) -> TalkRun {
        let thread_id = input.thread_id;
        let text = input.request.text.clone();
        if !self.accepts_input() {
            return finished_run(thread_id, AgentFinish::Interrupted);
        }
        let model = &self.inner.model;
        if model.pending_question(thread_id).is_some() || coordinator.running_threads().contains(&thread_id) {
            return finished_run(
                thread_id,
                AgentFinish::Failed(
                    "This conversation is still working. Stop it or wait before asking another question.".into(),
                ),
            );
        }
        let turn_index = model.state().thread(thread_id).map_or(0, |thread| thread.turns.len() as i64);
        model.set_pending_question(
            thread_id,
            Some(PendingQuestion { text: text.clone(), turn_index, input_id: Some(input.request.id) }),
        );
        let target =
            spatial.as_ref().map(SpatialContext::target).or_else(|| model.state().new_conversation_target.clone());
        model.update(|state| state.sidebar_selection = Some(Selection::Thread { id: thread_id }));
        self.set_conversation_target(thread_id, target.clone());
        let (sender, receiver) = mpsc::unbounded_channel();
        let this = self.clone();
        let coordinator = coordinator.clone();
        let work = self.perform_work(true, async move {
            if let Err(error) = input.saved.clone().await {
                let reason = description(&error);
                this.inner.model.turn_ended(thread_id, &AgentFinish::Failed(reason.clone()));
                this.inner.model.set_pending_question(thread_id, None);
                this.inner.model.update(|state| state.stopping_threads.remove(&thread_id));
                let shown = this.inner.model.state().storage_error.clone().unwrap_or(reason);
                let _ = sender.send(AgentLoopEvent::Finished(AgentFinish::Failed(shown)));
                return;
            }
            let request_id = input.request.id;
            let events = sender.clone();
            let goal = text.clone();
            let finish = this
                .present_run(thread_id, &text, move |on_partial| {
                    async move {
                        let mut answer = String::new();
                        let mut finish = AgentFinish::Interrupted;
                        let mut run = coordinator.run(
                            thread_id,
                            &goal,
                            RunKind::Talk(spatial.map(Box::new)),
                            request_id,
                            target,
                            Some(request_id),
                        );
                        loop {
                            let event = tokio::select! {
                                biased;
                                () = cancel::cancelled() => break,
                                event = run.next() => event,
                            };
                            match event {
                                None => break,
                                Some(AgentLoopEvent::Finished(outcome)) => finish = outcome,
                                Some(event) => {
                                    if let AgentLoopEvent::TextDelta(delta) = &event {
                                        answer += delta;
                                        on_partial(answer.clone());
                                    }
                                    let _ = events.send(event);
                                }
                            }
                        }
                        finish
                    }
                    .boxed_local()
                })
                .await;
            if finish == AgentFinish::Interrupted {
                this.restore_after_interruption(request_id, thread_id).await;
            }
            let _ = sender.send(AgentLoopEvent::Finished(finish));
        });
        let token = work.as_ref().map(|work| work.token.clone());
        TalkRun {
            thread_id,
            events: SpokenEvents { receiver, token }.boxed_local(),
            completion: work.map(|work| work.done),
        }
    }

    async fn present_run(
        &self,
        thread_id: Uuid,
        text: &str,
        operation: impl FnOnce(OnPartial) -> LocalBoxFuture<'static, AgentFinish>,
    ) -> AgentFinish {
        let model = &self.inner.model;
        if cancel::is_cancelled() || model.state().stopping_threads.contains(&thread_id) {
            model.update(|state| {
                state.thread_errors.insert(thread_id, "I stopped before starting. Your message is still here.".into());
                state.stopping_threads.remove(&thread_id);
            });
            model.turn_ended(thread_id, &AgentFinish::Interrupted);
            model.set_pending_question(thread_id, None);
            self.refresh_threads().await;
            return AgentFinish::Interrupted;
        }
        model.update(|state| state.thread_errors.remove(&thread_id));
        let streaming = model.clone();
        let marked_first_text = Rc::new(Cell::new(false));
        let first_text = marked_first_text.clone();
        let finish = operation(Rc::new(move |partial| {
            if !first_text.get() && !partial.is_empty() {
                first_text.set(true);
                perf_log::mark("home.answer.first_text");
            }
            streaming.update(|state| state.streaming_answers.insert(thread_id, partial));
        }))
        .await;
        if !marked_first_text.get() && finish == AgentFinish::Completed {
            perf_log::mark("home.answer.first_text");
        }
        model.update(|state| match failure_reason(&finish) {
            Some(reason) => state.thread_errors.insert(thread_id, reason),
            None => state.thread_errors.remove(&thread_id),
        });
        if finish == AgentFinish::Completed {
            model.update(|state| {
                if state.drafts.get(&thread_id).map(String::as_str) == Some(text) {
                    state.drafts.remove(&thread_id);
                }
            });
        }
        self.refresh_threads().await;
        model.turn_ended(thread_id, &finish);
        model.update(|state| state.stopping_threads.remove(&thread_id));
        model.set_pending_question(thread_id, None);
        let settled = model.state().thread(thread_id).is_none_or(|thread| thread.pending_turn.is_none());
        if settled {
            model.update(|state| state.streaming_answers.remove(&thread_id));
        }
        self.refresh_threads().await;
        finish
    }

    pub fn prepare_conversation(&self, target: Option<ScreenTargetHint>) {
        if !self.accepts_input() {
            return;
        }
        let model = &self.inner.model;
        model.update(|state| state.new_conversation_target = target);
        let this = self.clone();
        self.perform_work(false, async move {
            this.restore_welcome_draft().await;
            this.refresh_threads().await;
        });
    }

    async fn restore_welcome_draft(&self) {
        if self.inner.welcome_draft_loaded.get() {
            return;
        }
        self.inner.welcome_draft_loaded.set(true);
        let saved = match self.store() {
            Some(store) => store.call(|store| store.welcome_draft()).await,
            None => Ok(String::new()),
        };
        match saved {
            Ok(saved) => {
                if !self.inner.welcome_draft_edited.get() {
                    self.inner.model.update(|state| state.new_conversation_draft = saved);
                }
            }
            Err(error) => self.inner.model.set_storage_error(Some(format!(
                "Couldn’t open your unsent draft. Its file has been preserved. {error}"
            ))),
        }
    }

    /// Reloads the conversations, hiding inputs that are queued or being sent.
    pub async fn refresh_threads(&self) {
        let store = self.store();
        let mut threads = match &store {
            Some(store) => store.call(|store| store.snapshot()).await,
            None => Arc::default(),
        };
        let hidden: HashSet<Uuid> = {
            let state = self.inner.model.state();
            state
                .queued_follow_ups
                .values()
                .flatten()
                .map(|queued| queued.id)
                .chain(state.pending_questions().values().filter_map(|question| question.input_id))
                .collect()
        };
        if !hidden.is_empty() {
            for thread in Arc::make_mut(&mut threads) {
                if thread.waiting_inputs.iter().flatten().any(|input| hidden.contains(&input.id))
                    && let Some(inputs) = &mut Arc::make_mut(thread).waiting_inputs
                {
                    inputs.retain(|input| !hidden.contains(&input.id));
                }
            }
        }
        self.inner.model.set_snapshot(threads);
        let issue = match &store {
            Some(store) => store.call(|store| store.read_issues().into_iter().next()).await,
            None => None,
        };
        if let Some(issue) = issue {
            self.inner.model.set_storage_error(Some(format!(
                "Some conversations couldn’t be opened. Their original files are preserved at {}. {}",
                issue.file.display(),
                issue.message
            )));
        }
    }
}

fn finished_run(thread_id: Uuid, finish: AgentFinish) -> TalkRun {
    TalkRun {
        thread_id,
        events: futures::stream::iter([AgentLoopEvent::Finished(finish)]).boxed_local(),
        completion: None,
    }
}

/// A spoken run's events. Dropping it stops the run, as ending the Swift stream does.
struct SpokenEvents {
    receiver: mpsc::UnboundedReceiver<AgentLoopEvent>,
    token: Option<CancelToken>,
}

impl Stream for SpokenEvents {
    type Item = AgentLoopEvent;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<AgentLoopEvent>> {
        self.receiver.poll_recv(cx)
    }
}

impl Drop for SpokenEvents {
    fn drop(&mut self) {
        if let Some(token) = &self.token {
            token.cancel();
        }
    }
}

/// `CompactTargetChooser`'s row: the window title, else the app's name, over "Application" for
/// an app with no window, else the app's name.
fn target_choice((target, application): (ScreenTargetHint, String)) -> TargetChoice {
    let name = match &target.window_title {
        Some(title) if !title.is_empty() => title.clone(),
        _ => application.clone(),
    };
    let detail = if target.window_id.is_none() { "Application".to_owned() } else { application };
    TargetChoice {
        target: TargetHint {
            bundle_id: target.bundle_id,
            process_id: target.process_id,
            window_id: target.window_id,
            window_title: target.window_title,
        },
        name,
        detail,
    }
}

/// What submitting `text` from the composer does.
fn composer_mode(text: &str, background: bool) -> ComposerMode {
    if background {
        ComposerMode::Background
    } else if only_acts(text) {
        ComposerMode::Task
    } else {
        ComposerMode::Ask
    }
}

// SpokenSteps.onlyActs, restricted to unambiguous typed commands. Unknown clauses stay in Chat.
pub(super) fn only_acts(text: &str) -> bool {
    use perry_guide::guide_support::{GuideIntentParser, Intent};
    if text.contains(['?', '？', '(', ')', '—', '–', '…'])
        || matches!(GuideIntentParser::parse(text), Intent::Guide { .. } | Intent::ShowEverything { .. })
    {
        return false;
    }
    let lower = text
        .trim()
        .trim_end_matches(['!', '.'])
        .to_lowercase()
        .replace('\'', "’")
        .replace([',', ';', ':', '!', '\n', '\r'], " then ");
    let mut needs_action = true;
    for word in lower.split_whitespace() {
        if needs_action && !word.starts_with(char::is_alphabetic) {
            return false;
        }
        let token = word.trim_matches(|c: char| !c.is_alphanumeric());
        match token {
            "and" | "then" | "next" => {
                needs_action = true;
                continue;
            }
            "please" if needs_action => continue,
            "nothing" | "neither" | "kidding" | "joking" | "actually" | "wait" | "no" | "not" | "don’t" | "dont" | "never" | "instead" | "cancel" | "undo"
            | "sorry" | "scratch" | "if" | "unless" | "when" | "until" | "after" | "before" | "or" | "without"
            | "except" | "maybe" | "but" | "how" | "what" | "what’s" | "which" | "who" | "who’s" | "whose" | "why"
            | "where" | "should" | "could" | "would" | "tell" | "work" | "calculate" | "find" | "check" | "look"
            | "read" | "figure" | "ask" | "summarize" | "summarise" | "explain" | "describe" | "see" | "say" | "is"
            | "are" | "does" | "did" | "do" | "can" | "draw" | "highlight" | "circle" | "annotate"
            | "whether" | "guide" | "teach" => return false,
            "open" | "launch" | "start" | "click" | "tap" | "press" | "hit" | "choose" | "select" | "pick"
            | "switch" | "go" | "jump" | "take" | "bring" | "stop" | "play" | "pause" | "resume" | "reset" | "type"
            | "write" | "enter" | "search" | "turn" | "set" | "make" | "create" | "add" | "scroll" | "close"
            | "send" | "reply" | "delete" | "remove" | "save" | "copy" | "paste" | "drag" | "move" | "rename"
            | "download" | "give" | "put" | "change" | "draft" | "fill" => (),
            _ if needs_action || token.ends_with("n’t") || token.ends_with("not") => return false,
            _ => (),
        }
        needs_action = word.ends_with('.');
    }
    !needs_action
}
