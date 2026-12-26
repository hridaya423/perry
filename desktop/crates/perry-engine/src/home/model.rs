//! `HomeModel`: the workspace's state, its follow-up queue, and the rows the
//! workspace and the notch peek draw. Main actor only; clones share one model.

use std::cell::{Ref, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use perry_brain::perrys::perry_store::Perry;
use perry_brain::perrys::suggestion_engine::SuggestionCard;
use perry_brain::thread_store::{PerryThread, ThreadSnapshot, Turn, WaitingInput};
use perry_brain::tools::agent_loop::AgentFinish;
use perry_contract::state::home::{
    AnswerPart, ComposerMode, HomeSlice, MemoryRow, PendingQuestion, PerryRow, QueuedFollowUp, RoutineRow,
    ScrollPosition, Selection, SuggestionRow, TargetChoice, ThreadRow, UnsavedInput as UnsavedInputRow,
};
use perry_contract::state::notch::{PeekRow, PeekRowKind};
use perry_contract::wire::{TargetHint, WaitingInput as WaitingInputRow};
use perry_core::date::Date;
use perry_drivers::models::screen::ScreenTargetHint;
use perry_guide::learned_routine::LearnedRoutine;
use perry_guide::memory_store::MemoryRecord;
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

/// `HomeModel.ComposerMode.title`.
pub fn composer_title(mode: ComposerMode) -> &'static str {
    match mode {
        ComposerMode::Ask => "Ask",
        ComposerMode::Guide => "Guide",
        ComposerMode::Task => "Do",
        ComposerMode::Background => "Do in background",
    }
}

/// `HomeModel.UnsavedInput`: a request whose save failed, kept until it is saved or discarded.
#[derive(Debug, Clone, PartialEq)]
pub struct UnsavedInput {
    pub thread_id: Uuid,
    pub request: WaitingInput,
    pub error: String,
}

impl UnsavedInput {
    pub fn id(&self) -> Uuid {
        self.request.id
    }
}

/// The fields of `HomeModel` the views and the controller set freely. The
/// three fields whose Swift `didSet` drains the follow-up queue go through
/// [`HomeModel`]'s setters instead.
#[derive(Debug, Default)]
pub struct HomeState {
    pub new_conversation_target: Option<ScreenTargetHint>,
    pub conversation_targets: HashMap<Uuid, ScreenTargetHint>,
    pub target_choices: Vec<TargetChoice>,
    pub conversation_positions: HashMap<Uuid, ScrollPosition>,
    pub onboarding_active: bool,
    pub new_conversation_draft: String,
    pub is_creating_conversation: bool,
    pub search: String,
    pub unsaved_inputs: Vec<UnsavedInput>,
    pub saving_inputs: HashSet<Uuid>,
    pub storage_error: Option<String>,
    pub drafts: HashMap<Uuid, String>,
    pub queued_follow_ups: HashMap<Uuid, Vec<QueuedFollowUp>>,
    pub paused_queues: HashSet<Uuid>,
    pub thread_errors: HashMap<Uuid, String>,
    pub perrys: Vec<Perry>,
    pub sidebar_selection: Option<Selection>,
    pub composer_mode: ComposerMode,
    pub composer_notice: Option<String>,
    pub stopping_threads: HashSet<Uuid>,
    pub streaming_answers: HashMap<Uuid, String>,
    pub suggestions: Vec<SuggestionCard>,
    pub routines: Vec<LearnedRoutine>,
    pub remembered: HashMap<Uuid, Vec<MemoryRecord>>,
    pub file_piles: Vec<perry_contract::state::home::FilePile>,
    pending_questions: HashMap<Uuid, PendingQuestion>,
    threads: ThreadSnapshot,
    working_threads: HashSet<Uuid>,
    sending_now: HashSet<Uuid>,
}

impl HomeState {
    pub fn pending_questions(&self) -> &HashMap<Uuid, PendingQuestion> {
        &self.pending_questions
    }

