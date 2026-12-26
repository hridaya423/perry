//! `BackgroundTaskController`: tasks Perry runs out of sight, at most three at a time, with
//! pause, resume, cancel, discard, workspace approvals and undo.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};
use perry_brain::model_types::{ModelContentPart, ToolCall};
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_brain::tools::tool_host::ToolHostError;
use perry_contract::state::background_tasks::{BackgroundTasksSlice, RecoveryNotice, TaskRow};
use perry_core::date::Date;
use perry_core::task_id::TaskId;
use perry_core::transcript_store::{TranscriptEntry, TranscriptStore};
use perry_drivers::models::screen::{BackgroundTaskResource, ScreenWorkerScope};
use perry_guide::resumable_task_runner::{ResumableTaskRunner, WorkspaceTaskProgress};
use perry_guide::task_coordinator::TaskCoordinator;
use perry_guide::task_error::TaskError;
use perry_guide::task_notification::{Notifying, TaskNotification, TaskNotificationKind};
use perry_guide::task_plan::{AgentTaskPlan, TaskPlan};
use perry_guide::task_record::{TaskLifecycleState, TaskRecord};
use perry_guide::workspace_run_journal::WorkspaceRunJournal;
use perry_guide::workspace_undo::WorkspaceUndoEngine;
use perry_runtimes::CancellationToken;
use perry_runtimes::do_supervisor::DoOutcome;
use perry_runtimes::execution_plan::Operation;
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::WorkspaceFileRuntime;
use perry_runtimes::workspace_path::PathStyle;
use tokio::time::Instant;
use uuid::Uuid;

use crate::agent::approval::ToolApprovalPresenter;
use crate::agent::coordinator::{AgentCoordinator, RunKind, do_outcome};
use crate::agent::worker_lease::ScreenWorkers;
use crate::background::context_store::{BackgroundTaskContextStore, BackgroundTaskMetadata};
use crate::background::control_scope::{BackgroundTaskControlScope, DrainTimedOut};
use crate::background::launch_gate::{BackgroundTaskLaunchGate, BackgroundTaskLaunchLease};
use crate::background::recovery_notice::BackgroundTaskRecoveryNotice;

const MAXIMUM_CONCURRENT_TASKS: usize = 3;
const JOIN_TIMEOUT: Duration = Duration::from_millis(500);

pub fn undo_goal(goal: &str) -> String {
    if let Some(inner) = goal.strip_prefix("Undo “").and_then(|rest| rest.strip_suffix('”')) {
        return inner.to_owned();
    }
    format!("Undo “{goal}”")
}

/// `approvalReason(for:)`.
pub fn approval_reason(call: &ToolCall) -> String {
    let headline = ToolApprovalPresenter::headline(call, None);
    let question: String = {
        let mut characters = headline.chars();
        characters.next_back();
        characters.collect()
    };
    let title = if headline == "Approve this step?" {
        call.name.clone()
    } else {
        let mut characters = question.chars();
        match characters.next() {
            Some(first) => first.to_lowercase().collect::<String>() + characters.as_str(),
            None => String::new(),
        }
    };
    format!("Needs your OK to {title}. Run it again in front of you to approve it.")
}

/// `AgentRunTally`: what an unattended agent run did, for its outcome and history.
#[derive(Default)]
pub struct AgentRunTally {
    calls: HashMap<String, ToolCall>,
    pub actions: Vec<String>,
    denied_call: Option<ToolCall>,
    last_failure: Option<(ToolCall, String)>,
}

impl AgentRunTally {
    pub fn record(&mut self, event: &AgentLoopEvent, is_read_only: impl Fn(&str) -> bool) {
        match event {
            AgentLoopEvent::ToolCallStarted(call) => {
                self.calls.insert(call.id.clone(), call.clone());
            }
            AgentLoopEvent::ToolCallFinished(finished) => {
                let Some(call) = self.calls.get(&finished.call_id).cloned() else { return };
                if finished.is_error {
                    let first = finished.content.iter().find_map(|part| match part {
                        ModelContentPart::Text(text) => Some(text.split(['\n', '\r']).next().unwrap_or("").to_owned()),
                        _ => None,
                    });
                    if first.as_deref() == Some(&ToolHostError::ApprovalDenied { name: call.name.clone() }.to_string())
                    {
                        self.denied_call.get_or_insert(call);
                    } else if !is_read_only(&call.name) {
                        self.last_failure = Some((call, first.unwrap_or_else(|| "the action failed".into())));
                    }
                } else if !is_read_only(&call.name) {
                    self.actions.push(call.name.clone());
                    self.last_failure = None;
                }
            }
            _ => {}
        }
    }

    pub fn outcome(&self, finish: &AgentFinish) -> DoOutcome {
        let mut resolved = do_outcome(finish, 0);
        if *finish == AgentFinish::Completed {
            if let Some(denied) = &self.denied_call {
                resolved = DoOutcome::Blocked { reason: approval_reason(denied) };
            } else if let Some((call, reason)) = &self.last_failure {
                resolved = DoOutcome::Failed { step_summary: call.name.clone(), reason: reason.clone() };
            }
        }
        resolved
    }
}

/// The calls the controller makes into the rest of the app.
#[derive(Clone)]
pub struct Hooks {
    pub set_status: Rc<dyn Fn(&str)>,
    pub is_erasure_in_progress: Rc<dyn Fn() -> bool>,
    pub request_onboarding: Rc<dyn Fn()>,
    pub finished: Rc<dyn Fn(&str)>,
    pub status_counts_changed: Rc<dyn Fn(usize, usize, usize)>,
    /// Called after every change to what the `background_tasks` slice shows.
    pub changed: Rc<dyn Fn()>,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            set_status: Rc::new(|_| {}),
            is_erasure_in_progress: Rc::new(|| false),
            request_onboarding: Rc::new(|| {}),
            finished: Rc::new(|_| {}),
            status_counts_changed: Rc::new(|_, _, _| {}),
            changed: Rc::new(|| {}),
        }
    }
}

