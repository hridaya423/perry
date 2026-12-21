use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::rc::{Rc, Weak};

use async_trait::async_trait;
use futures::future::LocalBoxFuture;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::ledger::RealtimeWorkerRole;
use super::models::{RealtimeError, RealtimeVoiceError};
use super::responses::{RealtimeVoicePacketTag, RealtimeVoiceResponseRequest, RealtimeVoiceTransportEvent};

#[async_trait(?Send)]
pub trait RealtimeVoiceTransport {
    async fn connect(&self) -> Result<(), RealtimeError>;
    async fn send_audio(&self, data: &[u8]) -> Result<(), RealtimeError>;
    async fn finish_input(
        &self,
        tag: RealtimeVoicePacketTag,
        request: &RealtimeVoiceResponseRequest,
    ) -> Result<(), RealtimeError>;
    async fn commit_input(&self, tag: RealtimeVoicePacketTag) -> Result<(), RealtimeError>;
    async fn cancel_response(&self) -> Result<(), RealtimeError>;
    async fn send_text(&self, text: &str, request: &RealtimeVoiceResponseRequest) -> Result<(), RealtimeError>;
    async fn clear_input(&self) -> Result<(), RealtimeError> {
        Ok(())
    }
    async fn receive(&self) -> Result<RealtimeVoiceTransportEvent, RealtimeError>;
    async fn close(&self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueResult {
    Accepted,
    Stale,
    Full,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitResult {
    Committed,
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationKind {
    Audio(Vec<u8>),
    ClearInput,
    CancelResponse,
    FinishInput,
    CommitInput,
    SendText(String),
}

impl OperationKind {
    fn is_audio(&self) -> bool {
        matches!(self, Self::Audio(_))
    }

    fn is_priority_control(&self) -> bool {
        matches!(self, Self::ClearInput | Self::CancelResponse)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    pub session_id: i64,
    pub utterance_generation: i64,
    pub kind: OperationKind,
    pub response_request: Option<RealtimeVoiceResponseRequest>,
}

impl Operation {
    pub fn tag(&self) -> RealtimeVoicePacketTag {
        RealtimeVoicePacketTag::new(self.session_id, self.utterance_generation)
    }
}

pub type Executor = Rc<dyn Fn(Operation) -> LocalBoxFuture<'static, Result<(), RealtimeError>>>;
pub type FailureHandler = Rc<dyn Fn(Operation, RealtimeError)>;
pub type WorkerHandler = Rc<dyn Fn(RealtimeWorkerRole, bool, RealtimeVoicePacketTag)>;

type CommitWaiter = oneshot::Sender<Result<CommitResult, RealtimeError>>;

struct State {
    queue: VecDeque<Operation>,
    active_tag: RealtimeVoicePacketTag,
    worker: Option<(JoinHandle<()>, Rc<Cell<bool>>)>,
    commit_enqueued: HashSet<RealtimeVoicePacketTag>,
    commit_completed: HashSet<RealtimeVoicePacketTag>,
    commit_waiters: HashMap<RealtimeVoicePacketTag, HashMap<Uuid, CommitWaiter>>,
    failures: HashMap<RealtimeVoicePacketTag, RealtimeError>,
    is_stopped: bool,
}

struct Inner {
    capacity: usize,
    executor: Executor,
    state: RefCell<State>,
    on_failure: RefCell<Option<FailureHandler>>,
    on_worker: RefCell<Option<WorkerHandler>>,
}

/// Sends operations to the transport one at a time, in order, dropping work
/// from superseded utterances. Runs on the current thread's `LocalSet`.
#[derive(Clone)]
pub struct RealtimeVoicePipeline {
    inner: Rc<Inner>,
}

impl RealtimeVoicePipeline {
    pub const DEFAULT_CAPACITY: usize = 32;

    pub fn new<F, Fut>(capacity: usize, executor: F) -> Self
    where
        F: Fn(Operation) -> Fut + 'static,
        Fut: Future<Output = Result<(), RealtimeError>> + 'static,
    {
        let executor: Executor = Rc::new(move |operation| Box::pin(executor(operation)));
        Self {
            inner: Rc::new(Inner {
                capacity: capacity.max(1),
                executor,
                state: RefCell::new(State {
                    queue: VecDeque::new(),
                    active_tag: RealtimeVoicePacketTag::new(0, 0),
                    worker: None,
                    commit_enqueued: HashSet::new(),
                    commit_completed: HashSet::new(),
                    commit_waiters: HashMap::new(),
                    failures: HashMap::new(),
                    is_stopped: false,
                }),
                on_failure: RefCell::new(None),
                on_worker: RefCell::new(None),
            }),
        }
    }

    pub fn set_on_failure(&self, handler: impl Fn(Operation, RealtimeError) + 'static) {
        *self.inner.on_failure.borrow_mut() = Some(Rc::new(handler));
    }

    pub fn set_on_worker(&self, handler: impl Fn(RealtimeWorkerRole, bool, RealtimeVoicePacketTag) + 'static) {
        *self.inner.on_worker.borrow_mut() = Some(Rc::new(handler));
    }

    pub fn pending_count(&self) -> usize {
        self.inner.state.borrow().queue.len()
    }

    pub fn capacity_limit(&self) -> usize {
        self.inner.capacity
    }

    pub fn has_queued_response_cancellation(&self) -> bool {
        self.inner.state.borrow().queue.iter().any(|operation| operation.kind == OperationKind::CancelResponse)
    }

    pub fn advance(&self, session_id: i64, utterance_generation: i64) {
        let next = RealtimeVoicePacketTag::new(session_id, utterance_generation);
        let superseded = {
            let mut state = self.inner.state.borrow_mut();
            if next.is_older(state.active_tag) || state.is_stopped || next == state.active_tag {
                return;
            }
            state.active_tag = next;
            state.queue.retain(|operation| operation.tag() == next);
            state.failures.retain(|tag, _| *tag == next);
            state.commit_enqueued.retain(|tag| *tag == next);
            state.commit_completed.retain(|tag| *tag == next);
            let older: Vec<_> = state.commit_waiters.keys().copied().filter(|tag| tag.is_older(next)).collect();
            older.into_iter().filter_map(|tag| state.commit_waiters.remove(&tag)).collect::<Vec<_>>()
        };
        for waiters in superseded {
            for (_, waiter) in waiters {
                let _ = waiter.send(Ok(CommitResult::Superseded));
            }
        }
    }

    pub fn enqueue_audio(&self, data: Vec<u8>, session_id: i64, utterance_generation: i64) -> EnqueueResult {
        if data.is_empty() {
            return EnqueueResult::Accepted;
        }
        let tag = RealtimeVoicePacketTag::new(session_id, utterance_generation);
        {
            let state = self.inner.state.borrow();
            if tag != state.active_tag || state.is_stopped {
                return EnqueueResult::Stale;
            }
            if state.failures.contains_key(&tag) {
                return EnqueueResult::Failed;
            }
            if state.queue.len() >= self.inner.capacity {
                return EnqueueResult::Full;
            }
        }
        self.append(Operation {
            session_id,
            utterance_generation,
            kind: OperationKind::Audio(data),
            response_request: None,
        });
        EnqueueResult::Accepted
    }

    pub fn enqueue(
        &self,
        kind: OperationKind,
        session_id: i64,
        utterance_generation: i64,
        response_request: Option<RealtimeVoiceResponseRequest>,
    ) -> EnqueueResult {
        let tag = RealtimeVoicePacketTag::new(session_id, utterance_generation);
        {
            let mut state = self.inner.state.borrow_mut();
            if tag != state.active_tag || state.is_stopped {
                return EnqueueResult::Stale;
            }
            if state.failures.contains_key(&tag) {
                return EnqueueResult::Failed;
            }
            if state.queue.len() >= self.inner.capacity {
                let audio_index = state.queue.iter().position(|operation| operation.kind.is_audio());
                match audio_index {
                    Some(index) if kind.is_priority_control() => {
                        state.queue.remove(index);
                    }
                    _ => return EnqueueResult::Full,
                }
            }
        }
        self.append(Operation { session_id, utterance_generation, kind, response_request });
        EnqueueResult::Accepted
    }

    pub async fn commit(
        &self,
        session_id: i64,
        utterance_generation: i64,
        response_request: Option<RealtimeVoiceResponseRequest>,
    ) -> Result<CommitResult, RealtimeError> {
        let tag = RealtimeVoicePacketTag::new(session_id, utterance_generation);
        let request = response_request.unwrap_or_else(|| RealtimeVoiceResponseRequest::new(tag));
        if request.tag != tag {
            return Err(RealtimeVoiceError::ResponseCorrelationUnavailable.into());
        }
        self.enqueue_commit(
            tag,
            Operation { session_id, utterance_generation, kind: OperationKind::FinishInput, response_request: Some(request) },
        )
        .await
    }

    pub async fn commit_transcribing(
        &self,
        session_id: i64,
        utterance_generation: i64,
    ) -> Result<CommitResult, RealtimeError> {
        let tag = RealtimeVoicePacketTag::new(session_id, utterance_generation);
        self.enqueue_commit(
            tag,
            Operation { session_id, utterance_generation, kind: OperationKind::CommitInput, response_request: None },
        )
        .await
    }

    async fn enqueue_commit(
        &self,
        tag: RealtimeVoicePacketTag,
        operation: Operation,
    ) -> Result<CommitResult, RealtimeError> {
        let append = {
            let mut state = self.inner.state.borrow_mut();
            if tag != state.active_tag || state.is_stopped {
                return Ok(CommitResult::Superseded);
            }
            if state.commit_completed.contains(&tag) {
                return Ok(CommitResult::Committed);
            }
            if let Some(failure) = state.failures.get(&tag) {
                return Err(failure.clone());
            }
            state.commit_enqueued.insert(tag)
        };
        if append {
            self.append(operation);
        }
        self.wait_for_commit(tag).await
    }

    async fn wait_for_commit(&self, tag: RealtimeVoicePacketTag) -> Result<CommitResult, RealtimeError> {
        let id = Uuid::new_v4();
        let (sender, receiver) = oneshot::channel();
        self.inner.state.borrow_mut().commit_waiters.entry(tag).or_default().insert(id, sender);
        let mut guard = WaiterGuard { pipeline: Rc::downgrade(&self.inner), tag, id, armed: true };
        let result = receiver.await.unwrap_or(Err(RealtimeError::Cancelled));
        guard.armed = false;
        result
    }

    pub async fn stop(&self) {
        let (waiters, worker) = {
            let mut state = self.inner.state.borrow_mut();
            if state.is_stopped {
                return;
            }
            state.is_stopped = true;
            state.queue.clear();
            let waiters: Vec<_> = state.commit_waiters.drain().flat_map(|(_, waiters)| waiters.into_values()).collect();
            (waiters, state.worker.take())
        };
        for waiter in waiters {
            let _ = waiter.send(Ok(CommitResult::Superseded));
        }
        if let Some((handle, cancelled)) = worker {
            cancelled.set(true);
            let _ = handle.await;
        }
    }

    fn append(&self, operation: Operation) {
        self.inner.state.borrow_mut().queue.push_back(operation);
        start_worker_if_needed(&self.inner);
    }
}

fn on_worker(inner: &Inner) -> Option<WorkerHandler> {
    inner.on_worker.borrow().clone()
}

fn start_worker_if_needed(inner: &Rc<Inner>) {
    let tag = {
        let state = inner.state.borrow();
        if state.worker.is_some() || state.is_stopped {
            return;
        }
        state.active_tag
    };
    if let Some(handler) = on_worker(inner) {
        handler(RealtimeWorkerRole::Pipeline, true, tag);
    }
    let cancelled = Rc::new(Cell::new(false));
    let weak = Rc::downgrade(inner);
    let flag = cancelled.clone();
    let handle = tokio::task::spawn_local(async move {
        drain(weak.clone(), flag).await;
        if let Some(handler) = weak.upgrade().as_deref().and_then(on_worker) {
            handler(RealtimeWorkerRole::Pipeline, false, tag);
        }
    });
    inner.state.borrow_mut().worker = Some((handle, cancelled));
}

async fn drain(weak: Weak<Inner>, cancelled: Rc<Cell<bool>>) {
    loop {
        if cancelled.get() {
            break;
        }
        let Some(inner) = weak.upgrade() else { return };
        let Some(operation) = next_operation(&inner) else { break };
        let executor = inner.executor.clone();
        drop(inner);
        let result = executor(operation.clone()).await;
        let Some(inner) = weak.upgrade() else { return };
        match result {
            Ok(()) => {
                let completes = matches!(operation.kind, OperationKind::FinishInput | OperationKind::CommitInput);
                let waiters = {
                    let mut state = inner.state.borrow_mut();
                    if completes && operation.tag() == state.active_tag {
                        state.commit_completed.insert(operation.tag());
                        state.commit_waiters.remove(&operation.tag())
                    } else {
                        None
                    }
                };
                for (_, waiter) in waiters.into_iter().flatten() {
                    let _ = waiter.send(Ok(CommitResult::Committed));
                }
            }
            Err(RealtimeError::Cancelled) => {
                finish_drain(&inner, &cancelled);
                return;
            }
            Err(error) => {
                let waiters = {
                    let mut state = inner.state.borrow_mut();
                    if cancelled.get() || operation.tag() != state.active_tag {
                        continue;
                    }
                    state.failures.insert(operation.tag(), error.clone());
                    state.queue.retain(|queued| queued.tag() != operation.tag());
                    state.commit_waiters.remove(&operation.tag())
                };
                for (_, waiter) in waiters.into_iter().flatten() {
                    let _ = waiter.send(Err(error.clone()));
                }
                let handler = inner.on_failure.borrow().clone();
                if let Some(handler) = handler {
                    handler(operation, error);
                }
            }
        }
    }
    if let Some(inner) = weak.upgrade() {
        finish_drain(&inner, &cancelled);
    }
}

fn finish_drain(inner: &Rc<Inner>, cancelled: &Cell<bool>) {
    let restart = {
        let mut state = inner.state.borrow_mut();
        state.worker = None;
        !cancelled.get() && !state.is_stopped && !state.queue.is_empty()
    };
    if restart {
        start_worker_if_needed(inner);
    }
}

fn next_operation(inner: &Inner) -> Option<Operation> {
    let mut state = inner.state.borrow_mut();
    while let Some(operation) = state.queue.pop_front() {
        if operation.tag() == state.active_tag {
            return Some(operation);
        }
    }
    None
}

struct WaiterGuard {
    pipeline: Weak<Inner>,
    tag: RealtimeVoicePacketTag,
    id: Uuid,
    armed: bool,
}

impl Drop for WaiterGuard {
    fn drop(&mut self) {
        let Some(inner) = self.pipeline.upgrade().filter(|_| self.armed) else { return };
        let handler = on_worker(&inner);
        if let Some(handler) = &handler {
            handler(RealtimeWorkerRole::CancellationCleanup, true, self.tag);
        }
        {
            let mut state = inner.state.borrow_mut();
            if let Some(waiters) = state.commit_waiters.get_mut(&self.tag) {
                waiters.remove(&self.id);
                if waiters.is_empty() {
                    state.commit_waiters.remove(&self.tag);
                }
            }
        }
        if let Some(handler) = handler {
            handler(RealtimeWorkerRole::CancellationCleanup, false, self.tag);
        }
    }
}
