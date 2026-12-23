//! Cooperative cancellation, as Swift's `Task.isCancelled` and `Task.checkCancellation()`.
//!
//! A task runs inside the scope of a [`CancelToken`]; code deep in the call stack asks
//! [`is_cancelled`] instead of threading a token through every signature. Tokens of one
//! tree share a gate, so [`CancelToken::admit`] and [`CancelToken::cancel`] are mutually
//! exclusive: an action admitted under the gate always starts before a cancel that follows.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::Poll;

use tokio_util::sync::CancellationToken;

use crate::error::BrainError;

tokio::task_local! {
    static CURRENT: CancelToken;
}

#[derive(Default)]
struct Gate {
    lock: Mutex<()>,
    holder: AtomicU64,
}

static NEXT_THREAD: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static THREAD: u64 = NEXT_THREAD.fetch_add(1, Ordering::Relaxed);
}

struct Held<'a> {
    gate: &'a Gate,
    _guard: Option<MutexGuard<'a, ()>>,
    outer: bool,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if self.outer {
            self.gate.holder.store(0, Ordering::SeqCst);
        }
    }
}

impl Gate {
    fn enter(&self) -> Held<'_> {
        let me = THREAD.with(|id| *id);
        if self.holder.load(Ordering::SeqCst) == me {
            return Held { gate: self, _guard: None, outer: false };
        }
        let guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        self.holder.store(me, Ordering::SeqCst);
        Held { gate: self, _guard: Some(guard), outer: true }
    }
}

#[derive(Clone, Default)]
pub struct CancelToken {
    gate: Arc<Gate>,
    token: CancellationToken,
}

impl std::fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CancelToken").field("cancelled", &self.is_cancelled()).finish()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    /// A token cancelled with this one, sharing its gate.
    pub fn child(&self) -> CancelToken {
        CancelToken { gate: self.gate.clone(), token: self.token.child_token() }
    }

    /// Cancels the tree. Waits while another thread admits work; from inside admitted work, which
    /// has already started, it cancels at once.
    pub fn cancel(&self) {
        let _gate = self.gate.enter();
        self.token.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    pub async fn cancelled(&self) {
        self.token.cancelled().await
    }

    /// Runs `check` and, if it allows, the first poll of `future`, with no cancel in between.
    /// Returns `None` when `check` refused.
    pub async fn admit<T, F: Future<Output = T>>(&self, check: impl FnOnce() -> bool, future: F) -> Option<T> {
        let mut future = std::pin::pin!(future);
        let mut check = Some(check);
        std::future::poll_fn(move |cx| {
            if let Some(check) = check.take() {
                let _gate = self.gate.enter();
                if !check() {
                    return Poll::Ready(None);
                }
                return Pin::new(&mut future).poll(cx).map(Some);
            }
            Pin::new(&mut future).poll(cx).map(Some)
        })
        .await
    }

    /// Runs `body` while holding the gate, so no cancel lands while it runs.
    pub fn with_gate<T>(&self, body: impl FnOnce() -> T) -> T {
        let _gate = self.gate.enter();
        body()
    }

    /// Runs `future` with this token as the current one.
    pub async fn scope<F: Future>(&self, future: F) -> F::Output {
        CURRENT.scope(self.clone(), future).await
    }
}

/// Runs `future` under a child of `token` that the caller's own cancellation also cancels.
/// The future always runs to its end; cancellation only asks it to stop.
pub async fn linked<F: Future>(token: &CancelToken, future: F) -> F::Output {
    let child = token.child();
    let outer = current();
    let run = child.scope(future);
    let mut run = std::pin::pin!(run);
    let watch = async {
        match &outer {
            Some(outer) => outer.cancelled().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        biased;
        output = &mut run => output,
        _ = watch => {
            child.cancel();
            run.await
        }
    }
}

/// The token of the running task, if it runs inside a scope.
pub fn current() -> Option<CancelToken> {
    CURRENT.try_with(Clone::clone).ok()
}

/// `Task.isCancelled`.
pub fn is_cancelled() -> bool {
    current().is_some_and(|token| token.is_cancelled())
}

/// `Task.checkCancellation()`.
pub fn check() -> Result<(), BrainError> {
    if is_cancelled() { Err(BrainError::Cancelled) } else { Ok(()) }
}

/// Waits until the current token is cancelled; never returns outside a scope.
pub async fn cancelled() {
    match current() {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

/// `Task.sleep`: fails with `Cancelled` when the current task is cancelled first.
pub async fn sleep(duration: std::time::Duration) -> Result<(), BrainError> {
    tokio::select! {
        _ = tokio::time::sleep(duration) => check(),
        _ = cancelled() => Err(BrainError::Cancelled),
    }
}

/// A spawned task that is cancelled and aborted when the handle drops.
pub struct TaskHandle<T> {
    token: CancelToken,
    handle: Option<tokio::task::JoinHandle<T>>,
}

impl<T> TaskHandle<T> {
    pub fn token(&self) -> &CancelToken {
        &self.token
    }

    pub fn cancel(&self) {
        self.token.cancel();
    }

    /// Waits for the task; `None` if it panicked or was aborted.
    pub async fn join(mut self) -> Option<T> {
        let handle = self.handle.take()?;
        handle.await.ok()
    }

    /// Lets the task run on after the handle drops.
    pub fn detach(mut self) {
        self.handle.take();
    }
}

impl<T> Drop for TaskHandle<T> {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            self.token.cancel();
            handle.abort();
        }
    }
}

/// `Task { ... }`: spawns `future` inside a fresh token's scope.
pub fn spawn<T: Send + 'static, F: Future<Output = T> + Send + 'static>(future: F) -> TaskHandle<T> {
    spawn_with(CancelToken::new(), future)
}

pub fn spawn_with<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
    token: CancelToken,
    future: F,
) -> TaskHandle<T> {
    let scoped = token.clone();
    let handle = tokio::spawn(async move { scoped.scope(future).await });
    TaskHandle { token, handle: Some(handle) }
}
