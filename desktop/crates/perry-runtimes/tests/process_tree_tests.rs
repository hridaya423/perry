mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use perry_platform::child_process::{
    ChildProcess, LaunchRequest, ProcessLauncher, SignalTarget, StopSignal, SystemProcessLauncher, process_exists,
};

fn launch(arguments: &[&str]) -> Box<dyn ChildProcess> {
    warm_fixture();
    let request = LaunchRequest {
        executable: fixture_executable(),
        arguments: args(arguments),
        working_directory: None,
        environment: std::env::vars().collect(),
    };
    SystemProcessLauncher.launch(&request).unwrap()
}

fn wait_for_marker(path: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !path.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::read_to_string(path).unwrap()
}

fn gone_within(pid: u32, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while process_exists(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    !process_exists(pid)
}

struct Reaper(Vec<u32>);

impl Drop for Reaper {
    fn drop(&mut self) {
        for pid in self.0.iter().filter(|pid| process_exists(**pid)) {
            #[cfg(unix)]
            let _ = std::process::Command::new("kill").args(["-KILL", &pid.to_string()]).status();
            #[cfg(windows)]
            let _ = std::process::Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).status();
        }
    }
}

fn tree(directory: &TempDirectory) -> (Box<dyn ChildProcess>, u32, Reaper) {
    let marker = directory.join("pids");
    let process = launch(&["spawn-descendant", marker.to_str().unwrap(), "0"]);
    let pids: Vec<u32> = wait_for_marker(&marker).split(' ').filter_map(|word| word.parse().ok()).collect();
    assert_eq!(pids.len(), 2);
    assert_eq!(pids[0], process.id());
    let grandchild = pids[1];
    assert!(process_exists(grandchild));
    (process, grandchild, Reaper(pids))
}

#[test]
fn killing_the_group_ends_every_descendant() {
    let directory = TempDirectory::new("perry-process-tree");
    let (process, grandchild, _reaper) = tree(&directory);
    process.send(SignalTarget::Group(process.group().unwrap()), StopSignal::Kill).unwrap();
    assert!(gone_within(grandchild, Duration::from_secs(5)), "a grandchild outlived the group kill");
    process.wait().unwrap();
    assert!(!process.group_is_running());
}

#[test]
#[cfg(windows)]
fn dropping_the_process_ends_every_descendant() {
    let directory = TempDirectory::new("perry-process-tree");
    let (process, grandchild, _reaper) = tree(&directory);
    let pid = process.id();
    drop(process);
    assert!(gone_within(grandchild, Duration::from_secs(5)), "a grandchild outlived the closed job");
    assert!(gone_within(pid, Duration::from_secs(5)), "the child outlived the closed job");
}

#[test]
fn a_kill_is_not_held_up_by_a_thread_waiting_for_the_process() {
    let process: Arc<dyn ChildProcess> = Arc::from(launch(&["sleep", "30"]));
    let _reaper = Reaper(vec![process.id()]);
    let waiter = {
        let process = process.clone();
        std::thread::spawn(move || process.wait())
    };
    std::thread::sleep(Duration::from_millis(200));
    let (sent, received) = std::sync::mpsc::channel();
    {
        let process = process.clone();
        std::thread::spawn(move || sent.send(process.send(SignalTarget::Process(process.id()), StopSignal::Kill)));
    }
    let result = received.recv_timeout(Duration::from_secs(5)).expect("the kill waited for the blocked wait");
    result.unwrap();
    assert!(waiter.join().unwrap().is_ok());
    assert!(!process.is_running());
}

#[test]
#[cfg(unix)]
fn terminate_is_a_request_the_process_can_answer() {
    let directory = TempDirectory::new("perry-process-tree");
    let marker = directory.join("ready");
    let process = launch(&["trap-exit-zero-then-mark", marker.to_str().unwrap()]);
    let _reaper = Reaper(vec![process.id()]);
    wait_for_marker(&marker);
    process.send(SignalTarget::Group(process.group().unwrap()), StopSignal::Terminate).unwrap();
    assert_eq!(process.wait().unwrap(), 0, "Terminate must be SIGTERM, which the fixture answers with exit 0");
}
