//! The main actor: the port of `@MainActor`.
//!
//! Every controller runs on one OS thread, on a current-thread tokio runtime
//! with a `LocalSet`. Other threads never touch engine state; they post into
//! the [`Mailbox`]. The main actor takes events from the [`Inbox`] one at a
//! time, in the order they were posted. Pointer moves coalesce: while one is
//! waiting, a newer one replaces its coordinates and keeps its place.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};

use perry_contract::bridge::DispatchError;
use perry_contract::event::ShellEvent;
use tokio::sync::Notify;
use tokio::task::{JoinHandle, LocalSet};

#[derive(Debug, Default)]
struct Queue {
    events: VecDeque<ShellEvent>,
    pointer: Option<usize>,
    taken: usize,
    closed: bool,
}

#[derive(Debug, Default)]
struct Shared {
    queue: Mutex<Queue>,
    ready: Notify,
}

/// The sending side. Cheap to clone and safe to use from any thread; posting never blocks.
#[derive(Debug, Clone)]
pub struct Mailbox {
    shared: Arc<Shared>,
}

/// The main actor's receiving side.
#[derive(Debug)]
pub struct Inbox {
    shared: Arc<Shared>,
}

pub fn mailbox() -> (Mailbox, Inbox) {
    let shared = Arc::new(Shared::default());
    (Mailbox { shared: shared.clone() }, Inbox { shared })
}

impl Mailbox {
    /// Queues `event` and returns at once. Fails only once the inbox is gone.
    pub fn post(&self, event: ShellEvent) -> Result<(), DispatchError> {
        let mut queue = self.shared.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if queue.closed {
            return Err(DispatchError::EngineStopped);
        }
        if matches!(event, ShellEvent::PointerMoved { .. }) {
            if let Some(position) = queue.pointer {
                let index = position - queue.taken;
                queue.events[index] = event;
                return Ok(());
            }
            let position = queue.taken + queue.events.len();
            queue.pointer = Some(position);
        }
        queue.events.push_back(event);
        drop(queue);
        self.shared.ready.notify_one();
        Ok(())
    }
}

impl Inbox {
    /// The next event, or `None` once every mailbox is dropped and the queue is empty.
    pub async fn next(&mut self) -> Option<ShellEvent> {
        loop {
            {
                let mut queue = self.shared.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(event) = queue.events.pop_front() {
                    if queue.pointer == Some(queue.taken) {
                        queue.pointer = None;
                    }
                    queue.taken += 1;
                    return Some(event);
                }
                if Arc::strong_count(&self.shared) == 1 {
                    return None;
                }
            }
            self.shared.ready.notified().await;
        }
    }

    /// Takes whatever is queued now without waiting.
    pub fn try_next(&mut self) -> Option<ShellEvent> {
        let mut queue = self.shared.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let event = queue.events.pop_front()?;
        if queue.pointer == Some(queue.taken) {
            queue.pointer = None;
        }
        queue.taken += 1;
        Some(event)
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.shared.queue.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).closed = true;
    }
}

impl Drop for Mailbox {
    fn drop(&mut self) {
        if Arc::strong_count(&self.shared) == 2 {
            self.shared.ready.notify_one();
        }
    }
}

/// The main-actor thread's runtime. Work spawned with [`MainActor::spawn`]
/// (Swift `Task { @MainActor in ... }`) runs on this thread only.
pub struct MainActor {
    runtime: tokio::runtime::Runtime,
    local: LocalSet,
}

impl MainActor {
    pub fn new() -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        Ok(Self { runtime, local: LocalSet::new() })
    }

    /// Runs `future` and every task spawned on this actor until `future` finishes.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.local.block_on(&self.runtime, future)
    }

    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + 'static,
        F::Output: 'static,
    {
        self.local.spawn_local(future)
    }
}

/// Delivers every event in `inbox` to `handle`, in order, until the inbox
/// closes. `handle` is synchronous, so each event's handling runs to
/// completion before the next begins; async work it starts goes through
/// `tokio::task::spawn_local`.
pub async fn run(mut inbox: Inbox, mut handle: impl FnMut(ShellEvent)) {
    while let Some(event) = inbox.next().await {
        handle(event);
        tokio::task::yield_now().await;
    }
}
