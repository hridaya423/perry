//! `ForegroundWorkerLease` and `withScreenWorker`: how a tool gets a screen
//! driver, either the one its run already holds or a fresh background one.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_drivers::ScreenWorker;
use perry_drivers::models::screen::{BackgroundTaskResource, ScreenWorkerScope};
use perry_drivers::screen_worker::WorkerResult;
use perry_platform::PermissionProbe;
use uuid::Uuid;

/// The worker service the engine draws screen drivers from: `ScreenWorkerService`
/// (`perry_drivers::worker`) in the app, a fake in tests.
pub trait ScreenWorkers: Send + Sync {
    /// Allocates a worker for `scope` holding `resources`, or fails with the service's admission error.
    fn acquire(
        &self,
        scope: ScreenWorkerScope,
        resources: BTreeSet<BackgroundTaskResource>,
    ) -> BoxFuture<'_, WorkerResult<Arc<dyn ScreenWorker>>>;
    /// Retires the allocation and frees its resources.
    fn release(&self, worker: Arc<dyn ScreenWorker>) -> BoxFuture<'_, ()>;
    /// Stops every worker and keeps admission closed until `hold` resolves, then reopens it.
    fn with_workers_stopped(&self, hold: BoxFuture<'static, ()>) -> BoxFuture<'_, WorkerResult<()>> {
        Box::pin(async move {
            hold.await;
            Ok(())
        })
    }
    /// Closes admission for good and stops every worker.
    fn shutdown(&self) -> BoxFuture<'_, WorkerResult<()>> {
        Box::pin(async { Ok(()) })
    }
    /// `ScreenWorkerService.health()`.
    fn health(&self) -> BoxFuture<'_, perry_drivers::models::screen::ScreenDriverHealth> {
        Box::pin(async { perry_drivers::models::screen::ScreenDriverHealth { ready: true, summary: String::new() } })
    }
}

pub fn worker_error(error: impl std::fmt::Display) -> BrainError {
    BrainError::Other(error.to_string())
}

/// `ScreenWorkerService.withWorker(scope:resources:operation:)`: the worker is released whatever `body` returns.
pub async fn with_worker<T, F, Fut>(
    workers: &dyn ScreenWorkers,
    scope: ScreenWorkerScope,
    resources: BTreeSet<BackgroundTaskResource>,
    body: F,
) -> Result<T, BrainError>
where
    F: FnOnce(Arc<dyn ScreenWorker>) -> Fut,
    Fut: Future<Output = Result<T, BrainError>>,
{
    cancel::check()?;
    let worker = workers.acquire(scope, resources).await.map_err(worker_error)?;
    let result = match cancel::check() {
        Ok(()) => body(worker.clone()).await,
        Err(error) => Err(error),
    };
    workers.release(worker).await;
    let value = result?;
    cancel::check()?;
    Ok(value)
}

/// Lends a run's foreground worker to the tools that run inside it.
#[derive(Default)]
pub struct ForegroundWorkerLease {
    handles: Mutex<HashMap<Uuid, Arc<dyn ScreenWorker>>>,
}

impl ForegroundWorkerLease {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, Arc<dyn ScreenWorker>>> {
        self.handles.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Runs `operation` with a background worker lent to `run_id`, unless the run already has one.
    pub async fn with_run<T, F, Fut>(
        &self,
        run_id: Uuid,
        workers: &dyn ScreenWorkers,
        operation: F,
    ) -> Result<T, BrainError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, BrainError>>,
    {
        if self.worker(run_id).is_some() {
            return operation().await;
        }
        with_worker(workers, ScreenWorkerScope::Background, BTreeSet::new(), |worker| async move {
            crate::maintenance::perf_log::mark("worker.acquired");
            self.set(Some(worker), run_id);
            let result = operation().await;
            self.set(None, run_id);
            result
        })
        .await
    }

    pub fn worker(&self, run_id: Uuid) -> Option<Arc<dyn ScreenWorker>> {
        self.lock().get(&run_id).cloned()
    }

