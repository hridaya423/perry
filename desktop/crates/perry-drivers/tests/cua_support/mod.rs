#![allow(dead_code)]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use perry_brain::cancel::CancelToken;
use perry_drivers::cua::client::{CuaClientOptions, CuaDriverClient};
use perry_drivers::cua::configuration::{CuaDriverConfiguration, EXECUTABLE_NAME};
use perry_drivers::models::computer_action::ComputerAction;
use perry_drivers::models::screen::DriverError;
use perry_platform::child_process::process_exists;
use perry_runtimes::execution_plan::{ComputerCommand, Selector};
use serde_json::Value;

/// How long a fake may take to start: Swift's 3 s, but 10 s on Windows, where a freshly linked
/// executable is scanned before it runs (2.5 to 3.3 s measured with the suite in parallel).
const WAIT: Duration = Duration::from_secs(if cfg!(windows) { 10 } else { 3 });

/// A test folder holding the fake driver as `cua-driver`, with the marker files it reads.
pub struct Fixture {
    pub directory: tempfile::TempDir,
}

impl Fixture {
    pub fn new() -> Self {
        let directory = tempfile::Builder::new().prefix("perry-cua-tests-").tempdir().unwrap();
        let fake = Path::new(env!("CARGO_BIN_EXE_perry-cua-fake"));
        let executable = directory.path().join(EXECUTABLE_NAME);
        // macOS syspolicyd kills an exec whose hard-linked sibling was just deleted.
        place_fake(fake, &executable);
        Self { directory }
    }

    pub fn path(&self) -> &Path {
        self.directory.path()
    }

    pub fn executable(&self) -> PathBuf {
        self.path().join(EXECUTABLE_NAME)
    }

    /// The fake's windows belong to pid 4242; on Linux it names no app, like cua-driver 0.46.1,
    /// so the app comes from this lookup, as it comes from the workspace in Perry.
    pub fn configuration(&self, host_bundle_id: &str) -> CuaDriverConfiguration {
        let mut configuration =
            CuaDriverConfiguration::new(self.executable(), self.path().join("capabilities.yaml"), host_bundle_id);
        let root = self.path().to_path_buf();
        configuration.bundle_identifier = Some(std::sync::Arc::new(move |pid| match pid {
            777 => Some(shell_app().to_owned()),
            4242 => Some(match std::fs::read_to_string(root.join("finder")) {
                Ok(text) if text.trim().is_empty() => "com.apple.finder".to_owned(),
                Ok(text) => text.trim().to_owned(),
                Err(_) => "com.example.Editor".to_owned(),
            }),
            _ => None,
        }));
        configuration
    }

    pub fn client(&self) -> CuaDriverClient {
        self.client_with(CuaClientOptions::default(), "dev.perry.PerryTests")
    }

    pub fn client_with(&self, options: CuaClientOptions, host_bundle_id: &str) -> CuaDriverClient {
        CuaDriverClient::new(Some(self.configuration(host_bundle_id)), options)
    }

    pub fn marker(&self, name: &str) {
        std::fs::write(self.path().join(name), [1u8]).unwrap();
    }

    pub fn write(&self, name: &str, contents: &str) {
        std::fs::write(self.path().join(name), contents).unwrap();
    }

    pub fn exists(&self, name: &str) -> bool {
        self.path().join(name).exists()
    }

    pub fn request_lines(&self) -> Vec<String> {
        std::fs::read_to_string(self.path().join("requests.log"))
            .map(|content| content.lines().filter(|line| !line.is_empty()).map(str::to_owned).collect())
            .unwrap_or_default()
    }

