//! `LocalEngine`: runs the pinned `llama-server` on a loopback port with a private API key,
//! one lane at a time, and stops it when idle, under memory pressure or when Perry quits.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use perry_brain::http::{HttpRequest, ReqwestLineStreaming};
use perry_platform::child_process::{
    ChildProcess, LaunchRequest, ProcessLauncher, SignalTarget, StopSignal, SystemProcessLauncher,
};
use url::Url;

use crate::brain::runtimes::RuntimePin;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Interactive,
    Deep { use_mtp: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub weights: PathBuf,
    pub projector: Option<PathBuf>,
    pub draft: Option<PathBuf>,
}

impl Model {
    pub fn new(weights: impl Into<PathBuf>, projector: Option<PathBuf>) -> Self {
        Self { weights: weights.into(), projector, draft: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub base_url: Url,
    pub api_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    Unhealthy,
    NoFreePort,
    /// The key file or the launch failed; Swift throws the Foundation error.
    Failed(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unhealthy => {
                f.write_str("The operation couldn’t be completed. (Perry.LocalEngine.EngineError error 0.)")
            }
            Self::NoFreePort => {
                f.write_str("The operation couldn’t be completed. (Perry.LocalEngine.EngineError error 1.)")
            }
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for EngineError {}

/// `STATUS_DLL_NOT_FOUND`: Windows could not load a library the server needs before it ran.
pub const DLL_NOT_FOUND: i32 = 0xC000_0135_u32 as i32;

/// What the person sees when the server needs Microsoft's Visual C++ runtime and it is missing.
pub const MISSING_RUNTIME: &str = "The on-device brain needs Microsoft’s Visual C++ runtime. Install it from https://aka.ms/vc14/vc_redist.x64.exe, then ask again.";

pub type Launch = Arc<dyn Fn(&Path, &[String]) -> std::io::Result<Box<dyn ChildProcess>> + Send + Sync>;
pub type Health = Arc<dyn Fn(Url) -> BoxFuture<'static, bool> + Send + Sync>;
pub type FreePort = Arc<dyn Fn() -> Option<u16> + Send + Sync>;

pub const CONTEXT_TOKENS: i64 = 32768;

type Starting = Shared<BoxFuture<'static, Result<Endpoint, EngineError>>>;

#[derive(Default)]
struct State {
    process: Option<Box<dyn ChildProcess>>,
    idle_exit: Option<tokio::task::JoinHandle<()>>,
    starting: Option<Starting>,
    endpoint: Option<Endpoint>,
    lane: Option<Lane>,
}

struct Inner {
    binary: PathBuf,
    directory: PathBuf,
    launch: Launch,
    health: Health,
    health_budget: Duration,
    free_port: FreePort,
    state: Mutex<State>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
        stop_state(state, &self.directory);
    }
}

#[derive(Clone)]
pub struct LocalEngine {
    inner: Arc<Inner>,
}

fn stop_state(state: &mut State, directory: &Path) {
    if let Some(idle) = state.idle_exit.take() {
        idle.abort();
    }
    if let Some(process) = state.process.take()
        && process.is_running()
    {
        let target = process.group().map_or(SignalTarget::Process(process.id()), SignalTarget::Group);
        let _ = process.send(target, StopSignal::Terminate);
    }
    state.endpoint = None;
    state.lane = None;
    let _ = std::fs::remove_file(directory.join("api-key"));
    let _ = std::fs::remove_file(directory.join("server.pid"));
}

impl LocalEngine {
    pub fn new(binary: impl Into<PathBuf>, directory: impl Into<PathBuf>) -> Self {
        Self::with(binary, directory, launch_process(), check_health(), Duration::from_secs(90), find_free_port_fn())
    }

    pub fn binary(&self) -> &Path {
        &self.inner.binary
    }

    pub fn with(
        binary: impl Into<PathBuf>,
        directory: impl Into<PathBuf>,
        launch: Launch,
        health: Health,
        health_budget: Duration,
        free_port: FreePort,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                binary: binary.into(),
                directory: directory.into(),
                launch,
                health,
                health_budget,
                free_port,
                state: Mutex::new(State::default()),
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn endpoint(&self) -> Option<Endpoint> {
        self.state().endpoint.clone()
    }

    pub fn lane(&self) -> Option<Lane> {
        self.state().lane
    }

    pub fn arguments(
        lane: Lane,
        model: &Model,
        port: u16,
        key_file: &Path,
        sleep_idle_seconds: Option<i64>,
    ) -> Vec<String> {
        let path = |path: &Path| path.to_string_lossy().into_owned();
        let mut arguments = vec!["--model".to_owned(), path(&model.weights)];
        if let Some(projector) = &model.projector {
            arguments.extend(["--mmproj".to_owned(), path(projector)]);
        }
        let port = port.to_string();
        let context = CONTEXT_TOKENS.to_string();
        let key = path(key_file);
        arguments.extend(
            [
                "--host",
                "127.0.0.1",
                "--port",
                &port,
                "--api-key-file",
                &key,
                "-ngl",
                "all",
                "-fa",
                "on",
                "-c",
                &context,
                "-np",
                "1",
                "--image-max-tokens",
                "2048",
                "--cache-ram",
                "2048",
                "--ctx-checkpoints",
                "8",
                "--checkpoint-min-step",
                "1024",
            ]
            .map(str::to_owned),
        );
        if let Some(seconds) = sleep_idle_seconds {
            arguments.extend(["--sleep-idle-seconds".to_owned(), seconds.to_string()]);
        }
        let lane_arguments: &[&str] = match lane {
            Lane::Interactive => &[
                "--chat-template-kwargs",
                r#"{"enable_thinking":false}"#,
                "--temp",
                "0.7",
                "--top-p",
                "0.8",
                "--top-k",
                "20",
                "--min-p",
                "0",
            ],
            Lane::Deep { .. } => &[
                "--reasoning-effort",
                "medium",
                "--reasoning-budget",
                "4096",
                "--reasoning-budget-message",
                "I must answer now.",
                "--reasoning-preserve",
                "--temp",
                "1.0",
                "--top-p",
                "0.95",
                "--top-k",
                "20",
                "--min-p",
                "0",
            ],
        };
        arguments.extend(lane_arguments.iter().map(|argument| (*argument).to_owned()));
        if let (Lane::Deep { use_mtp: true }, Some(draft)) = (lane, &model.draft) {
            arguments.extend([
                "--model-draft".to_owned(),
                path(draft),
                "--spec-type".to_owned(),
                "draft-mtp".to_owned(),
                "--spec-draft-n-max".to_owned(),
                "2".to_owned(),
            ]);
        }
        arguments
    }

    pub async fn start(
        &self,
        lane: Lane,
        model: Model,
        sleep_idle_seconds: Option<i64>,
        exit_after_idle: Option<Duration>,
    ) -> Result<Endpoint, EngineError> {
        enum Next {
            Reuse(Endpoint),
            Join(Starting),
            Boot(Starting),
        }
        let next = {
            let mut state = self.state();
            if let Some(endpoint) = state.endpoint.clone()
                && state.lane == Some(lane)
                && state.process.as_ref().is_some_and(|process| process.is_running())
            {
                Next::Reuse(endpoint)
            } else if let Some(starting) = state.starting.clone() {
                Next::Join(starting)
            } else {
                let engine = self.clone();
                let task =
                    tokio::spawn(async move { engine.boot(lane, model, sleep_idle_seconds, exit_after_idle).await });
                let starting: Starting =
                    async move { task.await.unwrap_or_else(|error| Err(EngineError::Failed(error.to_string()))) }
                        .boxed()
                        .shared();
                state.starting = Some(starting.clone());
                Next::Boot(starting)
            }
        };
        match next {
            Next::Reuse(endpoint) => {
                self.note_use(exit_after_idle);
                Ok(endpoint)
            }
            Next::Join(starting) => starting.await,
            Next::Boot(starting) => {
                let result = starting.await;
                self.state().starting = None;
                result
            }
        }
    }

    async fn boot(
        &self,
        lane: Lane,
        model: Model,
        sleep_idle_seconds: Option<i64>,
        exit_after_idle: Option<Duration>,
    ) -> Result<Endpoint, EngineError> {
        self.stop();
        self.reap_stale();
        let port = (self.inner.free_port)().ok_or(EngineError::NoFreePort)?;
        let key = random_key();
        let key_file = self.inner.directory.join("api-key");
        write_private(&self.inner.directory, &key_file, &key)
            .map_err(|error| EngineError::Failed(error.to_string()))?;
        let arguments = Self::arguments(lane, &model, port, &key_file, sleep_idle_seconds);
        let process = (self.inner.launch)(&self.inner.binary, &arguments)
            .map_err(|error| EngineError::Failed(error.to_string()))?;
        let _ = std::fs::write(self.pid_file(), process.id().to_string());
        self.state().process = Some(process);
        let base_url = Url::parse(&format!("http://127.0.0.1:{port}")).expect("valid loopback URL");
        let deadline = tokio::time::Instant::now() + self.inner.health_budget;
        while tokio::time::Instant::now() < deadline && self.process_running() {
            if (self.inner.health)(base_url.clone()).await {
                let endpoint = Endpoint { base_url: base_url.join("v1").expect("valid path"), api_key: key };
                {
                    let mut state = self.state();
                    state.endpoint = Some(endpoint.clone());
                    state.lane = Some(lane);
                }
                self.note_use(exit_after_idle);
                return Ok(endpoint);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let exit = self.state().process.as_ref().and_then(|process| process.try_wait().ok().flatten());
        self.stop();
        if exit == Some(DLL_NOT_FOUND) {
            return Err(EngineError::Failed(MISSING_RUNTIME.into()));
        }
        Err(EngineError::Unhealthy)
    }

    fn process_running(&self) -> bool {
        self.state().process.as_ref().is_some_and(|process| process.is_running())
    }

    pub fn note_use(&self, exit_after_idle: Option<Duration>) {
        let mut state = self.state();
        if let Some(idle) = state.idle_exit.take() {
            idle.abort();
        }
        let Some(exit_after_idle) = exit_after_idle else { return };
        let engine: Weak<Inner> = Arc::downgrade(&self.inner);
        state.idle_exit = Some(tokio::spawn(async move {
            tokio::time::sleep(exit_after_idle).await;
            if let Some(inner) = engine.upgrade() {
                let mut state = inner.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                state.idle_exit = None;
                stop_state(&mut state, &inner.directory);
            }
        }));
    }

    pub fn memory_pressure(&self) {
        self.stop();
    }

    pub fn stop(&self) {
        let mut state = self.state();
        stop_state(&mut state, &self.inner.directory);
    }

    fn pid_file(&self) -> PathBuf {
        self.inner.directory.join("server.pid")
    }

    /// Kills a server a crashed Perry left behind. Windows needs nothing: the launcher's job
    /// object dies with Perry. Linux checks `/proc/<pid>/exe` so a reused pid is never killed.
    fn reap_stale(&self) {
        let pid = std::fs::read_to_string(self.pid_file()).ok().and_then(|text| text.trim().parse::<u32>().ok());
        let _ = std::fs::remove_file(self.pid_file());
        let Some(pid) = pid.filter(|pid| *pid > 0) else { return };
        if cfg!(target_os = "linux")
            && let Ok(path) = std::fs::read_link(format!("/proc/{pid}/exe"))
            && path.to_string_lossy().to_lowercase() == self.inner.binary.to_string_lossy().to_lowercase()
        {
            let _ = perry_platform::process::terminate(pid);
        }
    }
}

fn random_key() -> String {
    let mut bytes = Vec::with_capacity(32);
    bytes.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Creates the key file empty, makes it owner-only, then writes the key, so no other user can
/// read it at any point.
fn write_private(directory: &Path, path: &Path, contents: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(directory)?;
    let _ = std::fs::remove_file(path);
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    perry_platform::private_file::restrict_to_owner(path)?;
    file.write_all(contents.as_bytes())
}

/// Starts the server through the platform launcher (Linux process group, Windows job object),
/// and discards its output as Swift sends it to `/dev/null`.
pub fn launch_process() -> Launch {
    Arc::new(|binary, arguments| {
        let process = SystemProcessLauncher.launch(&LaunchRequest {
            executable: binary.to_path_buf(),
            arguments: arguments.to_vec(),
            working_directory: None,
            environment: std::env::vars().collect(),
        })?;
        for stream in [process.take_stdout(), process.take_stderr()].into_iter().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut sink = [0u8; 8192];
                while matches!(stream.read(&mut sink), Ok(count) if count > 0) {}
            });
        }
        Ok(process)
    })
}

pub fn check_health() -> Health {
    Arc::new(|base_url| {
        Box::pin(async move {
            let Ok(url) = base_url.join("health") else { return false };
            let mut request = HttpRequest::new(url);
            request.timeout = Duration::from_secs(1);
            matches!(ReqwestLineStreaming::shared().data(request).await, Ok((response, _)) if response.status == 200)
        })
    })
}

pub fn find_free_port() -> Option<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    listener.local_addr().ok().map(|address| address.port())
}

fn find_free_port_fn() -> FreePort {
    Arc::new(find_free_port)
}

/// `llama-server` b11927 (`App/Brain/LocalEngineInstaller.swift:5`). Windows and Linux carry the Vulkan
/// build, which also runs on the CPU, as the Mac carries the Metal build. Archive digests
/// match GitHub's published asset digests and were checked by download.
pub const LLAMA_SERVER_VERSION: &str = "b11927";
pub const LLAMA_SERVER_PINS: &[RuntimePin] = &[
    RuntimePin {
        os: "macos",
        arch: "aarch64",
        asset: "llama-b11927-bin-macos-arm64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11927/llama-b11927-bin-macos-arm64.tar.gz",
        archive_sha256: "6015918064ddf52a4c60bd8c0c01fe030e07ff317d744f1e93cd3e54b10ba08e",
        binary: None,
    },
    RuntimePin {
        os: "windows",
        arch: "x86_64",
        asset: "llama-b11927-bin-win-vulkan-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11927/llama-b11927-bin-win-vulkan-x64.zip",
        archive_sha256: "fa2917c8d61c6165f8e43ca04aaeaf3cdef289147dd37d4cdffa8de92251be37",
        binary: None,
    },
    RuntimePin {
        os: "windows",
        arch: "aarch64",
        asset: "llama-b11927-bin-win-vulkan-arm64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11927/llama-b11927-bin-win-vulkan-arm64.zip",
        archive_sha256: "55d99992b9ac3988356b7baa8ffea6c7368fbfd13b1cc167ac87990d656e988c",
        binary: None,
    },
    RuntimePin {
        os: "linux",
        arch: "x86_64",
        asset: "llama-b11927-bin-ubuntu-vulkan-x64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11927/llama-b11927-bin-ubuntu-vulkan-x64.tar.gz",
        archive_sha256: "1e56449c92c290ff48edb8a8a3d5909c9f68df0afed0b2bd6d3549fc1b7ba41a",
        binary: None,
    },
    RuntimePin {
        os: "linux",
        arch: "aarch64",
        asset: "llama-b11927-bin-ubuntu-vulkan-arm64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11927/llama-b11927-bin-ubuntu-vulkan-arm64.tar.gz",
        archive_sha256: "bcb3d619522e230b2953b2ada2dce45c05506ca7f23d674e71932005772baea8",
        binary: None,
    },
];

/// CPU-only builds, for machines without a Vulkan loader (`libvulkan.so.1` is not on every
/// Linux install).
pub const LLAMA_SERVER_CPU_PINS: &[RuntimePin] = &[
    RuntimePin {
        os: "windows",
        arch: "x86_64",
        asset: "llama-b11927-bin-win-cpu-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11927/llama-b11927-bin-win-cpu-x64.zip",
        archive_sha256: "f70b7fe800e683f58fed3199fcf9c961932307f30916498a7758dce5f1d76ce9",
        binary: None,
    },
    RuntimePin {
        os: "windows",
        arch: "aarch64",
        asset: "llama-b11927-bin-win-cpu-arm64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11927/llama-b11927-bin-win-cpu-arm64.zip",
        archive_sha256: "a28993a67dcb7daa5d677ff9cc142722e0218e839e073a4ff569f4e87263f433",
        binary: None,
    },
    RuntimePin {
        os: "linux",
        arch: "x86_64",
        asset: "llama-b11927-bin-ubuntu-x64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11927/llama-b11927-bin-ubuntu-x64.tar.gz",
        archive_sha256: "13a2802a7b7b6c39deda5c3c7f59a8377be9fff289a578ccf801baba278765bf",
        binary: None,
    },
    RuntimePin {
        os: "linux",
        arch: "aarch64",
        asset: "llama-b11927-bin-ubuntu-arm64.tar.gz",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11927/llama-b11927-bin-ubuntu-arm64.tar.gz",
        archive_sha256: "fb56c30b1af259eef64a30e1aee7ef57329fd84bf8efd326abbb653adbd42a98",
        binary: None,
    },
];

/// The server's file name in a downloaded build and in `LocalEngine/` in Perry's resources.
pub fn binary_name() -> &'static str {
    if cfg!(windows) { "llama-server.exe" } else { "llama-server" }
}
