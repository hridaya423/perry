mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::*;
use perry_platform::child_process::{
    ProcessLauncher, SignalTarget, StopSignal, SystemProcessLauncher, kill_group_leader, process_exists,
};
use perry_runtimes::cli_runtime::{
    DEFAULT_MAXIMUM_OUTPUT_BYTES, ProcessOutput, ProcessProfile, run_process, stop_process,
};
use perry_runtimes::{CancellationToken, RuntimeError};

async fn run_fixture(
    arguments: &[&str],
    timeout: f64,
    maximum_output_bytes: usize,
) -> Result<ProcessOutput, RuntimeError> {
    warm_fixture();
    run_process(
        &fixture_executable(),
        &args(arguments),
        timeout,
        None,
        &ProcessProfile::Standard,
        maximum_output_bytes,
        &CancellationToken::new(),
    )
    .await
}

fn spawn_fixture(
    arguments: Vec<String>,
    cancel: CancellationToken,
) -> tokio::task::JoinHandle<Result<ProcessOutput, RuntimeError>> {
    warm_fixture();
    tokio::spawn(async move {
        run_process(
            &fixture_executable(),
            &arguments,
            5.0,
            None,
            &ProcessProfile::Standard,
            DEFAULT_MAXIMUM_OUTPUT_BYTES,
            &cancel,
        )
        .await
    })
}