    pub fn requests(&self) -> Vec<Value> {
        self.request_lines().iter().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    pub fn has_request(&self, fragment: &str) -> bool {
        self.request_lines().iter().any(|line| line.contains(fragment))
    }

    pub fn start_count(&self) -> usize {
        std::fs::read_to_string(self.path().join("starts")).ok().and_then(|text| text.trim().parse().ok()).unwrap_or(0)
    }

    pub fn process_id(&self, start: usize) -> u32 {
        let content = std::fs::read_to_string(self.path().join(format!("pid-{start}"))).unwrap();
        let pid: u32 = content.trim().parse().unwrap();
        assert!(pid > 1 && pid != std::process::id(), "fixture returned an unsafe process ID");
        pid
    }

    pub fn process_id_if_present(&self, start: usize) -> Option<u32> {
        self.exists(&format!("pid-{start}")).then(|| self.process_id(start))
    }

    pub async fn wait_for_request(&self, fragment: &str, count: usize) {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            if self.request_lines().iter().filter(|line| line.contains(fragment)).count() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let files: Vec<String> = std::fs::read_dir(self.path())
            .map(|entries| entries.filter_map(Result::ok).map(|entry| entry.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        panic!("request {fragment} did not occur {count} time(s); starts={} files={files:?} requests={:?}", self.start_count(), self.request_lines());
    }

    pub async fn wait_for_start_count(&self, expected: usize) {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            if self.start_count() >= expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected {expected} driver starts, found {}", self.start_count());
    }

    pub async fn wait_for_marker(&self, name: &str) {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            if self.exists(name) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("marker {name} did not appear");
    }
}

impl Default for Fixture {
    fn default() -> Self {
        Self::new()
    }
}

/// The desktop shell's app on this system, which the fake lists as pid 777 with `shell-window`.
pub fn shell_app() -> &'static str {
    if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "com.apple.WindowManager"
    } else {
        "org.gnome.Shell.desktop"
    }
}

pub fn process_has_exited(pid: u32) -> bool {
    !process_exists(pid)
}

pub async fn wait_for_process_exit(pid: u32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if process_has_exited(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    process_has_exited(pid)
}

pub fn terminate_test_owned_process(pid: u32) {
    if !process_has_exited(pid) {
        let _ = perry_platform::process::terminate(pid);
    }
}

pub fn click_action(id: &str) -> ComputerAction {
    ComputerAction::from_command(id, &ComputerCommand::Click(Selector::WindowPixels { x: 12.0, y: 20.0 }), None).unwrap()
}

/// Runs `future` as a task that was cancelled before it started.
pub async fn pre_cancelled<F: Future>(future: F) -> F::Output {
    let token = CancelToken::new();
    token.cancel();
    token.scope(future).await
}

/// `retireWithinDeadline`: retirement must finish within one second.
pub async fn retire_within_deadline(client: &CuaDriverClient, cancel_caller: bool) -> Result<(), DriverError> {
    let token = CancelToken::new();
    if cancel_caller {
        token.cancel();
    }
    tokio::time::timeout(Duration::from_secs(1), token.scope(client.retire()))
        .await
        .expect("worker retirement did not complete")
}

/// Places the fake at `executable`. A copy made in this process can fail to exec with ETXTBSY
/// while a concurrent fork still holds its write descriptor, so a temp folder on another file
/// system gets one copy written by a separate `cp` process, and each fixture hard-links to it.
fn place_fake(fake: &Path, executable: &Path) {
    if cfg!(target_os = "macos") {
        std::fs::copy(fake, executable).unwrap();
        return;
    }
    if std::fs::hard_link(fake, executable).is_ok() {
        return;
    }
    static STAGED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let staged = STAGED.get_or_init(|| {
        let folder = std::env::temp_dir().join(format!("perry-fake-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let staged = folder.join(fake.file_name().unwrap());
        if cfg!(unix) {
            assert!(std::process::Command::new("cp").arg(fake).arg(&staged).status().unwrap().success());
        } else {
            std::fs::copy(fake, &staged).unwrap();
        }
        staged
    });
    if std::fs::hard_link(staged, executable).is_err() {
        std::fs::copy(staged, executable).unwrap();
    }
}