pub struct BackgroundServices {
    pub workers: Arc<dyn ScreenWorkers>,
    pub coordinator: Arc<TaskCoordinator>,
    pub runner: Arc<ResumableTaskRunner>,
    pub context_store: Rc<BackgroundTaskContextStore>,
    pub transcripts: Arc<Mutex<TranscriptStore>>,
    pub notifier: Arc<dyn Notifying>,
    pub agent_coordinator: AgentCoordinator,
    /// The override for where task workspaces live; `None` uses `workspace_scope_root`.
    pub storage_directory: Rc<dyn Fn() -> Option<PathBuf>>,
    /// `WorkspaceScope.root`.
    pub workspace_scope_root: crate::tasks::foreground::WorkspaceRoot,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Setup,
    Launch,
    Run,
}

#[derive(Clone)]
struct Handle {
    generation: Uuid,
    token: CancellationToken,
    done: Shared<LocalBoxFuture<'static, ()>>,
}

#[derive(Default, Clone)]
struct Handles {
    setup: Option<Handle>,
    launch: Option<Handle>,
    run: Option<Handle>,
}

impl Handles {
    fn slot(&mut self, slot: Slot) -> &mut Option<Handle> {
        match slot {
            Slot::Setup => &mut self.setup,
            Slot::Launch => &mut self.launch,
            Slot::Run => &mut self.run,
        }
    }

    fn all(&self) -> Vec<Handle> {
        [&self.setup, &self.launch, &self.run].into_iter().flatten().cloned().collect()
    }
}

#[derive(Default)]
struct State {
    owned: HashMap<TaskId, Handles>,
    launch_gate: BackgroundTaskLaunchGate,
    messages: HashMap<TaskId, String>,
    records: Vec<TaskRecord>,
    persistence_error: Option<String>,
    running_count: usize,
    undoing_ids: BTreeSet<TaskId>,
}

struct Inner {
    services: BackgroundServices,
    hooks: Hooks,
    scope: BackgroundTaskControlScope,
    state: RefCell<State>,
    trash: RefCell<Option<PathBuf>>,
}

/// Main actor only. Clones share one controller.
#[derive(Clone)]
pub struct BackgroundTaskController {
    inner: Rc<Inner>,
}

