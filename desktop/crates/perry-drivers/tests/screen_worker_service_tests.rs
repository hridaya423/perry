use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use perry_brain::cancel::{self, TaskHandle};
use perry_drivers::ScreenWorker;
use perry_drivers::cua::client::CuaDriverClient;
use perry_drivers::models::screen::{BackgroundTaskResource, ScreenDriverError, ScreenWorkerError, ScreenWorkerScope};
use perry_drivers::worker::{BundledDrivers, ScreenWorkerService};
use perry_platform::testing::code_identity::FixedCodeIdentity;
use perry_platform::testing::workspace::MemoryWorkspace;
use tokio::sync::{Semaphore, mpsc};

type Outcome = Result<(), ScreenWorkerError>;

fn invoked(what: &str) -> ScreenWorkerError {
    ScreenWorkerError::Driver(ScreenDriverError::ToolRejected(what.to_owned()))
}

fn service() -> ScreenWorkerService {
    ScreenWorkerService::new(Arc::new(|options| CuaDriverClient::new(None, options)))
}

fn resources(items: &[BackgroundTaskResource]) -> HashSet<BackgroundTaskResource> {
    items.iter().cloned().collect()
}

fn application(id: &str) -> BackgroundTaskResource {
    BackgroundTaskResource::Application(id.into())
}

fn integration(id: &str) -> BackgroundTaskResource {
    BackgroundTaskResource::Integration(id.into())
}

/// `TestContinuationGate`: waiting ignores cancellation, as an uncooperative operation does.
#[derive(Clone)]
struct Gate(Arc<Semaphore>);

impl Gate {
    fn new() -> Self {
        Self(Arc::new(Semaphore::new(0)))
    }

    async fn wait(&self) {
        let _ = self.0.acquire().await;
    }

    fn release(&self) {
        self.0.add_permits(Semaphore::MAX_PERMITS / 2);
    }
}

async fn sleep_ten_seconds() -> Outcome {
    cancel::sleep(Duration::from_secs(10)).await.map_err(|_| ScreenWorkerError::Cancelled)
}

async fn started(receiver: &mut mpsc::UnboundedReceiver<()>, count: usize) {
    tokio::time::timeout(Duration::from_secs(1), async {
        for _ in 0..count {
            receiver.recv().await.unwrap();
        }
    })
    .await
    .expect("workers did not start");
}

async fn finish<T>(task: TaskHandle<Result<T, ScreenWorkerError>>) -> Result<T, ScreenWorkerError> {
    tokio::time::timeout(Duration::from_secs(1), task.join()).await.expect("task did not complete").unwrap()
}

fn parked_worker(
    service: &ScreenWorkerService,
    claims: HashSet<BackgroundTaskResource>,
) -> (TaskHandle<Outcome>, mpsc::UnboundedReceiver<()>) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let service = service.clone();
    let task = cancel::spawn(async move {
        service
            .with_worker(ScreenWorkerScope::Background, claims, move |_| async move {
                let _ = sender.send(());
                sleep_ten_seconds().await
            })
            .await
    });
    (task, receiver)
}

