mod cua_support;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use perry_brain::cancel;
use perry_drivers::ScreenWorker;
use perry_drivers::cua::client::CuaDriverClient;
use perry_drivers::models::computer_action::{ComputerAction, ComputerTarget, Operation};
use perry_drivers::models::screen::{ScreenDriverError, ScreenTargetHint, ScreenWorkerError, ScreenWorkerScope};
use perry_drivers::worker::{ScreenWorkerHandle, ScreenWorkerService};
use perry_platform::child_process::process_exists;
use cua_support::Fixture;
use tokio::sync::mpsc;

fn make_fixture(shared_target: bool) -> (ScreenWorkerService, Fixture) {
    let fixture = Fixture::new();
    fixture.marker("workers");
    if shared_target {
        fixture.write("shared-target", "");
    }
    let finder = fixture.path().join("finder");
    let shared = fixture.path().join("shared-target");
    let mut configuration = fixture.configuration("dev.perry.PerryTests");
    configuration.bundle_identifier = Some(Arc::new(move |pid| {
        Some(if finder.exists() {
            "com.apple.finder".to_owned()
        } else if shared.exists() {
            "fixture.shared".to_owned()
        } else {
            format!("fixture.{pid}")
        })
    }));
    let service = ScreenWorkerService::new(Arc::new(move |options| {
        CuaDriverClient::new(Some(configuration.clone()), options)
    }));
    (service, fixture)
}

async fn teardown(service: &ScreenWorkerService, fixture: &Fixture) {
    service.shutdown().await.unwrap();
    for entry in std::fs::read_dir(fixture.path()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        let Some(pid) = name.strip_prefix("pid-") else { continue };
        let pid: u32 = pid.parse().unwrap();
        assert!(pid > 1 && pid != std::process::id());
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while process_exists(pid) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!process_exists(pid), "driver process {pid} outlived shutdown");
    }
}

fn request_logs(fixture: &Fixture) -> Vec<(String, String)> {
    std::fs::read_dir(fixture.path())
        .unwrap()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("requests-").then(|| (name, std::fs::read_to_string(entry.path()).unwrap_or_default()))
        })
        .collect()
}

fn calls<'a>(requests: &'a str, tool: &str) -> Vec<&'a str> {
    let needle = format!("\"name\":\"{tool}\"");
    requests.lines().filter(|line| line.contains(&needle)).collect()
}

type Captures = Arc<Mutex<HashMap<usize, (ScreenWorkerHandle, i32)>>>;

#[tokio::test(flavor = "multi_thread")]
async fn test_three_workers_have_independent_retirement() {
    let (service, fixture) = make_fixture(false);
    let captures: Captures = Arc::default();
    let (ready_sender, mut ready) = mpsc::unbounded_channel();
    let tasks: Vec<_> = (0..3)
        .map(|index| {
            let (service, captures, ready) = (service.clone(), captures.clone(), ready_sender.clone());
            cancel::spawn(async move {
                service
                    .with_worker(ScreenWorkerScope::Background, HashSet::new(), move |worker| async move {
                        let capture = worker.capture(None, true).await?;
                        captures.lock().unwrap().insert(index, (worker.clone(), capture.target.process_id));
                        let _ = ready.send(());
                        cancel::sleep(Duration::from_secs(60)).await.map_err(|_| ScreenWorkerError::Cancelled)
                    })
                    .await
            })
        })
        .collect();
    tokio::time::timeout(Duration::from_secs(5), async {
        for _ in 0..3 {
            ready.recv().await.unwrap();
        }
    })
    .await
    .expect("Worker setup did not finish");
    let all = captures.lock().unwrap().clone();
    assert_eq!(all.values().map(|(_, pid)| *pid).collect::<HashSet<_>>().len(), 3);
    let fourth = service
        .with_worker(ScreenWorkerScope::Background, HashSet::new(), |_| async {
            panic!("Fourth worker operation was invoked")
        })
        .await;
    assert_eq!(fourth.map(|_: ()| ()), Err(ScreenWorkerError::CapacityReached), "Fourth worker was admitted");
    let first = all[&0].0.clone();
    tokio::time::timeout(Duration::from_secs(1), first.retire())
        .await
        .expect("Retirement exceeded its deadline")
        .unwrap();
    assert_eq!(
        first.capture(None, true).await.map(|_| ()),
        Err(ScreenWorkerError::Retired),
        "A retired worker captured"
    );
    for index in [1, 2] {
        let (active, pid) = &all[&index];
        assert_eq!(active.capture(None, true).await.unwrap().target.process_id, *pid);
    }
    for task in &tasks {
        task.cancel();
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        for task in tasks {
            let _ = task.join().await;
        }
    })
    .await
    .expect("Worker scopes did not acknowledge cancellation");
    teardown(&service, &fixture).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_resource_conflict_blocks_pixels_and_text_before_dispatch() {
    let (service, fixture) = make_fixture(true);
    let captures: Captures = Arc::default();
    let (entered_sender, mut entered) = mpsc::unbounded_channel();
    let first = {
        let (service, captures) = (service.clone(), captures.clone());
        cancel::spawn(async move {
            service
                .with_worker(ScreenWorkerScope::Background, HashSet::new(), move |worker| async move {
                    let capture = worker.capture(None, true).await?;
                    captures.lock().unwrap().insert(0, (worker.clone(), capture.target.process_id));
                    let _ = entered_sender.send(());
                    cancel::sleep(Duration::from_secs(60)).await.map_err(|_| ScreenWorkerError::Cancelled)
                })
                .await
        })
    };
    tokio::time::timeout(Duration::from_secs(5), entered.recv()).await.expect("First worker did not capture");
    for insert in [false, true] {
        let result = service
            .with_worker(ScreenWorkerScope::Dictation, HashSet::new(), move |worker| async move {
                let target =
                    ScreenTargetHint { bundle_id: Some("fixture.shared".into()), ..ScreenTargetHint::default() };
                if insert {
                    worker.insert_text("must not be sent", &target).await?;
                } else {
                    worker.capture(Some(&target), true).await?;
                }
                Ok(())
            })
            .await;
        assert_eq!(result, Err(ScreenWorkerError::ResourceBusy), "Conflicting application was accepted");
    }
    let first_pid = captures.lock().unwrap()[&0].1;
    let rejected: Vec<_> =
        request_logs(&fixture).into_iter().filter(|(name, _)| *name != format!("requests-{first_pid}")).collect();
    assert_eq!(rejected.len(), 2);
    for (_, requests) in &rejected {
        assert!(!calls(requests, "list_windows").is_empty(), "{requests}");
        assert!(calls(requests, "get_window_state").is_empty(), "{requests}");
        assert!(calls(requests, "type_text").is_empty(), "{requests}");
    }
    first.cancel();
    tokio::time::timeout(Duration::from_secs(2), first.join()).await.expect("first worker did not stop");
    teardown(&service, &fixture).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_missed_click_target_keeps_the_worker_alive() {
    let (service, fixture) = make_fixture(false);
    service
        .with_worker(ScreenWorkerScope::Foreground, HashSet::new(), |worker| async move {
            worker.capture(None, true).await?;
            let missing = ComputerAction::new(
                "missing",
                Operation::Click(ComputerTarget::Label { label: "Missing".into(), point: None }),
            );
            let result = worker.execute(&missing).await;
            assert_eq!(
                result.map(|_| ()),
                Err(ScreenWorkerError::Driver(ScreenDriverError::TargetNotFound)),
                "A click on a missing control must fail"
            );
            worker.capture(None, true).await?;
            Ok(())
        })
        .await
        .unwrap();
    teardown(&service, &fixture).await;
}
