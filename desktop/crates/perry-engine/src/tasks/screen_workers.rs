use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use futures::future::BoxFuture;
use perry_drivers::ScreenWorker;
use perry_drivers::models::computer_action::ComputerAction;
use perry_drivers::models::screen::{
    BackgroundTaskResource, ScreenCapturedWindow, ScreenTargetHint, ScreenWindowTarget, ScreenWorkerError,
    ScreenWorkerScope,
};
use perry_drivers::screen_worker::WorkerResult;
use perry_drivers::worker::{ScreenWorkerHandle, ScreenWorkerService};
use perry_runtimes::runtime_types::StepResult;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::agent::worker_lease::ScreenWorkers;

struct LeasedWorker {
    handle: ScreenWorkerHandle,
    release: Mutex<Option<oneshot::Sender<()>>>,
    lease: Mutex<Option<JoinHandle<WorkerResult<()>>>>,
}

impl ScreenWorker for LeasedWorker {
    fn capture<'a>(
        &'a self,
        target: Option<&'a ScreenTargetHint>,
        include_screenshot: bool,
    ) -> BoxFuture<'a, WorkerResult<ScreenCapturedWindow>> {
        self.handle.capture(target, include_screenshot)
    }

    fn execute<'a>(&'a self, action: &'a ComputerAction) -> BoxFuture<'a, WorkerResult<StepResult>> {
        self.handle.execute(action)
    }

    fn insert_text<'a>(
        &'a self,
        text: &'a str,
        target: &'a ScreenTargetHint,
    ) -> BoxFuture<'a, WorkerResult<ScreenWindowTarget>> {
        self.handle.insert_text(text, target)
    }

    fn probe_target<'a>(
        &'a self,
        target: Option<&'a ScreenTargetHint>,
    ) -> BoxFuture<'a, WorkerResult<ScreenWindowTarget>> {
        self.handle.probe_target(target)
    }

    fn claim_resources<'a>(
        &'a self,
        resources: &'a BTreeSet<BackgroundTaskResource>,
    ) -> BoxFuture<'a, WorkerResult<()>> {
        self.handle.claim_resources(resources)
    }

    fn retire(&self) -> BoxFuture<'_, WorkerResult<()>> {
        async move {
            if let Some(release) = self.release.lock().unwrap().take() {
                let _ = release.send(());
            }
            let lease = self.lease.lock().unwrap().take();
            match lease {
                Some(lease) => lease.await.unwrap_or(Err(ScreenWorkerError::Cancelled)),
                None => Err(ScreenWorkerError::Retired),
            }
        }
        .boxed()
    }
}

impl ScreenWorkers for ScreenWorkerService {
    fn with_workers_stopped(&self, hold: BoxFuture<'static, ()>) -> BoxFuture<'_, WorkerResult<()>> {
        let service = self.clone();
        Box::pin(async move {
            service
                .with_workers_stopped(move || async move {
                    hold.await;
                    Ok(())
                })
                .await
        })
    }

    fn health(&self) -> BoxFuture<'_, perry_drivers::models::screen::ScreenDriverHealth> {
        let service = self.clone();
        Box::pin(async move { service.health().await })
    }

    fn shutdown(&self) -> BoxFuture<'_, WorkerResult<()>> {
        let service = self.clone();
        Box::pin(async move { service.shutdown().await })
    }

    fn acquire(
        &self,
        scope: ScreenWorkerScope,
        resources: BTreeSet<BackgroundTaskResource>,
    ) -> BoxFuture<'_, WorkerResult<Arc<dyn ScreenWorker>>> {
        let service = self.clone();
        Box::pin(async move {
            let (handed, received) = oneshot::channel();
            let (release, released) = oneshot::channel::<()>();
            let lease = tokio::spawn(async move {
                service
                    .with_worker(scope, resources.into_iter().collect(), move |handle| async move {
                        let _ = handed.send(handle);
                        tokio::select! {
                            _ = released => Ok(()),
                            () = perry_brain::cancel::cancelled() => Err(ScreenWorkerError::Cancelled),
                        }
                    })
                    .await
            });
            match received.await {
                Ok(handle) => Ok(Arc::new(LeasedWorker {
                    handle,
                    release: Mutex::new(Some(release)),
                    lease: Mutex::new(Some(lease)),
                }) as Arc<dyn ScreenWorker>),
                Err(_) => Err(match lease.await {
                    Ok(Err(error)) => error,
                    _ => ScreenWorkerError::Cancelled,
                }),
            }
        })
    }

    fn release(&self, worker: Arc<dyn ScreenWorker>) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = worker.retire().await;
        })
    }
}