    pub fn threads(&self) -> &[Arc<PerryThread>] {
        &self.threads
    }

    pub fn working_threads(&self) -> &HashSet<Uuid> {
        &self.working_threads
    }

    pub fn thread(&self, id: Uuid) -> Option<&PerryThread> {
        self.threads.iter().map(Arc::as_ref).find(|thread| thread.id == id)
    }

    pub fn is_busy(&self, thread_id: Uuid) -> bool {
        self.working_threads.contains(&thread_id) || self.pending_questions.contains_key(&thread_id)
    }

    /// `draft(for:)`.
    pub fn draft(&self, thread: &PerryThread) -> String {
        self.drafts.get(&thread.id).cloned().unwrap_or_else(|| thread.draft.clone())
    }

    /// `displayedTurns(for:)`: the saved turns plus the question being answered.
    pub fn displayed_turns(&self, thread: &PerryThread) -> Vec<Turn> {
        let mut turns = thread.turns.clone();
        let question = self
            .pending_questions
            .get(&thread.id)
            .filter(|pending| pending.turn_index == turns.len() as i64)
            .map(|pending| pending.text.clone())
            .or_else(|| thread.pending_turn.as_ref().map(|pending| pending.question.clone()));
        if let Some(question) = question {
            let at = thread.pending_turn.as_ref().map_or(thread.updated_at, |pending| pending.started_at);
            turns.push(Turn::new(
                question,
                self.streaming_answers.get(&thread.id).cloned().unwrap_or_default(),
                Vec::new(),
                at,
            ));
        }
        turns
    }

    /// `filteredThreads`.
    pub fn filtered_threads(&self) -> Vec<&PerryThread> {
        if self.search.is_empty() {
            return self.threads.iter().map(Arc::as_ref).collect();
        }
        let needle = self.search.to_lowercase();
        let matches = |text: &str| {
            let lower = text.to_lowercase();
            if needle.is_ascii() && lower.is_ascii() {
                lower.contains(&needle)
            } else {
                perry_core::text::contains(&lower, &needle)
            }
        };
        self.threads
            .iter()
            .map(Arc::as_ref)
            .filter(|thread| {
                matches(&thread.title)
                    || thread.turns.iter().any(|turn| matches(&turn.question) || matches(&turn.answer))
            })
            .collect()
    }
}

type Hook<A, R = ()> = RefCell<Option<Rc<dyn Fn(A) -> R>>>;

fn call<A, R>(hook: &Hook<A, R>, argument: A) -> Option<R> {
    let callback = hook.borrow().clone();
    callback.map(|callback| callback(argument))
}

#[derive(Default)]
struct Hooks {
    new_draft_changed: Hook<String>,
    start_conversation: Hook<String>,
    stop: Hook<Uuid>,
    resolve_interrupted: Hook<Uuid>,
    restore_waiting_input: Hook<(Uuid, Uuid)>,
    remove_waiting_input: Hook<(Uuid, Uuid)>,
    retry_input_save: Hook<Uuid>,
    discard_unsaved_input: Hook<Uuid>,
    draft_changed: Hook<(Uuid, String)>,
    send: Hook<(Uuid, String, Option<Uuid>), bool>,
    queue_follow_up: Hook<(Uuid, WaitingInput)>,
    perry_selected: Hook<Perry>,
    suggestion_act: Hook<SuggestionCard>,
    suggestion_adjust: Hook<SuggestionCard>,
    suggestion_dismiss: Hook<SuggestionCard>,
    routine_run: Hook<LearnedRoutine>,
    routine_remove: Hook<LearnedRoutine>,
    forget_memory: Hook<MemoryRecord>,
    announce: Hook<String>,
    changed: Hook<()>,
}

#[derive(Default)]
struct Inner {
    state: RefCell<HomeState>,
    hooks: Hooks,
}

/// `HomeModel`.
#[derive(Clone, Default)]
pub struct HomeModel {
    inner: Rc<Inner>,
}