async fn wait_for_file(path: &Path, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while !path.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn scratch_directory() -> TempDirectory {
    TempDirectory::new("perry-cli-lifetime")
}

#[tokio::test(flavor = "multi_thread")]
async fn test_natural_completion_observed_after_deadline_cannot_return_success() {
    match run_fixture(&["sleep", "0.003"], 0.001, DEFAULT_MAXIMUM_OUTPUT_BYTES).await {
        Ok(_) => panic!("Completion observed after the deadline must not be accepted"),
        Err(error) => assert!(error.to_string().contains("timeout"), "{error}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_timeout_cannot_become_success_when_termination_handler_exits_zero() {
    match run_fixture(&["trap-exit-zero-and-loop"], 0.2, DEFAULT_MAXIMUM_OUTPUT_BYTES).await {
        Ok(result) => panic!("A timed-out command returned exit code {}", result.exit_code),
        Err(error) => assert!(error.to_string().contains("timeout"), "{error}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_pre_canceled_process_does_not_attempt_launch() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    let result = run_process(
        Path::new("/must-not-launch/missing-runtime"),
        &[],
        1.0,
        None,
        &ProcessProfile::Standard,
        DEFAULT_MAXIMUM_OUTPUT_BYTES,
        &cancel,
    )
    .await;
    match result {
        Err(RuntimeError::Cancelled) => {}
        Err(error) => panic!("Expected cancellation before launch, got {error}"),
        Ok(_) => panic!("A canceled process request must not launch"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_inherited_output_descriptor_cannot_outlive_the_deadline() {
    let directory = tempfile::tempdir().unwrap();
    let release = directory.path().join("release");
    let release_text = release.display().to_string();
    let started = Instant::now();
    let result = tokio::time::timeout(
        Duration::from_secs(120),
        run_fixture(&["orphan-output", &release_text], 5.0, DEFAULT_MAXIMUM_OUTPUT_BYTES),
    )
    .await
    .expect("run_process waited for an output descriptor the deadline should have cut off");
    match result {
        Ok(_) => panic!("Unclosed output cannot be accepted as a complete result"),
        Err(error) => assert!(error.to_string().contains("output did not close before the timeout"), "{error}"),
    }
    assert!(started.elapsed() >= Duration::from_secs(5));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_both_streams_preserve_trailing_bytes() {
    let result =
        run_fixture(&["streams", "262144", "stdout-tail", "262144", "stderr-tail"], 3.0, DEFAULT_MAXIMUM_OUTPUT_BYTES)
            .await
            .unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stdout.len(), 262144 + "stdout-tail".len());
    assert_eq!(result.stderr.len(), 262144 + "stderr-tail".len());
    assert!(result.stdout.ends_with("stdout-tail"));
    assert!(result.stderr.ends_with("stderr-tail"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_output_overflow_on_either_stream_fails_instead_of_returning_partial_output() {
    for arguments in [["streams", "16384", "", "0", ""], ["streams", "0", "", "16384", ""]] {
        match run_fixture(&arguments, 1.0, 4096).await {
            Ok(_) => panic!("Oversized output must fail"),
            Err(error) => assert!(error.to_string().contains("output exceeded its byte limit"), "{error}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_output_exactly_at_the_limit_is_complete_on_both_streams() {
    let result = run_fixture(&["streams", "4096", "", "4096", ""], 1.0, 4096).await.unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stdout.len(), 4096);
    assert_eq!(result.stderr.len(), 4096);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_invalid_utf8_fails_instead_of_becoming_empty_output() {
    match run_fixture(&["invalid-utf8"], 1.0, DEFAULT_MAXIMUM_OUTPUT_BYTES).await {
        Ok(_) => panic!("Invalid UTF-8 must not be silently replaced by an empty result"),
        Err(error) => assert!(error.to_string().contains("not valid UTF-8"), "{error}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancellation_terminates_and_reaps_the_launched_worker_within_budget() {
    let directory = scratch_directory();
    let marker = directory.join("pid");
    let cancel = CancellationToken::new();
    let task = spawn_fixture(args(&["pid-then-sleep", marker.to_str().unwrap()]), cancel.clone());
    wait_for_file(&marker, Duration::from_secs(2)).await;
    let pid: u32 = std::fs::read_to_string(&marker).unwrap().parse().unwrap();
    let canceled = Instant::now();
    cancel.cancel();
    match task.await.unwrap() {
        Err(RuntimeError::Cancelled) => {}
        Err(error) => panic!("Expected cancellation, got {error}"),
        Ok(_) => panic!("Canceled worker must not return output"),
    }
    assert!(canceled.elapsed() < Duration::from_millis(500));
    assert!(!process_exists(pid));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_foundation_launch_creates_a_dedicated_process_group() {
    let result = run_fixture(&["print-pid-and-group"], 1.0, DEFAULT_MAXIMUM_OUTPUT_BYTES).await.unwrap();
    let identifiers: Vec<u32> = result.stdout.split_whitespace().filter_map(|word| word.parse().ok()).collect();
    assert_eq!(identifiers.len(), 2);
    assert_eq!(identifiers.first(), identifiers.last());
    assert_ne!(identifiers.last().copied(), kill_group_leader(std::process::id()).unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancellation_also_stops_the_worker_descendant() {
    assert_descendant_stops(false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancellation_escalates_when_the_worker_descendant_ignores_termination() {
    assert_descendant_stops(true).await;
}

struct DescendantGuard {
    parent: u32,
    child: u32,
}

impl Drop for DescendantGuard {
    fn drop(&mut self) {
        if kill_group_leader(self.child).ok().flatten() == Some(self.parent) {
            #[cfg(unix)]
            let _ = std::process::Command::new("kill").args(["-KILL", &self.child.to_string()]).status();
            #[cfg(windows)]
            let _ = std::process::Command::new("taskkill").args(["/F", "/PID", &self.child.to_string()]).status();
        }
    }
}

async fn assert_descendant_stops(ignoring_termination: bool) {
    let directory = scratch_directory();
    let marker: PathBuf = directory.join("pids");
    let cancel = CancellationToken::new();
    let task = spawn_fixture(
        args(&["spawn-descendant", marker.to_str().unwrap(), if ignoring_termination { "1" } else { "0" }]),
        cancel.clone(),
    );
    wait_for_file(&marker, Duration::from_secs(2)).await;
    let identifiers: Vec<u32> =
        std::fs::read_to_string(&marker).unwrap().split(' ').filter_map(|word| word.parse().ok()).collect();
    assert_eq!(identifiers.len(), 2);
    let parent = identifiers[0];
    let child = identifiers[1];
    assert_eq!(kill_group_leader(child).unwrap(), Some(parent));
    let _guard = DescendantGuard { parent, child };
    let canceled = Instant::now();
    cancel.cancel();
    match task.await.unwrap() {
        Err(RuntimeError::Cancelled) => {}
        Err(error) => panic!("Cancellation must propagate: {error}"),
        Ok(_) => panic!("Cancellation must propagate"),
    }
    let reap_deadline = canceled + Duration::from_millis(500);
    while process_exists(child) && Instant::now() < reap_deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(!process_exists(child));
    assert!(canceled.elapsed() < Duration::from_millis(500));
}

#[test]
fn test_termination_signal_failure_still_attempts_forced_cleanup() {
    warm_fixture();
    let request = perry_platform::child_process::LaunchRequest {
        executable: fixture_executable(),
        arguments: args(&["sleep", "30"]),
        working_directory: None,
        environment: std::env::vars().collect(),
    };
    let process = SystemProcessLauncher.launch(&request).unwrap();
    let pid = process.id();
    assert_eq!(kill_group_leader(pid).unwrap(), Some(pid));
    let mut signals: Vec<StopSignal> = Vec::new();
    let result = stop_process(process.as_ref(), Some(pid), &mut |target: SignalTarget, signal: StopSignal| {
        signals.push(signal);
        if signal == StopSignal::Terminate {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        process.send(target, signal)
    });
    let still_running = process.is_running();
    if still_running {
        process.send(SignalTarget::Process(pid), StopSignal::Kill).unwrap();
        process.wait().unwrap();
    }
    result.unwrap();
    assert!(signals.contains(&StopSignal::Terminate));
    assert!(signals.contains(&StopSignal::Kill));
    assert!(!still_running);
}