#[tokio::test(flavor = "multi_thread")]
async fn test_three_background_operations_are_parked_and_fourth_reaches_capacity_without_invocation() {
    let service = service();
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let mut workers = Vec::new();
    for _ in 0..3 {
        let (service, sender) = (service.clone(), sender.clone());
        workers.push(cancel::spawn(async move {
            service
                .with_worker(ScreenWorkerScope::Background, HashSet::new(), move |_| async move {
                    let _ = sender.send(());
                    sleep_ten_seconds().await
                })
                .await
        }));
    }
    started(&mut receiver, 3).await;
    let fourth = service
        .with_worker(ScreenWorkerScope::Background, HashSet::new(), |_| async {
            Err(invoked("Fourth worker operation was invoked"))
        })
        .await;
    assert_eq!(
        fourth.map(|_: ()| ()),
        Err(ScreenWorkerError::CapacityReached),
        "capacity should reject the fourth worker"
    );
    for worker in workers {
        worker.cancel();
        assert_eq!(finish(worker).await, Err(ScreenWorkerError::Cancelled));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_conflicting_application_claims_block_initial_and_dynamic_claims() {
    let service = service();
    let resource = resources(&[application("com.example.Editor")]);
    let (parked, mut parked_started) = parked_worker(&service, resource.clone());
    started(&mut parked_started, 1).await;

    let conflicting = service
        .with_worker(ScreenWorkerScope::Background, resource.clone(), |_| async {
            Err(invoked("conflicting initial claim should not invoke the operation"))
        })
        .await;
    assert_eq!(conflicting.map(|_: ()| ()), Err(ScreenWorkerError::ResourceBusy));

    parked.cancel();
    assert_eq!(finish(parked).await, Err(ScreenWorkerError::Cancelled));

    let (second, mut second_started) = parked_worker(&service, resource);
    started(&mut second_started, 1).await;
    let dynamic = service
        .with_worker(ScreenWorkerScope::Background, HashSet::new(), |handle| async move {
            let claim = BTreeSet::from([application("com.example.editor")]);
            Ok(handle.claim_resources(&claim).await == Err(ScreenWorkerError::ResourceBusy))
        })
        .await
        .unwrap();
    assert!(dynamic);
    second.cancel();
    assert_eq!(finish(second).await, Err(ScreenWorkerError::Cancelled));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_workspace_claims_block_ancestors_and_descendants_but_permit_siblings() {
    let service = service();
    let root = std::env::temp_dir().join(format!("perry-claims-{}", uuid::Uuid::new_v4()));
    let workspace = root.join("task");
    let path = |path: &std::path::Path| BackgroundTaskResource::Workspace(path.to_string_lossy().into_owned());
    let inner = service.clone();
    let (root_claim, workspace_claim) = (path(&root), path(&workspace));
    let conflicts = [path(&root), path(&workspace.join("output"))];
    let sibling = path(&root.join("task-2"));
    let (overlapping, entered) = service
        .with_worker(ScreenWorkerScope::Foreground, resources(&[workspace_claim]), move |_| async move {
            let mut overlapping = Vec::new();
            for conflict in conflicts {
                let result = inner
                    .with_worker(ScreenWorkerScope::Background, resources(&[conflict]), |_| async {
                        Err(invoked("An overlapping workspace entered its operation"))
                    })
                    .await;
                overlapping.push(result.map(|_: ()| ()));
            }
            let entered = inner
                .with_worker(ScreenWorkerScope::Background, resources(&[sibling]), |_| async { Ok(true) })
                .await;
            Ok((overlapping, entered))
        })
        .await
        .unwrap();
    assert_eq!(
        overlapping,
        [Err(ScreenWorkerError::ResourceBusy), Err(ScreenWorkerError::ResourceBusy)],
        "An overlapping workspace was admitted"
    );
    assert_eq!(entered, Ok(true));
    let reclaimed = service
        .with_worker(ScreenWorkerScope::Background, resources(&[root_claim]), |_| async { Ok(true) })
        .await
        .unwrap();
    assert!(reclaimed);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_operation_that_panics_returns_to_its_caller_and_frees_its_claims() {
    let service = service();
    let resource = resources(&[integration("mail")]);
    let panicked = tokio::time::timeout(
        Duration::from_secs(5),
        service.with_worker(ScreenWorkerScope::Background, resource.clone(), |_| async {
            if std::hint::black_box(true) {
                panic!("a tool bug inside the worker");
            }
            Ok(())
        }),
    )
    .await;
    assert_eq!(panicked, Ok(Err(ScreenWorkerError::Cancelled)));
    let replacement =
        service.with_worker(ScreenWorkerScope::Background, resource, |_| async { Ok(true) }).await.unwrap();
    assert!(replacement);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_canceled_setup_cancels_operation_before_claim_release() {
    let service = service();
    let resource = resources(&[integration("mail")]);
    let (task, mut entered) = parked_worker(&service, resource.clone());
    started(&mut entered, 1).await;
    task.cancel();
    assert_eq!(finish(task).await, Err(ScreenWorkerError::Cancelled));
    let replacement =
        service.with_worker(ScreenWorkerScope::Background, resource, |_| async { Ok(true) }).await.unwrap();
    assert!(replacement);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_old_handle_rejects_claim_after_return() {
    let service = service();
    let handle = service
        .with_worker(ScreenWorkerScope::Background, HashSet::new(), |handle| async { Ok(handle) })
        .await
        .unwrap();
    let claim = BTreeSet::from([BackgroundTaskResource::Workspace("/tmp/perry-worker-service".into())]);
    assert_eq!(
        handle.claim_resources(&claim).await,
        Err(ScreenWorkerError::Retired),
        "retired handle should not claim resources"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_with_workers_stopped_blocks_admission_during_closure_and_reopens_after() {
    let service = service();
    let (parked, mut parked_started) = parked_worker(&service, HashSet::new());
    started(&mut parked_started, 1).await;
    let gate = Gate::new();
    let (entered_sender, mut entered) = mpsc::unbounded_channel();
    let maintenance = {
        let (service, gate) = (service.clone(), gate.clone());
        cancel::spawn(async move {
            service
                .with_workers_stopped(move || async move {
                    let _ = entered_sender.send(());
                    gate.wait().await;
                    Ok(())
                })
                .await
        })
    };
    started(&mut entered, 1).await;

    let during = service
        .with_worker(ScreenWorkerScope::Background, HashSet::new(), |_| async {
            Err(invoked("admission should be closed during maintenance"))
        })
        .await;
    assert_eq!(during.map(|_: ()| ()), Err(ScreenWorkerError::AdmissionClosed));

    gate.release();
    assert_eq!(finish(maintenance).await, Ok(()));
    let reopened =
        service.with_worker(ScreenWorkerScope::Background, HashSet::new(), |_| async { Ok(true) }).await.unwrap();
    assert!(reopened);
    parked.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancelled_maintenance_keeps_admission_closed_until_its_operation_finishes() {
    let service = service();
    let gate = Gate::new();
    let (entered_sender, mut entered) = mpsc::unbounded_channel();
    let (saw_cancel_sender, mut saw_cancel) = mpsc::unbounded_channel();
    let maintenance = {
        let (service, gate) = (service.clone(), gate.clone());
        cancel::spawn(async move {
            service
                .with_workers_stopped(move || async move {
                    let _ = entered_sender.send(());
                    gate.wait().await;
                    let _ = saw_cancel_sender.send(cancel::is_cancelled());
                    Ok(())
                })
                .await
        })
    };
    started(&mut entered, 1).await;
    maintenance.cancel();
    let during = service
        .with_worker(ScreenWorkerScope::Background, HashSet::new(), |_| async {
            Err(invoked("A worker entered while cancelled maintenance was still running"))
        })
        .await;
    assert_eq!(
        during.map(|_: ()| ()),
        Err(ScreenWorkerError::AdmissionClosed),
        "Admission reopened before maintenance finished"
    );
    gate.release();
    assert_eq!(finish(maintenance).await, Err(ScreenWorkerError::Cancelled));
    assert_eq!(saw_cancel.recv().await, Some(true), "Maintenance did not receive caller cancellation");
    let reopened =
        service.with_worker(ScreenWorkerScope::Background, HashSet::new(), |_| async { Ok(true) }).await.unwrap();
    assert!(reopened);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_maintenance_invoked_inside_worker_rejects() {
    let service = service();
    let inner = service.clone();
    let result = service
        .with_worker(ScreenWorkerScope::Background, HashSet::new(), move |_| async move {
            Ok(inner.with_workers_stopped(|| async { Ok(true) }).await
                == Err(ScreenWorkerError::MaintenanceInsideWorker))
        })
        .await
        .unwrap();
    assert!(result);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_uncooperative_operation_surfaces_stop_failure_but_frees_claims() {
    let service = service();
    let resource = resources(&[application("com.example.Uncooperative")]);
    let gate = Gate::new();
    let (started_sender, mut started_receiver) = mpsc::unbounded_channel();
    let task = {
        let (service, gate, resource) = (service.clone(), gate.clone(), resource.clone());
        cancel::spawn(async move {
            service
                .with_worker(ScreenWorkerScope::Background, resource, move |_| async move {
                    let _ = started_sender.send(());
                    gate.wait().await;
                    Ok(())
                })
                .await
        })
    };
    started(&mut started_receiver, 1).await;
    task.cancel();
    assert_eq!(finish(task).await, Err(ScreenWorkerError::OperationDidNotStop));
    let reclaimed = service.with_worker(ScreenWorkerScope::Background, resource, |_| async { Ok(true) }).await.unwrap();
    assert!(reclaimed);
    gate.release();
}

#[tokio::test(flavor = "multi_thread")]
async fn test_maintenance_can_retry_after_an_uncooperative_operation_finishes() {
    let service = service();
    let gate = Gate::new();
    let (entered_sender, mut entered) = mpsc::unbounded_channel();
    let task = {
        let (service, gate) = (service.clone(), gate.clone());
        cancel::spawn(async move {
            service
                .with_worker(ScreenWorkerScope::Background, resources(&[integration("mail")]), move |_| async move {
                    let _ = entered_sender.send(());
                    gate.wait().await;
                    Ok(())
                })
                .await
        })
    };
    started(&mut entered, 1).await;
    let stopped =
        service.with_workers_stopped(|| async { Err(invoked("Maintenance ran before the operation stopped")) }).await;
    assert_eq!(stopped.map(|_: ()| ()), Err(ScreenWorkerError::OperationDidNotStop), "Unconfirmed stop was accepted");
    let blocked = service
        .with_worker(ScreenWorkerScope::Health, HashSet::new(), |_| async {
            Err(invoked("A worker started while maintenance was blocked"))
        })
        .await;
    assert_eq!(
        blocked.map(|_: ()| ()),
        Err(ScreenWorkerError::AdmissionClosed),
        "Admission reopened after a failed stop"
    );
    gate.release();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while tokio::time::Instant::now() < deadline {
        match service.with_workers_stopped(|| async { Ok(()) }).await {
            Ok(()) => {
                let resumed = service
                    .with_worker(ScreenWorkerScope::Background, resources(&[integration("mail")]), |_| async {
                        Ok(true)
                    })
                    .await
                    .unwrap();
                assert!(resumed);
                drop(task);
                return;
            }
            Err(ScreenWorkerError::OperationDidNotStop) => tokio::time::sleep(Duration::from_millis(5)).await,
            Err(error) => panic!("unexpected error: {error:?}"),
        }
    }
    panic!("Maintenance could not recover after the operation completed");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_shutdown_waits_for_entered_maintenance_and_never_reopens_admission() {
    let service = service();
    let gate = Gate::new();
    let (entered_sender, mut entered) = mpsc::unbounded_channel();
    let maintenance = {
        let (service, gate) = (service.clone(), gate.clone());
        cancel::spawn(async move {
            service
                .with_workers_stopped(move || async move {
                    let _ = entered_sender.send(());
                    gate.wait().await;
                    Ok(())
                })
                .await
        })
    };
    started(&mut entered, 1).await;
    let shutdown = {
        let service = service.clone();
        cancel::spawn(async move { service.shutdown().await })
    };
    let (returned_sender, mut returned) = mpsc::unbounded_channel::<()>();
    let watcher = tokio::spawn(async move {
        let result = shutdown.join().await;
        let _ = returned_sender.send(());
        result
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(50), returned.recv()).await.is_err(),
        "shutdown returned before maintenance finished"
    );
    gate.release();
    assert_eq!(finish(maintenance).await, Ok(()));
    assert_eq!(tokio::time::timeout(Duration::from_secs(1), watcher).await.unwrap().unwrap(), Some(Ok(())));
    let after = service
        .with_worker(ScreenWorkerScope::Background, HashSet::new(), |_| async {
            Err(invoked("Shutdown reopened worker admission"))
        })
        .await;
    assert_eq!(after.map(|_: ()| ()), Err(ScreenWorkerError::AdmissionClosed), "Shutdown accepted a new worker");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_retired_worker_cannot_report_success_after_ignoring_cancellation() {
    let service = service();
    let task = cancel::spawn(async move {
        service
            .with_worker(ScreenWorkerScope::Background, HashSet::new(), |worker| async move { worker.retire().await })
            .await
    });
    assert_eq!(finish(task).await, Err(ScreenWorkerError::Cancelled));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_maintenance_cannot_await_its_own_shutdown() {
    let service = service();
    let inner = service.clone();
    let rejected = service
        .with_workers_stopped(move || async move {
            Ok(inner.shutdown().await == Err(ScreenWorkerError::MaintenanceInsideWorker))
        })
        .await
        .unwrap();
    assert!(rejected);
}

#[tokio::test]
async fn a_bundle_without_drivers_gives_workers_whose_driver_is_unavailable() {
    let folder = std::env::temp_dir().join(format!("perry-bundled-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(folder.join("resources")).unwrap();
    let service = ScreenWorkerService::bundled(BundledDrivers {
        host_directory: folder.clone(),
        resources_directory: folder.join("resources"),
        support_directory: Some(folder.join("support")),
        host_bundle_id: None,
        workspace: Arc::new(MemoryWorkspace::default()),
        code_identity: Arc::new(FixedCodeIdentity::default()),
    });
    let result = service
        .with_worker(ScreenWorkerScope::Background, HashSet::new(), |handle| async move {
            handle.capture(None, false).await.map(|_| ())
        })
        .await;
    std::fs::remove_dir_all(&folder).unwrap();
    let expected = ScreenDriverError::Unavailable;
    assert_eq!(result, Err(ScreenWorkerError::Driver(expected)));
}