macro_rules! hook {
    ($set:ident, $fire:ident, $field:ident, ($arg:ident: $ty:ty)) => {
        pub fn $set(&self, callback: impl Fn($ty) + 'static) {
            *self.inner.hooks.$field.borrow_mut() = Some(Rc::new(callback));
        }

        pub fn $fire(&self, $arg: $ty) {
            call(&self.inner.hooks.$field, $arg);
        }
    };
    ($set:ident, $fire:ident, $field:ident, ($($arg:ident: $ty:ty),*)) => {
        pub fn $set(&self, callback: impl Fn(($($ty),*)) + 'static) {
            *self.inner.hooks.$field.borrow_mut() = Some(Rc::new(callback));
        }

        pub fn $fire(&self, $($arg: $ty),*) {
            call(&self.inner.hooks.$field, ($($arg),*));
        }
    };
    ($set:ident, $fire:ident, $field:ident, ($($arg:ident: $ty:ty),*) -> $ret:ty) => {
        pub fn $set(&self, callback: impl Fn(($($ty),*)) -> $ret + 'static) {
            *self.inner.hooks.$field.borrow_mut() = Some(Rc::new(callback));
        }

        pub fn $fire(&self, $($arg: $ty),*) -> Option<$ret> {
            call(&self.inner.hooks.$field, ($($arg),*))
        }
    };
}