fn sentence(text: &str) -> String {
    if text.ends_with('.') { text.to_owned() } else { format!("{text}.") }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

impl BackgroundTaskController {
    pub fn new(services: BackgroundServices, hooks: Hooks) -> Self {
        Self {
            inner: Rc::new(Inner {
                services,
                hooks,
                scope: BackgroundTaskControlScope::default(),
                state: RefCell::new(State::default()),
                trash: RefCell::new(None),
            }),
        }
    }

    pub fn set_trash(&self, trash: Option<PathBuf>) {
        *self.inner.trash.borrow_mut() = trash;
    }

    fn changed(&self) {
        (self.inner.hooks.changed)();
    }

    fn set_message(&self, id: &TaskId, message: Option<String>) {
        match message {
            Some(message) => self.inner.state.borrow_mut().messages.insert(id.clone(), message),
            None => self.inner.state.borrow_mut().messages.remove(id),
        };
        self.changed();
    }

    fn set_status(&self, text: &str) {
        (self.inner.hooks.set_status)(text);
    }

    fn erasing(&self) -> bool {
        (self.inner.hooks.is_erasure_in_progress)()
    }

    pub fn accepts_controls(&self) -> bool {
        self.inner.scope.accepts_controls()
    }

    pub fn has_running_tasks(&self) -> bool {
        self.run_count() > 0
    }

    fn run_count(&self) -> usize {
        self.inner.state.borrow().owned.values().filter(|handles| handles.run.is_some()).count()
    }

    fn can_start_work(&self) -> bool {
        self.inner.scope.accepts_controls() && !self.erasing()
    }

    pub fn records(&self) -> Vec<TaskRecord> {
        self.inner.state.borrow().records.clone()
    }

    pub fn persistence_error(&self) -> Option<String> {
        self.inner.state.borrow().persistence_error.clone()
    }

    pub fn running_count(&self) -> usize {
        self.inner.state.borrow().running_count
    }

    pub fn is_running(&self, id: &TaskId) -> bool {
        self.inner.state.borrow().owned.contains_key(id)
    }

    pub fn message(&self, id: &TaskId) -> Option<String> {
        self.inner.state.borrow().messages.get(id).cloned()
    }

    pub fn is_undoing(&self, id: &TaskId) -> bool {
        self.inner.state.borrow().undoing_ids.contains(id)
    }

    /// Spawns `body` in `slot` for `id`, with a token its owner's cancel trips.
    fn spawn_owned<F>(&self, id: &TaskId, slot: Slot, body: impl FnOnce(CancellationToken) -> F) -> Handle
    where
        F: std::future::Future<Output = ()> + 'static,
    {
        let token = CancellationToken::new();
        let generation = Uuid::new_v4();
        let work = body(token.clone());
        let this = self.clone();
        let owner = id.clone();
        let join = tokio::task::spawn_local(async move {
            work.await;
            this.clear_handle(&owner, slot, generation);
        });
        let handle = Handle {
            generation,
            token,
            done: async move {
                let _ = join.await;
            }
            .boxed_local()
            .shared(),
        };
        self.inner.state.borrow_mut().owned.entry(id.clone()).or_default().slot(slot).replace(handle.clone());
        handle
    }

    fn clear_handle(&self, id: &TaskId, slot: Slot, generation: Uuid) {
        let mut state = self.inner.state.borrow_mut();
        let Some(handles) = state.owned.get_mut(id) else { return };
        if handles.slot(slot).as_ref().is_some_and(|handle| handle.generation == generation) {
            *handles.slot(slot) = None;
        }
        if handles.all().is_empty() {
            state.owned.remove(id);
        }
    }

    pub fn undoable_descriptions(&self, record: &TaskRecord) -> Vec<String> {
        let (Some(workspace), Some(journal)) = (self.undo_workspace(record), &record.workspace_journal) else {
            return Vec::new();
        };
        let engine = WorkspaceUndoEngine::new(&workspace, None);
        journal.completed.iter().rev().filter_map(|completed| engine.inverse_description(&completed.receipt)).collect()
    }

    fn undo_workspace(&self, record: &TaskRecord) -> Option<PathBuf> {
        if !record.is_terminal() || self.is_running(&record.id) {
            return None;
        }
        let plan = record.executable_plan()?;
        plan.actions().iter().find_map(|action| match &action.operation {
            Operation::Transform { workspace, .. } => workspace.to_native(PathStyle::NATIVE),
            _ => None,
        })
    }

    pub fn undo_workspace_changes(&self, record: &TaskRecord) {
        if !self.inner.scope.accepts_controls() || self.is_undoing(&record.id) {
            return;
        }
        let (Some(workspace), Some(journal)) = (self.undo_workspace(record), record.workspace_journal.clone()) else {
            return;
        };
        if journal.completed.is_empty() {
            return;
        }
        let receipts: Vec<_> = journal.completed.iter().map(|completed| completed.receipt.clone()).collect();
        self.inner.state.borrow_mut().undoing_ids.insert(record.id.clone());
        self.changed();
        let this = self.clone();
        let undo_id = record.id.clone();
        let record = record.clone();
        let admitted = self.inner.scope.start(async move {
            let trash = this.inner.trash.borrow().clone();
            let engine = WorkspaceUndoEngine::new(&workspace, trash.as_deref());
            let message = match engine.inverse_plan(&receipts, &undo_goal(record.goal()), None) {
                Ok(plan) => {
                    let trash_url = trash.as_deref().map(|trash| FileUrl::from_native(trash, true));
                    let journal = WorkspaceRunJournal::new(
                        plan.clone(),
                        &FileUrl::from_native(&workspace, true),
                        this.inner.services.coordinator.clone(),
                        trash_url.as_ref(),
                    );
                    let cancel = CancellationToken::new();
                    let mut undone = 0;
                    let mut stopped = None;
                    for action in plan.actions() {
                        match journal.perform(action, &cancel).await {
                            Ok(_) => undone += 1,
                            Err(error) => {
                                stopped = Some(error.localized_description());
                                break;
                            }
                        }
                    }
                    journal.settle();
                    match stopped {
                        Some(stopped) if undone == 0 => format!("Nothing was undone. {stopped}"),
                        Some(stopped) => format!("Undid {undone} change{}, then stopped: {stopped}", plural(undone)),
                        None => format!("Undid {undone} change{}.", plural(undone)),
                    }
                }
                Err(error) => format!("Nothing was undone. {error}"),
            };
            this.set_message(&record.id, Some(message));
            this.inner.state.borrow_mut().undoing_ids.remove(&record.id);
            this.reload_records();
        });
        if !admitted {
            self.inner.state.borrow_mut().undoing_ids.remove(&undo_id);
            self.changed();
        }
    }

    pub fn refresh_records(&self) {
        let this = self.clone();
        tokio::task::spawn_local(async move { this.reload_records() });
    }

    pub fn reload_records(&self) {
        let services = &self.inner.services;
        let records = services.runner.records();
        let persistence_error = services.coordinator.last_persistence_error().map(|error| error.to_string());
        if let Some(issue) = &persistence_error {
            self.set_status(issue);
        }
        let metadata = services.context_store.snapshot();
        let run_count = self.run_count();
        {
            let mut state = self.inner.state.borrow_mut();
            state.persistence_error = persistence_error;
            state.records = records.clone();
            state.running_count = run_count;
            let live: HashSet<TaskId> = records.iter().map(|record| record.id.clone()).collect();
            state.messages.retain(|id, _| live.contains(id));
            for record in &records {
                if !state.messages.contains_key(&record.id)
                    && let Some(summary) =
                        metadata.get(&record.id).and_then(|metadata| metadata.runtime_routing_summary.clone())
                {
                    state.messages.insert(record.id.clone(), summary);
                }
            }
        }
        self.changed();
        (self.inner.hooks.status_counts_changed)(
            records.len(),
            records.iter().filter(|record| !record.is_terminal()).count(),
            self.awaiting_approval_count(),
        );
    }

    pub fn awaiting_approval_count(&self) -> usize {
        self.inner.state.borrow().records.iter().filter(|record| record.workspace_action_to_approve().is_some()).count()
    }

    pub fn recover_interrupted_and_start_queued(&self) {
        if let Err(error) = self.inner.services.coordinator.recover_interrupted_runs() {
            self.set_status(&format!("Background-task recovery failed: {}", error.localized_description()));
            self.reload_records();
            return;
        }
        self.reload_records();
        self.start_queued_tasks();
    }

    pub fn queue(&self, goal: &str) {
        self.queue_with_receipt(goal, None);
    }

    pub(crate) fn queue_with_receipt(&self, goal: &str, queued: Option<tokio::sync::oneshot::Sender<()>>) {
        if self.erasing() {
            self.set_status("I’m finishing a data erase.");
            return;
        }
        if !self.inner.scope.accepts_controls() {
            return;
        }
        let trimmed = goal.trim().to_owned();
        if trimmed.is_empty() {
            self.set_status("Tell Perry what the background task should do.");
            return;
        }
        let id = TaskId::random();
        let this = self.clone();
        let task_id = id.clone();
        self.spawn_owned(&id, Slot::Setup, move |token| async move {
            let services = &this.inner.services;
            let created = services
                .coordinator
                .enqueue_agent(AgentTaskPlan::new(trimmed.clone(), Uuid::new_v4()), task_id.clone())
                .map_err(|error| error.localized_description())
                .and_then(|record| {
                    services
                        .context_store
                        .save(BackgroundTaskMetadata::routed("Perry agent"), &task_id)
                        .map(|()| record)
                });
            match created {
                Ok(record) => {
                    if token.is_cancelled() || this.erasing() || !this.inner.scope.accepts_controls() {
                        if let Err(error) = this.rollback_creation(&task_id) {
                            this.set_status(&format!("Couldn’t clean up the cancelled background task: {error}"));
                        }
                        return;
                    }
                    this.start(&record, None);
                    if let Some(queued) = queued {
                        let _ = queued.send(());
                    }
                    this.set_status(&format!("Queued {trimmed} as a background task."));
                    this.refresh_records();
                }
                Err(failure) => match this.rollback_creation(&task_id) {
                    Ok(()) => this.set_status(&format!("Couldn’t queue the background task: {failure}")),
                    Err(error) => this
                        .set_status(&format!("Couldn’t queue the background task: {failure}. Cleanup failed: {error}")),
                },
            }
        });
    }

    fn rollback_creation(&self, id: &TaskId) -> Result<(), String> {
        let services = &self.inner.services;
        if services.coordinator.record(id).is_some() {
            services.runner.discard(id).map_err(|error| error.localized_description())?;
        }
        if services.context_store.metadata(id).is_some() {
            services.context_store.remove(id)?;
        }
        remove_workspace(id, &self.workspace_root())
    }

    fn visible_record(&self, id: &TaskId) -> Option<TaskRecord> {
        self.inner.state.borrow().records.iter().find(|record| &record.id == id).cloned()
    }

    pub fn pause(&self, id: &TaskId) {
        let Some(record) = self.visible_record(id) else { return };
        if !self.inner.scope.accepts_controls() {
            return;
        }
        self.inner.state.borrow_mut().launch_gate.cancel(id);
        if let TaskPlan::Agent(plan) = &record.plan {
            self.inner.services.agent_coordinator.stop(plan.thread_id);
        }
        self.set_message(id, Some("Pausing at the next safe boundary".into()));
        let this = self.clone();
        let id = id.clone();
        self.inner.scope.start(async move {
            if let Err(error) = this.inner.services.runner.pause(&id) {
                this.set_message(
                    &id,
                    Some(format!("Couldn’t persist the paused state: {}", error.localized_description())),
                );
            }
            this.refresh_records();
        });
    }

    pub fn approve_workspace(&self, record: &TaskRecord) {
        if !self.inner.scope.accepts_controls() || self.erasing() || record.workspace_action_to_approve().is_none() {
            return;
        }
        let this = self.clone();
        let record = record.clone();
        self.inner.scope.start(async move {
            let coordinator = this.inner.services.coordinator.clone();
            match coordinator.approve_workspace_action(&record.id, record.revision, &CancellationToken::new()).await {
                Ok(prepared) => {
                    if this.inner.scope.accepts_controls() && !this.erasing() {
                        this.start(&prepared, None);
                    }
                }
                Err(error) => {
                    let message = match coordinator.record(&record.id) {
                        Some(current) if current.revision != record.revision => {
                            "That approval request is no longer current".to_owned()
                        }
                        _ => format!(
                            "Approval was not applied: {}. Review the current task and try again.",
                            error.localized_description()
                        ),
                    };
                    this.set_message(&record.id, Some(message));
                }
            }
            this.reload_records();
        });
    }

    pub fn approve(&self, id: &TaskId, expected_action_id: &str, expected_revision: Uuid) {
        let Some(record) = self.visible_record(id).filter(|record| record.revision == expected_revision) else {
            self.set_message(id, Some("That approval request is no longer current".into()));
            return;
        };
        if record.workspace_action_to_approve().map(|action| action.id.raw_value()) == Some(expected_action_id) {
            self.approve_workspace(&record);
            return;
        }
        self.set_message(id, Some("That approval request is no longer current".into()));
    }

    pub fn deny(&self, id: &TaskId, expected_revision: Uuid) {
        if self.visible_record(id).map(|record| record.revision) != Some(expected_revision) {
            self.set_message(id, Some("That approval request is no longer current".into()));
            return;
        }
        self.cancel(id, Some(expected_revision));
    }

    pub fn resume(&self, id: &TaskId) {
        if !self.inner.scope.accepts_controls() {
            return;
        }
        let Some(visible) = self.visible_record(id) else { return };
        if let Some(message) = BackgroundTaskLaunchGate::blocker(&visible) {
            self.set_message(id, Some(message));
            return;
        }
        let Some(lease) = self.inner.state.borrow_mut().launch_gate.acquire(id) else {
            self.set_message(id, Some("Resume already in progress".into()));
            return;
        };
        let this = self.clone();
        let task_id = id.clone();
        let launch_lease = lease.clone();
        let handle = self.spawn_owned(id, Slot::Launch, move |token| async move {
            let record = this.inner.services.runner.records().into_iter().find(|record| record.id == task_id);
            let current = this.inner.state.borrow().launch_gate.contains(&launch_lease);
            let Some(record) = record.filter(|_| current && !token.is_cancelled() && this.can_start_work()) else {
                this.inner.state.borrow_mut().launch_gate.release(&launch_lease);
                return;
            };
            if let Some(message) = BackgroundTaskLaunchGate::blocker(&record) {
                this.set_message(&task_id, Some(message));
                this.inner.state.borrow_mut().launch_gate.release(&launch_lease);
                return;
            }
            if !this.start(&record, Some(launch_lease.clone())) {
                this.inner.state.borrow_mut().launch_gate.release(&launch_lease);
                return;
            }
            this.refresh_records();
        });
        let done = handle.done.clone();
        if !self.inner.scope.start(done) {
            handle.token.cancel();
            self.inner.state.borrow_mut().launch_gate.release(&lease);
        }
    }

    pub fn can_resume(&self, record: &TaskRecord) -> bool {
        (record.can_resume_workspace_task() || record.can_resume_agent_task())
            && !record.checkpoint.is_awaiting_approval()
            && !self.is_running(&record.id)
    }

    pub fn resume_all(&self) {
        let ids: Vec<TaskId> =
            self.records().into_iter().filter(|record| self.can_resume(record)).map(|record| record.id).collect();
        for id in ids {
            self.resume(&id);
        }
    }

    pub fn cancel(&self, id: &TaskId, expected_revision: Option<Uuid>) {
        let has_setup = self.inner.state.borrow().owned.get(id).is_some_and(|handles| handles.setup.is_some());
        if !has_setup && self.visible_record(id).is_none() {
            return;
        }
        if !self.inner.scope.accepts_controls() {
            return;
        }
        if expected_revision.is_none() {
            let setup = self.inner.state.borrow().owned.get(id).and_then(|handles| handles.setup.clone());
            if let Some(setup) = setup {
                setup.token.cancel();
            }
        }
        self.set_message(id, Some("Stopping".into()));
        let this = self.clone();
        let id = id.clone();
        self.inner.scope.start(async move { this.finish_cancel(&id, expected_revision).await });
    }

    async fn finish_cancel(&self, id: &TaskId, expected_revision: Option<Uuid>) {
        let services = &self.inner.services;
        let is_terminal = || services.coordinator.record(id).is_none_or(|record| record.is_terminal());
        if let Err(error) = services.runner.cancel(id, expected_revision) {
            if is_terminal() {
                self.cancel_owned_work(id);
                self.wait_for_ownership_to_end(id).await;
                self.refresh_records();
                return;
            }
            self.set_message(id, Some(format!("Couldn’t persist cancellation: {}", error.localized_description())));
            self.refresh_records();
            return;
        }
        self.cancel_owned_work(id);
        if !self.wait_for_ownership_to_end(id).await {
            self.refresh_records();
            return;
        }
        let Some(current) = services.coordinator.record(id) else {
            self.refresh_records();
            return;
        };
        if current.can_report_workspace_task() {
            match services.coordinator.queue_workspace_report(id, current.revision) {
                Ok(report) => {
                    self.start(&report, None);
                }
                Err(error) => self.set_message(
                    id,
                    Some(format!("Couldn’t queue the verified report: {}", error.localized_description())),
                ),
            }
            self.refresh_records();
            return;
        }
        match services.coordinator.finish_cancellation(&current.id, "user cancelled the task", Some(current.revision)) {
            Ok(outcome) => {
                let metadata = services.context_store.metadata(id);
                self.handle_outcome(&current, metadata.as_ref(), Some(outcome), None);
            }
            Err(error) => {
                if is_terminal() {
                    self.refresh_records();
                    return;
                }
                self.set_message(id, Some(format!("Couldn’t finish cancellation: {}", error.localized_description())));
            }
        }
        self.refresh_records();
    }

    fn cancel_owned_work(&self, id: &TaskId) {
        let handles = {
            let mut state = self.inner.state.borrow_mut();
            state.launch_gate.cancel(id);
            state.owned.get(id).map(Handles::all).unwrap_or_default()
        };
        for handle in handles {
            handle.token.cancel();
        }
    }

    async fn wait_for_ownership_to_end(&self, id: &TaskId) -> bool {
        let deadline = Instant::now() + JOIN_TIMEOUT;
        while self.is_running(id) {
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep_until(deadline.min(Instant::now() + Duration::from_millis(5))).await;
        }
        true
    }

    pub fn discard(&self, id: &TaskId) {
        if self.inner.state.borrow().owned.get(id).is_some_and(|handles| handles.run.is_some()) {
            return;
        }
        if !self.inner.scope.accepts_controls() {
            return;
        }
        self.inner.state.borrow_mut().launch_gate.cancel(id);
        let this = self.clone();
        let id = id.clone();
        self.inner.scope.start(async move {
            let services = &this.inner.services;
            let removed = services
                .runner
                .discard(&id)
                .map_err(|error| error.localized_description())
                .and_then(|()| remove_workspace(&id, &this.workspace_root()));
            if let Err(error) = removed {
                this.set_message(&id, Some(format!("Couldn’t discard task: {error}")));
                return;
            }
            if let Err(error) = services.context_store.remove(&id) {
                this.set_message(&id, Some(format!("Task removed, but cleanup failed: {error}")));
                return;
            }
            this.set_message(&id, None);
            this.refresh_records();
        });
    }

    fn start(&self, record: &TaskRecord, lease: Option<BackgroundTaskLaunchLease>) -> bool {
        if !self.can_start_work()
            || self.inner.state.borrow().owned.get(&record.id).is_some_and(|handles| handles.run.is_some())
        {
            return false;
        }
        match record.plan {
            TaskPlan::Executable(_) => self.start_workspace_task(record, lease),
            TaskPlan::Agent(_) => self.start_agent_task(record, lease),
        }
    }

    fn launch_is_current(&self, lease: Option<&BackgroundTaskLaunchLease>) -> bool {
        lease.is_none_or(|lease| self.inner.state.borrow().launch_gate.contains(lease))
    }

    fn begin_run<F>(&self, record: &TaskRecord, message: &str, body: impl FnOnce(CancellationToken) -> F) -> bool
    where
        F: std::future::Future<Output = ()> + 'static,
    {
        if self.run_count() >= MAXIMUM_CONCURRENT_TASKS {
            self.set_message(&record.id, Some("Queued until another background task finishes".into()));
            return false;
        }
        self.set_message(&record.id, Some(message.into()));
        self.spawn_owned(&record.id, Slot::Run, body);
        self.inner.state.borrow_mut().running_count = self.run_count();
        self.changed();
        true
    }

    fn finish_run(&self, id: &TaskId, lease: Option<&BackgroundTaskLaunchLease>, advance_queue: bool) {
        if let Some(lease) = lease {
            self.inner.state.borrow_mut().launch_gate.release(lease);
        }
        let run = self.inner.state.borrow().owned.get(id).and_then(|handles| handles.run.clone());
        if let Some(run) = run {
            self.clear_handle(id, Slot::Run, run.generation);
        }
        self.reload_records();
        if advance_queue {
            self.start_queued_tasks();
        }
    }

    fn start_workspace_task(&self, record: &TaskRecord, lease: Option<BackgroundTaskLaunchLease>) -> bool {
        let Some(plan) = record.executable_plan().filter(|_| record.can_resume_workspace_task()).cloned() else {
            self.set_message(&record.id, Some("Review the file and approve its creation before running.".into()));
            return false;
        };
        let this = self.clone();
        let record = record.clone();
        let message = "Running approved file task";
        self.begin_run(&record.clone(), message, move |token| async move {
            let services = &this.inner.services;
            let mut reported = false;
            let mut can_advance = true;
            let metadata = services.context_store.metadata(&record.id);
            let started_at = metadata.as_ref().map_or_else(Date::now, |metadata| metadata.created_at);
            let progress: Result<WorkspaceTaskProgress, String> = async {
                if token.is_cancelled() || !this.launch_is_current(lease.as_ref()) || !this.can_start_work() {
                    return Err(perry_guide::task_error::runtime_description(&perry_runtimes::RuntimeError::Cancelled));
                }
                if record.can_report_workspace_task() {
                    this.set_message(&record.id, Some("Saving verified task report".into()));
                    return services
                        .runner
                        .report_workspace_task(&record, &services.transcripts, started_at)
                        .await
                        .map(WorkspaceTaskProgress::Reported)
                        .map_err(|error| error.localized_description());
                }
                let workspace = this.workspace_path(&record.id, metadata.as_ref())?;
                let resources = BTreeSet::from([BackgroundTaskResource::Workspace(workspace.to_string_lossy().into_owned())]);
                let worker = services.workers.acquire(ScreenWorkerScope::Background, resources).await.map_err(|error| error.to_string())?;
                let runtime = WorkspaceFileRuntime::new(&FileUrl::from_native(&workspace, true));
                let result = services.runner.run_workspace_task(&record, &runtime, &services.transcripts, started_at, &token).await;
                services.workers.release(worker).await;
                result.map_err(|error: TaskError| error.localized_description())
            }
            .await;
            match progress {
                Ok(WorkspaceTaskProgress::AwaitingApproval(_)) => {
                    this.set_message(&record.id, Some("Action verified. Review and approve the next action.".into()));
                }
                Ok(WorkspaceTaskProgress::Reported(_)) => {
                    services.runner.take_reported_workspace_outcome(plan.plan_id());
                    this.set_message(&record.id, Some("Report saved to history".into()));
                    if let Err(error) = services.context_store.remove(&record.id) {
                        this.set_message(&record.id, Some(format!("History saved, but metadata cleanup failed: {error}")));
                    }
                }
                Err(error) => {
                    let finished = services.coordinator.record(&record.id).is_none_or(|record| record.is_terminal());
                    if finished && services.runner.take_reported_workspace_outcome(plan.plan_id()).is_some() {
                        reported = true;
                        match services.context_store.remove(&record.id) {
                            Ok(()) => this.set_message(&record.id, Some("Report saved to history".into())),
                            Err(error) => this.set_message(
                                &record.id,
                                Some(format!("History saved, but metadata cleanup failed: {error}")),
                            ),
                        }
                    } else {
                        this.set_message(
                            &record.id,
                            Some(format!("Task stopped: {error}. Review its saved state before retrying.")),
                        );
                    }
                    if !reported
                        && let Some(current) = services.coordinator.record(&record.id)
                        && current.revision == record.revision
                        && (!current.cancellation_requested() || current.can_resume_workspace_task())
                        && let Err(error) = services.coordinator.pause(&record.id, Some(current.revision))
                        && !error.coordinator().is_some_and(|error| error.is_invalid_transition())
                    {
                        can_advance = false;
                        this.set_message(
                            &record.id,
                            Some(format!(
                                "Couldn’t save the paused task: {}. Waiting tasks won’t start until saving works again.",
                                error.localized_description()
                            )),
                        );
                    }
                    if services.coordinator.last_persistence_error().is_some() {
                        can_advance = false;
                    }
                }
            }
            this.finish_run(&record.id, lease.as_ref(), can_advance);
        })
    }

    fn start_agent_task(&self, record: &TaskRecord, lease: Option<BackgroundTaskLaunchLease>) -> bool {
        let Some(plan) = (match &record.plan {
            TaskPlan::Agent(plan) if record.can_resume_agent_task() => Some(plan.clone()),
            _ => None,
        }) else {
            self.set_message(&record.id, Some("This task can’t resume.".into()));
            return false;
        };
        let this = self.clone();
        let record = record.clone();
        self.begin_run(&record.clone(), "Running in the background", move |token| async move {
            let services = &this.inner.services;
            let metadata = services.context_store.metadata(&record.id);
            let mut outcome: Option<DoOutcome> = None;
            let mut ran_actions: Option<Vec<String>> = None;
            let attempt: Result<(), Option<String>> = async {
                if token.is_cancelled() || !this.launch_is_current(lease.as_ref()) || !this.can_start_work() {
                    return Err(None);
                }
                services
                    .coordinator
                    .begin_agent_run(&record.id, record.revision)
                    .map_err(|error| Some(error.localized_description()))?;
                this.refresh_records();
                let agent = services.agent_coordinator.clone();
                let events = agent.run(
                    plan.thread_id,
                    record.goal(),
                    RunKind::Unattended { perry_id: None },
                    Uuid::new_v4(),
                    None,
                    None,
                );
                let tally = RefCell::new(AgentRunTally::default());
                let watcher = this.clone();
                let id = record.id.clone();
                let read_only = agent.clone();
                let run = events.to_end(|event| {
                    tally.borrow_mut().record(event, |name| read_only.tool_is_read_only(name));
                    match event {
                        AgentLoopEvent::ToolCallStarted(call) => {
                            watcher.set_message(&id, Some(format!("Running {}", call.name)))
                        }
                        AgentLoopEvent::ToolCallFinished(finished) if finished.is_error => {
                            watcher.set_message(&id, Some("A tool call failed".into()))
                        }
                        AgentLoopEvent::Note(note) => watcher.set_message(&id, Some(note.clone())),
                        _ => {}
                    }
                });
                let result = tokio::select! {
                    result = run => Some(result),
                    () = token.cancelled() => None,
                };
                let paused = services
                    .coordinator
                    .record(&record.id)
                    .is_some_and(|record| record.state == TaskLifecycleState::Paused);
                let Some(result) = result.filter(|_| !paused && !token.is_cancelled()) else { return Err(None) };
                let tally = tally.into_inner();
                let resolved = tally.outcome(&result.finish);
                ran_actions = Some(tally.actions);
                outcome = Some(
                    services
                        .coordinator
                        .finish(&record.id, resolved)
                        .map_err(|error| Some(error.localized_description()))?,
                );
                Ok(())
            }
            .await;
            if let Err(Some(reason)) = attempt {
                let resolved = DoOutcome::Failed { step_summary: "the agent run".into(), reason };
                outcome = Some(resolved.clone());
                if services.coordinator.record(&record.id).is_some_and(|current| !current.is_terminal()) {
                    let _ = services.coordinator.finish(&record.id, resolved);
                }
            }
            if services
                .coordinator
                .record(&record.id)
                .is_some_and(|current| current.state == TaskLifecycleState::Paused)
            {
                this.set_message(&record.id, Some("Paused. Resume continues the task on the same thread.".into()));
                this.finish_run(&record.id, lease.as_ref(), true);
                return;
            }
            this.handle_outcome(&record, metadata.as_ref(), outcome.clone(), ran_actions);
            if let Some(outcome) = outcome {
                let completed = outcome.is_completed();
                let mut notification = TaskNotification::new(
                    if completed { TaskNotificationKind::Completed } else { TaskNotificationKind::Stopped },
                    if completed { "Background task finished" } else { "Background task stopped" },
                    record.goal(),
                );
                notification.task_id = Some(record.id.clone());
                services.notifier.deliver(notification).await;
            }
            this.finish_run(&record.id, lease.as_ref(), true);
        })
    }

    fn start_queued_tasks(&self) {
        if !self.inner.scope.accepts_controls() || self.run_count() >= MAXIMUM_CONCURRENT_TASKS {
            return;
        }
        let ids: Vec<TaskId> = {
            let state = self.inner.state.borrow();
            state
                .records
                .iter()
                .filter(|record| record.can_start_automatically() || record.can_resume_agent_task())
                .filter(|record| state.owned.get(&record.id).is_none_or(|handles| handles.run.is_none()))
                .map(|record| record.id.clone())
                .collect()
        };
        for id in ids {
            self.resume(&id);
        }
    }

    fn handle_outcome(
        &self,
        record: &TaskRecord,
        metadata: Option<&BackgroundTaskMetadata>,
        reported: Option<DoOutcome>,
        ran_actions: Option<Vec<String>>,
    ) {
        let services = &self.inner.services;
        let outcome = match reported {
            Some(outcome) => outcome,
            None => {
                let Some(current) = services.coordinator.record(&record.id).filter(|current| !current.is_terminal())
                else {
                    self.refresh_records();
                    return;
                };
                if !current.cancellation_requested() {
                    self.set_message(&record.id, Some("Waiting to retry".into()));
                    return;
                }
                match services.coordinator.finish_cancellation(&current.id, "user cancelled the task", None) {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        if services.coordinator.record(&current.id).is_none_or(|record| record.is_terminal()) {
                            self.refresh_records();
                            return;
                        }
                        self.set_message(
                            &record.id,
                            Some(format!("Couldn’t finish cancellation: {}", error.localized_description())),
                        );
                        self.refresh_records();
                        return;
                    }
                }
            }
        };
        let persisted =
            services.runner.records().iter().any(|candidate| candidate.id == record.id && !candidate.is_terminal());
        let cleanup_failure = match &outcome {
            DoOutcome::Completed { .. } => {
                self.set_message(&record.id, Some("Finished".into()));
                "Finished, but cleanup failed"
            }
            DoOutcome::Blocked { reason } => {
                self.set_message(
                    &record.id,
                    Some(if persisted { format!("Paused: {reason}") } else { format!("Stopped: {reason}") }),
                );
                "Stopped, but cleanup failed"
            }
            DoOutcome::Failed { step_summary, reason } => {
                self.set_message(
                    &record.id,
                    Some(if persisted {
                        format!("Paused after {step_summary}: {reason}")
                    } else {
                        format!("Failed at {step_summary}: {reason}")
                    }),
                );
                "Failed, and cleanup also failed"
            }
        };
        if outcome.is_completed() || !persisted {
            self.record_to_transcript(record, metadata, &outcome, ran_actions);
            if let Err(error) = services.context_store.remove(&record.id) {
                self.set_message(&record.id, Some(format!("{cleanup_failure}: {error}")));
            }
        }
        let message =
            self.message(&record.id).map(|message| message.to_lowercase()).unwrap_or_else(|| "updated".into());
        let line = format!("Background task {} {message}.", record.goal());
        self.set_status(&line);
        (self.inner.hooks.finished)(&line);
    }

    fn record_to_transcript(
        &self,
        record: &TaskRecord,
        metadata: Option<&BackgroundTaskMetadata>,
        outcome: &DoOutcome,
        ran_actions: Option<Vec<String>>,
    ) {
        let (summary, step_count) = match outcome {
            DoOutcome::Completed { steps_run } => {
                let count = ran_actions.as_ref().map_or(*steps_run, Vec::len);
                (format!("Finished {count} step{} in the background.", plural(count)), count)
            }
            DoOutcome::Blocked { reason } => {
                (format!("Stopped safely in the background: {}", sentence(reason)), record.checkpoint.next_step_index)
            }
            DoOutcome::Failed { step_summary, reason } => (
                format!("Stopped in the background at {step_summary}: {}", sentence(reason)),
                record.checkpoint.next_step_index,
            ),
        };
        let steps =
            ran_actions.unwrap_or_else(|| record.plan.action_summaries().into_iter().take(step_count).collect());
        let entry = TranscriptEntry {
            id: Uuid::new_v4(),
            session_id: Uuid::new_v4(),
            request: record.goal().to_owned(),
            app_bundle_id: metadata.and_then(|metadata| metadata.target_app_bundle_id.clone()),
            summary,
            outcome: outcome.transcript_outcome(),
            started_at: metadata.map_or_else(Date::now, |metadata| metadata.created_at),
            finished_at: Date::now(),
            steps,
            verified: None,
            provider_route: None,
        };
        self.inner.services.transcripts.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).append(entry);
    }

    fn workspace_path(&self, id: &TaskId, metadata: Option<&BackgroundTaskMetadata>) -> Result<PathBuf, String> {
        let root = standardized(&self.workspace_root());
        if let Some(path) = metadata.and_then(|metadata| metadata.workspace_path.as_deref()) {
            let candidate = standardized(Path::new(path));
            if candidate == root || candidate.starts_with(&root) {
                std::fs::create_dir_all(&candidate).map_err(|error| error.to_string())?;
                return Ok(candidate);
            }
        }
        let directory = self.workspace_root().join(id.raw_value());
        std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        Ok(directory)
    }

    pub fn workspace_root(&self) -> PathBuf {
        match (self.inner.services.storage_directory)() {
            Some(directory) => directory.join("BackgroundWorkspaces"),
            None => (self.inner.services.workspace_scope_root)().join("BackgroundTasks"),
        }
    }

    pub fn close_controls(&self) {
        self.inner.scope.close();
    }

    pub fn reopen_controls(&self) {
        self.inner.scope.reopen();
    }

    pub async fn pause_all_owned_for_worker_stop(&self) -> Result<(), String> {
        self.inner.scope.close_and_drain().await.map_err(|DrainTimedOut| DrainTimedOut.to_string())?;
        let services = &self.inner.services;
        for record in services.runner.records() {
            if !self.is_running(&record.id) || record.is_terminal() || record.cancellation_requested() {
                continue;
            }
            if let Err(error) = services.coordinator.pause(&record.id, None) {
                match services.coordinator.record(&record.id) {
                    None => continue,
                    Some(current) if current.cancellation_requested() => continue,
                    Some(_) => return Err(error.localized_description()),
                }
            }
        }
        self.cancel_every_handle();
        Ok(())
    }

    fn cancel_every_handle(&self) {
        let handles: Vec<Handle> = self.inner.state.borrow().owned.values().flat_map(Handles::all).collect();
        for handle in handles {
            handle.token.cancel();
        }
    }

    pub fn cancel_all_owned(&self) {
        self.cancel_every_handle();
        self.inner.state.borrow_mut().launch_gate.cancel_all();
    }

    pub async fn join_all(&self) {
        let handles: Vec<Handle> = self.inner.state.borrow().owned.values().flat_map(Handles::all).collect();
        for handle in handles {
            handle.done.await;
        }
    }

    pub fn reset_tasks(&self) {
        let mut state = self.inner.state.borrow_mut();
        state.owned.clear();
        state.running_count = 0;
        drop(state);
        self.changed();
    }

    /// The `background_tasks` slice.
    pub fn slice(&self) -> BackgroundTasksSlice {
        let records = self.records();
        let rows = records
            .iter()
            .map(|record| {
                let recovery = row_recovery(record, self.is_running(&record.id));
                TaskRow {
                    id: record.id.raw_value().to_owned(),
                    goal: record.goal().to_owned(),
                    revision: record.revision,
                    is_running: self.is_running(&record.id),
                    message: self.message(&record.id),
                    undoable_descriptions: self.undoable_descriptions(record),
                    is_undoing: self.is_undoing(&record.id),
                    can_resume: self.can_resume(record),
                    file_to_approve: record.file_to_approve().map(Into::into),
                    state: record.state.raw_value().to_owned(),
                    step: task_step(record),
                    needs_ok: needs_ok(record, recovery.is_some()),
                    recovery,
                }
            })
            .collect();
        let state = self.inner.state.borrow();
        BackgroundTasksSlice {
            records: rows,
            persistence_error: state.persistence_error.clone(),
            running_count: state.running_count as i64,
            undoing_ids: state.undoing_ids.iter().map(|id| id.raw_value().to_owned()).collect(),
        }
    }
}

