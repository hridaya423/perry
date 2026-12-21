//! `ToolWorkerContext`: what a screen tool needs to reach a driver.

use std::collections::BTreeSet;
use std::future::Future;
use std::sync::Arc;

use perry_brain::error::BrainError;
use perry_drivers::ScreenWorker;
use perry_drivers::models::screen::BackgroundTaskResource;
use perry_platform::PermissionProbe;
use uuid::Uuid;

use crate::agent::observations::AgentObservationStore;
use crate::agent::worker_lease::{ForegroundWorkerLease, ScreenWorkers, with_screen_worker};

#[derive(Clone)]
pub struct ToolWorkerContext {
    pub workers: Arc<dyn ScreenWorkers>,
    pub lease: Option<Arc<ForegroundWorkerLease>>,
    pub observations: Arc<AgentObservationStore>,
    pub permissions: Arc<dyn PermissionProbe>,
}

impl ToolWorkerContext {
    pub async fn with_worker<T, F, Fut>(
        &self,
        run_id: Uuid,
        resources: BTreeSet<BackgroundTaskResource>,
        body: F,
    ) -> Result<T, BrainError>
    where
        F: FnOnce(Arc<dyn ScreenWorker>) -> Fut,
        Fut: Future<Output = Result<T, BrainError>>,
    {
        with_screen_worker(
            self.workers.as_ref(),
            self.lease.as_deref(),
            self.permissions.as_ref(),
            run_id,
            resources,
            body,
        )
        .await
    }
}

/// `[.application(bundleID.lowercased())]`, or nothing.
pub fn application_resources(bundle_id: Option<&str>) -> BTreeSet<BackgroundTaskResource> {
    bundle_id.map(|id| BackgroundTaskResource::Application(id.to_lowercase())).into_iter().collect()
}

/// Awaits a driver call, giving up when the running task is cancelled, as Swift's
/// structured cancellation reaches an awaited driver call.
pub async fn cancellable<T, E: std::fmt::Display>(call: impl Future<Output = Result<T, E>>) -> Result<T, BrainError> {
    tokio::select! {
        biased;
        _ = perry_brain::cancel::cancelled() => Err(BrainError::Cancelled),
        result = call => result.map_err(crate::agent::worker_lease::worker_error),
    }
}