    pub fn set(&self, worker: Option<Arc<dyn ScreenWorker>>, run_id: Uuid) {
        match worker {
            Some(worker) => self.lock().insert(run_id, worker),
            None => self.lock().remove(&run_id),
        };
    }
}

/// `ComputerUseAccessError`: the permissions screen control needs that are off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerUseAccessError {
    pub missing: Vec<String>,
}

impl ComputerUseAccessError {
    pub fn missing(permissions: &dyn PermissionProbe) -> Option<Self> {
        let mut missing = Vec::new();
        if !permissions.check_accessibility() {
            missing.push("Accessibility".to_owned());
        }
        if !permissions.check_screen_recording().is_usable() {
            missing.push("Screen Recording".to_owned());
        }
        (!missing.is_empty()).then_some(Self { missing })
    }
}

impl std::fmt::Display for ComputerUseAccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Perry can’t see or use other apps because {} is off for Perry. Tell the user to turn it on in Settings › General › Permissions, then try again.",
            self.missing.join(" and ")
        )
    }
}

/// `withScreenWorker`: the run's lent worker after claiming `resources`, else a fresh background worker.
/// A failure other than cancellation becomes the missing-permission explanation when a permission is off.
pub async fn with_screen_worker<T, F, Fut>(
    workers: &dyn ScreenWorkers,
    lease: Option<&ForegroundWorkerLease>,
    permissions: &dyn PermissionProbe,
    run_id: Uuid,
    resources: BTreeSet<BackgroundTaskResource>,
    body: F,
) -> Result<T, BrainError>
where
    F: FnOnce(Arc<dyn ScreenWorker>) -> Fut,
    Fut: Future<Output = Result<T, BrainError>>,
{
    cancel::check()?;
    let explained = |worker: Arc<dyn ScreenWorker>| async move {
        match body(worker).await {
            Err(BrainError::Cancelled) => Err(BrainError::Cancelled),
            Err(error) => Err(ComputerUseAccessError::missing(permissions).map_or(error, worker_error)),
            Ok(value) => Ok(value),
        }
    };
    if let Some(lent) = lease.and_then(|lease| lease.worker(run_id)) {
        lent.claim_resources(&resources).await.map_err(worker_error)?;
        return explained(lent).await;
    }
    with_worker(workers, ScreenWorkerScope::Background, resources, explained).await
}

#[cfg(feature = "testing")]
pub mod testing {
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex};

    use futures::future::BoxFuture;
    use perry_drivers::ScreenWorker;
    use perry_drivers::models::screen::{BackgroundTaskResource, ScreenWorkerError, ScreenWorkerScope};
    use perry_drivers::screen_worker::WorkerResult;
    use perry_drivers::testing::FakeScreenWorker;

    use super::ScreenWorkers;

    /// Hands out one shared [`FakeScreenWorker`] and records each allocation and release.
    #[derive(Default)]
    pub struct FakeScreenWorkers {
        pub worker: Arc<FakeScreenWorker>,
        pub acquired: Mutex<Vec<(ScreenWorkerScope, BTreeSet<BackgroundTaskResource>)>>,
        pub released: Mutex<usize>,
        pub refuse: Mutex<Option<ScreenWorkerError>>,
    }

    impl FakeScreenWorkers {
        pub fn new(worker: Arc<FakeScreenWorker>) -> Self {
            Self { worker, ..Self::default() }
        }
    }

    impl ScreenWorkers for FakeScreenWorkers {
        fn acquire(
            &self,
            scope: ScreenWorkerScope,
            resources: BTreeSet<BackgroundTaskResource>,
        ) -> BoxFuture<'_, WorkerResult<Arc<dyn ScreenWorker>>> {
            let refused = self.refuse.lock().unwrap().take();
            self.acquired.lock().unwrap().push((scope, resources));
            let worker: Arc<dyn ScreenWorker> = self.worker.clone();
            Box::pin(async move { refused.map_or(Ok(worker), Err) })
        }

        fn release(&self, _worker: Arc<dyn ScreenWorker>) -> BoxFuture<'_, ()> {
            *self.released.lock().unwrap() += 1;
            Box::pin(async {})
        }
    }
}