pub fn task_step(record: &TaskRecord) -> Option<(i64, i64)> {
    let count = record.plan.action_count();
    match record.plan {
        TaskPlan::Agent(_) => None,
        TaskPlan::Executable(_) => {
            Some(((record.checkpoint.next_step_index + 1).min(count.max(1)) as i64, count as i64))
        }
    }
}

pub fn needs_ok(record: &TaskRecord, recovery_shown: bool) -> Option<String> {
    if recovery_shown || !record.checkpoint.is_awaiting_approval() {
        return None;
    }
    record.plan.action_summaries().into_iter().nth(record.checkpoint.next_step_index)
}

pub fn row_recovery(record: &TaskRecord, is_running: bool) -> Option<RecoveryNotice> {
    BackgroundTaskRecoveryNotice::new(record, is_running)
        .map(|notice| RecoveryNotice { title: notice.title().to_owned(), message: notice.message().to_owned() })
}

fn standardized(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                result.pop();
            }
            other => result.push(other),
        }
    }
    result
}

/// `removeWorkspace(for:root:)`: deletes only the task's own directory directly under `root`.
pub fn remove_workspace(id: &TaskId, root: &Path) -> Result<(), String> {
    let root = standardized(root);
    let workspace = standardized(&root.join(id.raw_value()));
    if workspace.parent() != Some(root.as_path()) {
        return Err("task workspace escaped its root".into());
    }
    if !workspace.exists() {
        return Ok(());
    }
    std::fs::remove_dir_all(&workspace).map_err(|error| error.to_string())
}