impl HomeModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the state. Never hold it across a call that changes the model.
    pub fn state(&self) -> Ref<'_, HomeState> {
        self.inner.state.borrow()
    }

    pub fn update<T>(&self, change: impl FnOnce(&mut HomeState) -> T) -> T {
        let result = change(&mut self.inner.state.borrow_mut());
        self.changed();
        result
    }

    fn changed(&self) {
        call(&self.inner.hooks.changed, ());
    }

    /// Called after every change, so the `home` slice is republished.
    pub fn set_on_change(&self, callback: impl Fn() + 'static) {
        *self.inner.hooks.changed.borrow_mut() = Some(Rc::new(move |()| callback()));
    }

    /// A line for screen readers (`AccessibilityNotification.Announcement`).
    pub fn set_on_announce(&self, callback: impl Fn(String) + 'static) {
        *self.inner.hooks.announce.borrow_mut() = Some(Rc::new(callback));
    }

    fn announce(&self, text: &str) {
        call(&self.inner.hooks.announce, text.to_owned());
    }

    hook!(set_on_new_draft_changed, on_new_draft_changed, new_draft_changed, (text: String));
    hook!(set_on_start_conversation, on_start_conversation, start_conversation, (text: String));
    hook!(set_on_stop, on_stop, stop, (thread_id: Uuid));
    hook!(set_on_resolve_interrupted, on_resolve_interrupted, resolve_interrupted, (thread_id: Uuid));
    hook!(set_on_restore_waiting_input, on_restore_waiting_input, restore_waiting_input, (thread_id: Uuid, input_id: Uuid));
    hook!(set_on_remove_waiting_input, on_remove_waiting_input, remove_waiting_input, (thread_id: Uuid, input_id: Uuid));
    hook!(set_on_retry_input_save, on_retry_input_save, retry_input_save, (input_id: Uuid));
    hook!(set_on_discard_unsaved_input, on_discard_unsaved_input, discard_unsaved_input, (input_id: Uuid));
    hook!(set_on_draft_changed, on_draft_changed, draft_changed, (thread_id: Uuid, draft: String));
    hook!(set_on_send, on_send, send, (thread_id: Uuid, text: String, waiting_input_id: Option<Uuid>) -> bool);
    hook!(set_on_queue_follow_up, on_queue_follow_up, queue_follow_up, (thread_id: Uuid, input: WaitingInput));
    hook!(set_on_perry_selected, on_perry_selected, perry_selected, (perry: Perry));
    hook!(set_on_suggestion_act, on_suggestion_act, suggestion_act, (card: SuggestionCard));
    hook!(set_on_suggestion_adjust, on_suggestion_adjust, suggestion_adjust, (card: SuggestionCard));
    hook!(set_on_suggestion_dismiss, on_suggestion_dismiss, suggestion_dismiss, (card: SuggestionCard));
    hook!(set_on_routine_run, on_routine_run, routine_run, (routine: LearnedRoutine));
    hook!(set_on_routine_remove, on_routine_remove, routine_remove, (routine: LearnedRoutine));
    hook!(set_on_forget_memory, on_forget_memory, forget_memory, (record: MemoryRecord));

    pub fn pending_question(&self, thread_id: Uuid) -> Option<PendingQuestion> {
        self.state().pending_questions.get(&thread_id).cloned()
    }

    pub fn is_busy(&self, thread_id: Uuid) -> bool {
        self.state().is_busy(thread_id)
    }

    /// `pendingQuestions[threadID] = question`. A new question follows the latest
    /// answer (`HomeConversationView`'s `onChange(of: pendingQuestions[thread.id])`).
    pub fn set_pending_question(&self, thread_id: Uuid, question: Option<PendingQuestion>) {
        {
            let mut state = self.inner.state.borrow_mut();
            let previous = match &question {
                Some(question) => state.pending_questions.insert(thread_id, question.clone()),
                None => state.pending_questions.remove(&thread_id),
            };
            if question.is_some() && previous != question {
                state.conversation_positions.insert(thread_id, follow_latest());
            }
        }
        self.changed();
        self.send_queued_follow_ups();
    }

    pub fn set_pending_questions(&self, questions: HashMap<Uuid, PendingQuestion>) {
        {
            let mut state = self.inner.state.borrow_mut();
            for (id, question) in &questions {
                if state.pending_questions.get(id) != Some(question) {
                    state.conversation_positions.insert(*id, follow_latest());
                }
            }
            state.pending_questions = questions;
        }
        self.changed();
        self.send_queued_follow_ups();
    }

    pub fn set_threads(&self, threads: Vec<PerryThread>) {
        self.set_snapshot(Arc::new(threads.into_iter().map(Arc::new).collect()));
    }

    pub(super) fn set_snapshot(&self, threads: ThreadSnapshot) {
        self.inner.state.borrow_mut().threads = threads;
        self.changed();
        self.send_queued_follow_ups();
    }

    /// Swift's `threads.insert(thread, at: 0)`.
    pub fn insert_thread(&self, thread: PerryThread) {
        Arc::make_mut(&mut self.inner.state.borrow_mut().threads).insert(0, Arc::new(thread));
        self.changed();
        self.send_queued_follow_ups();
    }

    pub fn set_working_threads(&self, threads: HashSet<Uuid>) {
        self.inner.state.borrow_mut().working_threads = threads;
        self.changed();
        self.send_queued_follow_ups();
    }

    pub fn update_new_draft(&self, text: &str) {
        {
            let mut state = self.inner.state.borrow_mut();
            if text == state.new_conversation_draft {
                return;
            }
            state.composer_notice = None;
            state.new_conversation_draft = text.to_owned();
        }
        self.changed();
        self.on_new_draft_changed(text.to_owned());
    }

    pub fn draft_changed(&self, thread_id: Uuid, draft: &str) {
        self.update(|state| state.drafts.insert(thread_id, draft.to_owned()));
        self.on_draft_changed(thread_id, draft.to_owned());
    }

    pub fn send(&self, thread_id: Uuid, text: &str) {
        let trimmed = perry_core::text::trim(text);
        if trimmed.is_empty() {
            return;
        }
        if !self.is_busy(thread_id) {
            let _ = self.on_send(thread_id, text.to_owned(), None);
            return;
        }
        let in_flight = {
            let state = self.state();
            state.pending_questions.get(&thread_id).map(|pending| pending.text.clone()).or_else(|| {
                state
                    .thread(thread_id)
                    .and_then(|thread| thread.pending_turn.as_ref())
                    .map(|turn| turn.question.clone())
            })
        };
        if in_flight.as_deref().map(perry_core::text::trim) != Some(trimmed) {
            let queued = QueuedFollowUp { id: Uuid::new_v4(), text: trimmed.to_owned() };
            self.update(|state| state.queued_follow_ups.entry(thread_id).or_default().push(queued.clone()));
            self.on_queue_follow_up(thread_id, WaitingInput::new(queued.id, trimmed, Date::now()));
        }
        self.draft_changed(thread_id, "");
    }

    pub fn stop(&self, thread_id: Uuid) {
        let paused = self.update(|state| {
            let queued = state.queued_follow_ups.get(&thread_id).is_some_and(|queue| !queue.is_empty());
            queued && state.paused_queues.insert(thread_id)
        });
        if paused {
            self.announce_pause();
        }
        self.on_stop(thread_id);
    }

    pub fn send_queued_now(&self, thread_id: Uuid, id: Uuid) {
        let busy = {
            let mut state = self.inner.state.borrow_mut();
            let Some(queue) = state.queued_follow_ups.get_mut(&thread_id) else { return };
            let Some(index) = queue.iter().position(|item| item.id == id) else { return };
            let item = queue.remove(index);
            queue.insert(0, item);
            state.paused_queues.remove(&thread_id);
            let busy = state.is_busy(thread_id);
            if busy {
                state.sending_now.insert(thread_id);
            }
            busy
        };
        self.changed();
        if busy {
            self.on_stop(thread_id);
        } else {
            self.send_queued_follow_ups();
        }
    }

    pub fn remove_queued(&self, thread_id: Uuid, id: Uuid) {
        let queued =
            self.state().queued_follow_ups.get(&thread_id).is_some_and(|queue| queue.iter().any(|item| item.id == id));
        if !queued {
            return;
        }
        self.on_remove_waiting_input(thread_id, id);
        self.update(|state| {
            if let Some(queue) = state.queued_follow_ups.get_mut(&thread_id) {
                queue.retain(|item| item.id != id);
                if queue.is_empty() {
                    state.queued_follow_ups.remove(&thread_id);
                    state.paused_queues.remove(&thread_id);
                }
            }
        });
    }

    pub fn turn_ended(&self, thread_id: Uuid, finish: &AgentFinish) {
        let paused = self.update(|state| {
            let queued = state.queued_follow_ups.get(&thread_id).is_some_and(|queue| !queue.is_empty());
            let paused = *finish != AgentFinish::Completed
                && !state.sending_now.contains(&thread_id)
                && queued
                && state.paused_queues.insert(thread_id);
            state.sending_now.remove(&thread_id);
            paused
        });
        if paused {
            self.announce_pause();
        }
    }

    fn announce_pause(&self) {
        self.announce("Up next is paused. Send or remove your messages.");
    }

    pub fn clear_queues(&self) {
        self.update(|state| {
            state.queued_follow_ups.clear();
            state.paused_queues.clear();
            state.sending_now.clear();
        });
    }

    /// Sends the next queued message of every conversation that is free again.
    pub fn send_queued_follow_ups(&self) {
        let ids: Vec<Uuid> = self.state().queued_follow_ups.keys().copied().collect();
        for thread_id in ids {
            let next = {
                let mut state = self.inner.state.borrow_mut();
                let Some(queue) = state.queued_follow_ups.get(&thread_id).cloned() else { continue };
                if state.is_busy(thread_id) {
                    continue;
                }
                let Some(thread) = state.thread(thread_id) else {
                    state.queued_follow_ups.remove(&thread_id);
                    state.paused_queues.remove(&thread_id);
                    state.sending_now.remove(&thread_id);
                    continue;
                };
                let idle = thread.pending_turn.is_none();
                let Some(next) = queue.first().cloned() else { continue };
                if state.paused_queues.contains(&thread_id) || !idle {
                    continue;
                }
                if queue.len() > 1 {
                    state.queued_follow_ups.insert(thread_id, queue[1..].to_vec());
                } else {
                    state.queued_follow_ups.remove(&thread_id);
                }
                next
            };
            self.changed();
            if self.on_send(thread_id, next.text.clone(), Some(next.id)) == Some(true) {
                self.update(|state| state.sending_now.remove(&thread_id));
            } else {
                self.update(|state| state.queued_follow_ups.entry(thread_id).or_default().insert(0, next));
            }
        }
    }

    pub fn set_storage_error(&self, error: Option<String>) {
        let announced = self.update(|state| {
            let changed = state.storage_error != error;
            state.storage_error = error.clone();
            error.filter(|_| changed)
        });
        if let Some(error) = announced {
            self.announce(&error);
        }
    }

    pub fn set_composer_notice(&self, notice: Option<String>) {
        let announced = self.update(|state| {
            let changed = state.composer_notice != notice;
            state.composer_notice = notice.clone();
            notice.filter(|_| changed)
        });
        if let Some(notice) = announced {
            self.announce(&notice);
        }
    }

    /// The `home` slice the workspace renders.
    pub fn slice(&self) -> HomeSlice {
        let state = self.state();
        let ids = |set: &HashSet<Uuid>| {
            let mut ids: Vec<Uuid> = set.iter().copied().collect();
            ids.sort();
            ids
        };
        HomeSlice {
            new_conversation_target: state.new_conversation_target.as_ref().map(target_row),
            conversation_targets: state
                .conversation_targets
                .iter()
                .map(|(id, target)| (*id, target_row(target)))
                .collect(),
            target_choices: state.target_choices.clone(),
            conversation_positions: state
                .conversation_positions
                .iter()
                .map(|(id, position)| (*id, position.clone()))
                .collect(),
            onboarding_active: state.onboarding_active,
            new_conversation_draft: state.new_conversation_draft.clone(),
            is_creating_conversation: state.is_creating_conversation,
            search: state.search.clone(),
            unsaved_inputs: state
                .unsaved_inputs
                .iter()
                .map(|input| UnsavedInputRow {
                    thread_id: input.thread_id,
                    request: waiting_row(&input.request),
                    error: input.error.clone(),
                })
                .collect(),
            saving_inputs: ids(&state.saving_inputs),
            storage_error: state.storage_error.clone(),
            drafts: state.drafts.iter().map(|(id, draft)| (*id, draft.clone())).collect(),
            pending_questions: state.pending_questions.iter().map(|(id, question)| (*id, question.clone())).collect(),
            queued_follow_ups: state.queued_follow_ups.iter().map(|(id, queue)| (*id, queue.clone())).collect(),
            paused_queues: ids(&state.paused_queues),
            thread_errors: state.thread_errors.iter().map(|(id, error)| (*id, error.clone())).collect(),
            threads: state.threads.iter().map(|thread| thread_row(&state, thread)).collect(),
            filtered_threads: state.filtered_threads().iter().map(|thread| thread.id).collect(),
            perrys: state
                .perrys
                .iter()
                .map(|perry| PerryRow {
                    id: perry.id,
                    name: perry.name.clone(),
                    job: perry.job.clone(),
                    thread_id: perry.thread_id.clone(),
                    folder_path: perry.folder_path.clone(),
                })
                .collect(),
            sidebar_selection: state.sidebar_selection.clone(),
            composer_mode: state.composer_mode,
            composer_notice: state.composer_notice.clone(),
            working_threads: ids(&state.working_threads),
            stopping_threads: ids(&state.stopping_threads),
            running_threads: ids(&state.working_threads),
            streaming_answers: state.streaming_answers.iter().map(|(id, answer)| (*id, answer.clone())).collect(),
            suggestions: state
                .suggestions
                .iter()
                .map(|card| SuggestionRow {
                    id: card.id,
                    title: card.title.clone(),
                    body: card.body.clone(),
                    source_perry_id: card.source_perry_id,
                    source_service_id: card.source_service_id.clone(),
                    source_service_name: card.source_service_name.clone(),
                    score: card.score,
                })
                .collect(),
            routines: state
                .routines
                .iter()
                .map(|routine| RoutineRow {
                    id: routine.id,
                    name: routine.name.clone(),
                    app_bundle_ids: routine.app_bundle_ids.clone(),
                    step_summaries: routine.steps.iter().map(|step| step.summary.clone()).collect(),
                    verified_runs: routine.verified_runs,
                    created_at: routine.created_at.unix(),
                })
                .collect(),
            remembered: state
                .remembered
                .iter()
                .map(|(id, records)| {
                    let rows = records
                        .iter()
                        .map(|record| MemoryRow {
                            id: record.id,
                            category: record.category.raw_value().to_owned(),
                            app_bundle_id: record.app_bundle_id.clone(),
                            summary: record.summary.clone(),
                            created_at: record.created_at.unix(),
                            subject: record.subject.clone(),
                            expires_at: record.expires_at.map(Date::unix),
                        })
                        .collect();
                    (*id, rows)
                })
                .collect(),
            file_piles: state.file_piles.clone(),
        }
    }

    /// `PeekRow.rows(model:presentation:)`. The caller passes what lives outside
    /// the model: a card waiting for the person, whether setup is parked, and
    /// the running background tasks.
    pub fn peek_rows(
        &self,
        needs_you: Option<PeekRow>,
        setup_parked: bool,
        background: Vec<PeekRow>,
        now: Date,
    ) -> Vec<PeekRow> {
        let state = self.state();
        let working = |thread: &PerryThread| state.working_threads.contains(&thread.id);
        let mut threads: Vec<&PerryThread> = state
            .threads
            .iter()
            .map(Arc::as_ref)
            .filter(|thread| working(thread) || now.seconds_since(thread.updated_at) < 86_400.0)
            .collect();
        threads.sort_by(|a, b| {
            (working(b) as u8, b.updated_at.unix())
                .partial_cmp(&(working(a) as u8, a.updated_at.unix()))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut tasks = background;
        tasks.extend(threads.into_iter().map(|thread| {
            let busy = working(thread);
            let last = thread.turns.last();
            let status = if busy {
                state
                    .streaming_answers
                    .get(&thread.id)
                    .and_then(|answer| last_line(answer))
                    .unwrap_or_else(|| "Working…".into())
            } else {
                last.and_then(|turn| turn.failure_reason.clone())
                    .or_else(|| last.and_then(|turn| last_line(&turn.answer)))
                    .unwrap_or_else(|| "No answer yet".into())
            };
            let title = if thread.title.is_empty() {
                last.map_or_else(|| "Conversation".to_owned(), |turn| turn.question.clone())
            } else {
                thread.title.clone()
            };
            PeekRow {
                id: perry_core::uuid_string(thread.id),
                kind: PeekRowKind::Task { working: busy },
                title,
                status,
                brand: None,
            }
        }));
        let perrys = state
            .perrys
            .iter()
            .map(|perry| PeekRow {
                id: perry_core::uuid_string(perry.id),
                kind: PeekRowKind::Perry,
                title: perry.name.clone(),
                status: perry.job.clone(),
                brand: None,
            })
            .collect();
        let suggestions = state
            .suggestions
            .iter()
            .map(|card| PeekRow {
                id: perry_core::uuid_string(card.id),
                kind: PeekRowKind::Suggestion,
                title: card.title.clone(),
                status: card.body.clone(),
                brand: card.source_service_id.clone(),
            })
            .collect();
        choose_peek_rows(needs_you, setup_parked.then(setup_row), tasks, perrys, suggestions)
    }
}

/// `PeekRow.setup`.
pub fn setup_row() -> PeekRow {
    PeekRow {
        id: "perry.setup".into(),
        kind: PeekRowKind::Setup,
        title: "Finish setup".into(),
        status: "Pick up where you left off".into(),
        brand: None,
    }
}

/// `PeekRow.rows(needsYou:setup:tasks:perrys:suggestions:)`: at most two rows,
/// urgent ones first.
pub fn choose_peek_rows(
    needs_you: Option<PeekRow>,
    setup: Option<PeekRow>,
    tasks: Vec<PeekRow>,
    perrys: Vec<PeekRow>,
    suggestions: Vec<PeekRow>,
) -> Vec<PeekRow> {
    let urgent: Vec<PeekRow> = needs_you.into_iter().chain(setup).chain(tasks).take(2).collect();
    if urgent.is_empty() { perrys.into_iter().chain(suggestions).take(2).collect() } else { urgent }
}

fn last_line(text: &str) -> Option<String> {
    text.lines().rfind(|line| !line.trim().is_empty()).map(str::to_owned)
}

fn follow_latest() -> ScrollPosition {
    ScrollPosition { offset: 0.0, follows_latest: true }
}

/// `QueuedFollowUpsView.actionLabel(_:for:)`: a queue button's label names the
/// message, cut to six words and sixty characters.
pub fn action_label(verb: &str, text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let head = words.iter().take(6).copied().collect::<Vec<_>>().join(" ");
    let clipped: String = head.graphemes(true).take(60).collect();
    let truncated = words.len() > 6 || clipped.len() < head.len();
    format!("{verb}: {clipped}{}", if truncated { "…" } else { "" })
}

fn target_row(target: &ScreenTargetHint) -> TargetHint {
    TargetHint {
        bundle_id: target.bundle_id.clone(),
        process_id: target.process_id,
        window_id: target.window_id,
        window_title: target.window_title.clone(),
    }
}

fn waiting_row(input: &WaitingInput) -> WaitingInputRow {
    WaitingInputRow { id: input.id, text: input.text.clone(), received_at: input.received_at.unix() }
}

fn thread_row(state: &HomeState, thread: &PerryThread) -> ThreadRow {
    ThreadRow {
        id: thread.id,
        title: thread.title.clone(),
        created_at: thread.created_at.unix(),
        updated_at: thread.updated_at.unix(),
        perry_id: thread.perry_id.clone(),
        source_service_id: thread.source_service_id.clone(),
        waiting_inputs: thread.waiting_inputs.iter().flatten().map(waiting_row).collect(),
        draft: state.draft(thread),
        displayed_turns: state
            .displayed_turns(thread)
            .into_iter()
            .map(|turn| perry_contract::state::home::Turn {
                answer_parts: answer_parts(&turn.answer),
                question: turn.question,
                answer: turn.answer,
                at: turn.at.unix(),
            })
            .collect(),
        is_busy: state.is_busy(thread.id),
    }
}

/// `ConversationAnswer.parts`: prose, and fenced code that gets a copy button.
pub fn answer_parts(source: &str) -> Vec<AnswerPart> {
    let mut parts = Vec::new();
    let mut prose: Vec<&str> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    let flush = |prose: &mut Vec<&str>, parts: &mut Vec<AnswerPart>| {
        let joined = prose.join("\n");
        let joined = perry_core::text::trim(&joined);
        if !joined.is_empty() {
            parts.push(AnswerPart::Text { text: joined.to_owned() });
        }
        prose.clear();
    };
    for line in source.split('\n') {
        if line.trim_matches(|c: char| c.is_whitespace() && c != '\n').starts_with("```") {
            match code.take() {
                Some(open) => parts.push(AnswerPart::Code { code: open.join("\n") }),
                None => {
                    flush(&mut prose, &mut parts);
                    code = Some(Vec::new());
                }
            }
        } else if let Some(open) = &mut code {
            open.push(line);
        } else {
            prose.push(line);
        }
    }
    if let Some(open) = code {
        parts.push(AnswerPart::Code { code: open.join("\n") });
    }
    flush(&mut prose, &mut parts);
    parts
}
