//! `GuideWorkerSession`: one guide's scope, its engine, its tasks and its finalization.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};
use perry_brain::tools::agent_loop::AgentFinish;
use perry_core::date::Date;
use perry_core::transcript_store::{TranscriptEntry, TranscriptOutcome};
use perry_guide::guide_engine::GuideEngine;
use perry_guide::memory_store::{Category, MemoryRecord};
use perry_runtimes::CancellationToken;
use tokio::sync::watch;
use uuid::Uuid;

use crate::guide::tree_reader::ScreenGuideTargetStore;
use crate::session::controller::GuideSessionState;

#[derive(Debug, Clone, PartialEq)]
pub struct GuideFinalizationRequest {
    pub id: Uuid,
    pub goal: String,
    pub started_at: Date,
    pub steps: Vec<String>,
    pub outcome: TranscriptOutcome,
    pub summary: String,
    pub app_bundle_id: Option<String>,
}

impl GuideFinalizationRequest {
    pub fn new(guide: &GuideSessionState, outcome: TranscriptOutcome, summary: &str) -> Self {
        Self {
            id: guide.id,
            goal: guide.goal.clone(),
            started_at: guide.started_at,
            steps: guide.steps.clone(),
            outcome,
            summary: summary.to_owned(),
            app_bundle_id: guide.app_bundle_id.clone(),
        }
    }

    pub fn transcript_entry(&self) -> TranscriptEntry {
        TranscriptEntry {
            id: self.id,
            session_id: self.id,
            request: self.goal.clone(),
            app_bundle_id: self.app_bundle_id.clone(),
            summary: self.summary.clone(),
            outcome: self.outcome,
            started_at: self.started_at,
            finished_at: Date::now(),
            steps: self.steps.clone(),
            verified: None,
            provider_route: None,
        }
    }

    pub fn workflow_memory(&self) -> Option<MemoryRecord> {
        if self.outcome != TranscriptOutcome::Completed || self.steps.is_empty() {
            return None;
        }
        let mut record = MemoryRecord::new(Category::AppWorkflow, format!("{}: {}", self.goal, self.steps.join(" → ")));
        record.app_bundle_id = self.app_bundle_id.clone();
        Some(record)
    }

