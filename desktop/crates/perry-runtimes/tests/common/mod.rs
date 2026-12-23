#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use perry_platform::identity::{AnchoredFileSystem, FileIdentity, SystemAnchoredFileSystem};
use perry_runtimes::file_url::FileUrl;

pub fn fixture_executable() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_perry-runtimes-fixture"))
}

/// Launches the fixture once and waits for it, so the first launch's one-time cost (on Windows,
/// the antivirus scan of a freshly built executable) is not charged to a test's deadline.
pub fn warm_fixture() {
    static WARM: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    WARM.get_or_init(|| {
        let status = std::process::Command::new(fixture_executable()).args(["sleep", "0"]).status().unwrap();
        assert!(status.success(), "the fixture failed to start");
    });
}

pub fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

pub struct TempDirectory {
    _holder: tempfile::TempDir,
    pub path: PathBuf,
}

impl TempDirectory {
    pub fn new(prefix: &str) -> Self {
        let holder = tempfile::Builder::new().prefix(prefix).tempdir().unwrap();
        let path = SystemAnchoredFileSystem.resolve(holder.path());
        Self { _holder: holder, path }
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    pub fn url(&self) -> FileUrl {
        FileUrl::from_native(&self.path, true)
    }
}

pub fn directory_url(path: &Path) -> FileUrl {
    FileUrl::from_native(path, true)
}

pub fn identity(path: &Path) -> FileIdentity {
    SystemAnchoredFileSystem.identity(path).unwrap()
}

pub fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

pub fn symlink_directory(link: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    junction(link, target);
}

#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J failed");
}

#[derive(Debug, Default)]
pub struct LockedValue<T>(Mutex<T>);

impl<T: Clone> LockedValue<T> {
    pub fn new(value: T) -> Self {
        Self(Mutex::new(value))
    }

    pub fn get(&self) -> T {
        self.0.lock().unwrap().clone()
    }

    pub fn set(&self, value: T) {
        *self.0.lock().unwrap() = value;
    }
}

pub const SEEDED_SECRET: &str = "perry-auth-fixture-secret-7f2a";

pub struct AuthenticationProcessFixture {
    pub executable: PathBuf,
    pub codex_home: PathBuf,
    directory: PathBuf,
    launch_marker: PathBuf,
}

#[derive(Default)]
pub struct FixtureOptions<'a> {
    pub stdout: &'a str,
    pub stderr: &'a str,
    pub exit_code: i32,
    pub waits_for_cancellation: bool,
    pub delay_seconds: f64,
}

impl AuthenticationProcessFixture {
    pub fn new(options: FixtureOptions) -> Self {
        let directory = std::env::temp_dir().join(format!("perry-auth-process-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let launch_marker = directory.join("launched");
        let name = if cfg!(windows) { "cli-fixture.exe" } else { "cli-fixture" };
        let executable = directory.join(name);
        let codex_home = directory.join("codex-home");
        std::fs::create_dir_all(&codex_home).unwrap();
        place_fake(&fixture_executable(), &executable);
        let config = serde_json::json!({
            "marker": launch_marker.to_string_lossy(),
            "stdout": options.stdout,
            "stderr": options.stderr,
            "exitCode": options.exit_code,
            "waitsForCancellation": options.waits_for_cancellation,
            "delaySeconds": options.delay_seconds,
        });
        std::fs::write(format!("{}.fixture.json", executable.display()), config.to_string()).unwrap();
        Self { executable, codex_home, directory, launch_marker }
    }

    pub fn was_launched(&self) -> bool {
        self.launch_marker.exists()
    }

    pub async fn wait_until_launched(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while !self.was_launched() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.was_launched()
    }
}

impl Drop for AuthenticationProcessFixture {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while std::fs::remove_dir_all(&self.directory).is_err() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

pub fn shared<T>(value: T) -> Arc<T> {
    Arc::new(value)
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