    pub fn agent_finish(&self) -> AgentFinish {
        match self.outcome {
            TranscriptOutcome::Completed => AgentFinish::Completed,
            TranscriptOutcome::Stopped => AgentFinish::Interrupted,
            TranscriptOutcome::Failed => AgentFinish::Failed(self.summary.clone()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    Action,
    Repoint,
    Finish,
    Presentation,
}

pub type Task = Shared<LocalBoxFuture<'static, ()>>;

struct Running {
    token: Uuid,
    cancel: CancellationToken,
    done: Task,
}

pub struct GuideWorkerSession {
    pub id: Uuid,
    pub target_store: Arc<ScreenGuideTargetStore>,
    finished: watch::Sender<bool>,
    engine: RefCell<Option<Arc<GuideEngine>>>,
    pub scope_task: RefCell<Option<Task>>,
    pub finalization_task: RefCell<Option<Task>>,
    pub conversation_outcome: RefCell<Option<(String, AgentFinish)>>,
    pub saved_outcome: RefCell<Option<AgentFinish>>,
    pub takeover_requested: Cell<bool>,
    pub worker_body_active: Cell<bool>,
    pub is_finished: Cell<bool>,
    pending_finalization: RefCell<Option<GuideFinalizationRequest>>,
    finalization_suppressed: Cell<bool>,
    admission_open: Cell<bool>,
    tasks: Rc<RefCell<HashMap<Slot, Running>>>,
    scope_cancel: CancellationToken,
}

impl GuideWorkerSession {
    pub fn new(id: Uuid) -> Rc<Self> {
        Rc::new(Self {
            id,
            target_store: Arc::new(ScreenGuideTargetStore::default()),
            finished: watch::channel(false).0,
            engine: RefCell::new(None),
            scope_task: RefCell::new(None),
            finalization_task: RefCell::new(None),
            conversation_outcome: RefCell::new(None),
            saved_outcome: RefCell::new(None),
            takeover_requested: Cell::new(false),
            worker_body_active: Cell::new(false),
            is_finished: Cell::new(false),
            pending_finalization: RefCell::new(None),
            finalization_suppressed: Cell::new(false),
            admission_open: Cell::new(true),
            tasks: Rc::new(RefCell::new(HashMap::new())),
            scope_cancel: CancellationToken::new(),
        })
    }

    pub fn engine(&self) -> Option<Arc<GuideEngine>> {
        self.engine.borrow().clone()
    }

    pub fn bind(&self, engine: Arc<GuideEngine>) {
        *self.engine.borrow_mut() = Some(engine);
    }

    /// Cancelled by `abort`: the scope task stops at its next check.
    pub fn scope_cancel(&self) -> CancellationToken {
        self.scope_cancel.clone()
    }

    pub fn finalization_suppressed(&self) -> bool {
        self.finalization_suppressed.get()
    }

    pub fn suppress_finalization(&self) {
        self.finalization_suppressed.set(true);
        *self.pending_finalization.borrow_mut() = None;
    }

    pub fn request_finalization(&self, request: GuideFinalizationRequest) {
        if self.pending_finalization.borrow().is_some() || self.finalization_task.borrow().is_some() {
            return;
        }
        *self.pending_finalization.borrow_mut() = Some(request);
    }

    pub fn take_pending_finalization(&self) -> Option<GuideFinalizationRequest> {
        if self.finalization_task.borrow().is_some() {
            return None;
        }
        let pending = self.pending_finalization.borrow_mut().take();
        if self.finalization_suppressed.get() { None } else { pending }
    }

    /// `finishContinuation.finish()`.
    pub fn finish(&self) {
        self.finished.send_replace(true);
    }

    /// `for await _ in finishStream { break }`.
    pub async fn wait_for_finish(&self) {
        let mut finished = self.finished.subscribe();
        let _ = finished.wait_for(|finished| *finished).await;
    }

    pub fn start<F>(&self, slot: Slot, body: impl FnOnce(CancellationToken) -> F)
    where
        F: std::future::Future<Output = ()> + 'static,
    {
        if !self.admission_open.get() {
            return;
        }
        if let Some(previous) = self.tasks.borrow().get(&slot) {
            previous.cancel.cancel();
        }
        let token = Uuid::new_v4();
        let cancel = CancellationToken::new();
        let work = body(cancel.clone());
        let tasks = Rc::downgrade(&self.tasks);
        let check = cancel.clone();
        let handle = tokio::task::spawn_local(async move {
            if !check.is_cancelled() {
                work.await;
            }
            if let Some(tasks) = tasks.upgrade() {
                let mut tasks = tasks.borrow_mut();
                if tasks.get(&slot).is_some_and(|running| running.token == token) {
                    tasks.remove(&slot);
                }
            }
        });
        let done = async move {
            let _ = handle.await;
        }
        .boxed_local()
        .shared();
        self.tasks.borrow_mut().insert(slot, Running { token, cancel, done });
    }

    pub fn start_action<F>(&self, body: impl FnOnce(CancellationToken) -> F) -> bool
    where
        F: std::future::Future<Output = ()> + 'static,
    {
        if !self.admission_open.get() || self.tasks.borrow().contains_key(&Slot::Action) {
            return false;
        }
        self.start(Slot::Action, body);
        true
    }

    pub fn close_and_cancel(&self) {
        self.admission_open.set(false);
        for running in self.tasks.borrow().values() {
            running.cancel.cancel();
        }
    }

    pub async fn drain(&self) {
        let tasks: Vec<Task> = self.tasks.borrow().values().map(|running| running.done.clone()).collect();
        for task in tasks {
            task.await;
        }
    }

    pub fn abort(&self) {
        self.close_and_cancel();
        self.finish();
        self.scope_cancel.cancel();
    }
}

/// Shares one finalizer's in-flight scopes.
pub(crate) type Transcripts = Arc<Mutex<perry_core::transcript_store::TranscriptStore>>;
