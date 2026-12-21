use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use perry_core::Date;
use perry_platform::process::ProcessTree;
use tokio::sync::watch;

use super::json_rpc::JsonRpcConnection;
use crate::cancel;
use crate::error::BrainError;
use crate::json_value::JsonValue;
use crate::model_types::{ModelProviderError, ModelProviderErrorKind, ProviderId};

#[derive(Debug, Clone, PartialEq)]
pub struct CodexAppServerConfiguration {
    pub binary: PathBuf,
    pub codex_home: PathBuf,
    pub working_directory: PathBuf,
    pub extra_arguments: Vec<String>,
    pub process_arguments: Option<Vec<String>>,
    pub extra_environment: BTreeMap<String, String>,
    pub client_name: String,
    /// `CFBundleShortVersionString` of the app; Swift sends `0.0.0` when it has none.
    pub client_version: String,
    pub stderr_log: Option<PathBuf>,
    /// How long `initialize` may take. Codex 0.158 on Linux answers its first start, which
    /// creates its home, in 10 to 90 s on a busy machine, past the Mac's 10 s.
    pub handshake_timeout: Duration,
}

impl CodexAppServerConfiguration {
    pub fn new(
        binary: impl Into<PathBuf>,
        codex_home: impl Into<PathBuf>,
        working_directory: impl Into<PathBuf>,
    ) -> Self {
        Self {
            binary: binary.into(),
            codex_home: codex_home.into(),
            working_directory: working_directory.into(),
            extra_arguments: Self::default_confinement_arguments(),
            process_arguments: None,
            extra_environment: BTreeMap::new(),
            client_name: "perry".into(),
            client_version: "0.0.0".into(),
            stderr_log: None,
            handshake_timeout: Duration::from_secs(120),
        }
    }

    pub fn default_confinement_arguments() -> Vec<String> {
        let mut arguments = Vec::new();
        for feature in [
            "shell_tool",
            "unified_exec",
            "image_generation",
            "view_image",
            "code_mode_host",
            "code_mode_only",
            "browser_use",
            "browser_use_external",
            "computer_use",
            "in_app_browser",
            "shell_snapshot",
            "apps",
            "plugins",
            "plugin_hooks",
            "hooks",
            "multi_agent",
            "skill_mcp_dependency_install",
            "workspace_dependencies",
            "tool_suggest",
        ] {
            arguments.extend(["--disable".to_owned(), feature.to_owned()]);
        }
        for config in [
            "tools.web_search=false",
            "features.code_mode={enabled=false,direct_only_tool_namespaces=[\"functions\"]}",
            "skills.include_instructions=false",
            "skills.bundled.enabled=false",
        ] {
            arguments.extend(["-c".to_owned(), config.to_owned()]);
        }
        arguments
    }
}

pub type Clock = Arc<dyn Fn() -> Date + Send + Sync>;
pub type Sleeper = Arc<dyn Fn(Duration) -> BoxFuture<'static, Result<(), BrainError>> + Send + Sync>;

type Startup = watch::Receiver<Option<Result<JsonRpcConnection, BrainError>>>;

#[derive(Default)]
struct State {
    child: Option<Arc<tokio::sync::Mutex<(tokio::process::Child, ProcessTree)>>>,
    connection: Option<JsonRpcConnection>,
    restarts: Vec<Date>,
    startup: Option<(Startup, cancel::TaskHandle<()>)>,
    termination: Option<watch::Receiver<bool>>,
}

/// `CodexAppServerProcess`: one `codex app-server` child, started on demand and shared by callers.
#[derive(Clone)]
pub struct CodexAppServerProcess {
    inner: Arc<Inner>,
}

struct Inner {
    configuration: CodexAppServerConfiguration,
    environment: BTreeMap<String, String>,
    state: Mutex<State>,
    clock: Clock,
    sleeps: Sleeper,
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn unavailable(message: &str) -> BrainError {
    BrainError::Provider(ModelProviderError::new(
        ModelProviderErrorKind::Unavailable,
        ProviderId::new(ProviderId::CODEX),
        message,
    ))
}

impl CodexAppServerProcess {
    pub fn new(configuration: CodexAppServerConfiguration) -> Self {
        Self::with(
            configuration,
            std::env::vars().collect(),
            Arc::new(Date::now),
            Arc::new(|duration| Box::pin(cancel::sleep(duration))),
        )
    }

    pub fn with(
        configuration: CodexAppServerConfiguration,
        environment: BTreeMap<String, String>,
        clock: Clock,
        sleeps: Sleeper,
    ) -> Self {
        Self {
            inner: Arc::new(Inner { configuration, environment, state: Mutex::new(State::default()), clock, sleeps }),
        }
    }

    pub fn working_directory_path(&self) -> String {
        self.inner.configuration.working_directory.to_string_lossy().into_owned()
    }

    pub async fn connection(&self) -> Result<JsonRpcConnection, BrainError> {
        let mut startup = {
            let mut state = lock(&self.inner.state);
            if state.termination.is_some() {
                return Err(BrainError::Cancelled);
            }
            if cancel::is_cancelled() {
                return Err(BrainError::Cancelled);
            }
            match &state.startup {
                Some((receiver, _)) => receiver.clone(),
                None => {
                    let (sender, receiver) = watch::channel(None);
                    let process = self.clone();
                    let task = cancel::spawn(async move {
                        let result = process.ready_connection().await;
                        let finished = lock(&process.inner.state).startup.take();
                        if let Some((_, task)) = finished {
                            task.detach();
                        }
                        let _ = sender.send(Some(result));
                    });
                    state.startup = Some((receiver.clone(), task));
                    receiver
                }
            }
        };
        tokio::select! {
            changed = startup.wait_for(Option::is_some) => match changed {
                Ok(value) => value.clone().unwrap_or(Err(BrainError::Cancelled)),
                Err(_) => Err(BrainError::Cancelled),
            },
            _ = cancel::cancelled() => Err(BrainError::Cancelled),
        }
    }

    async fn ready_connection(&self) -> Result<JsonRpcConnection, BrainError> {
        let existing = {
            let state = lock(&self.inner.state);
            state.connection.clone().zip(state.child.clone())
        };
        if let Some((connection, child)) = existing
            && matches!(child.lock().await.0.try_wait(), Ok(None))
            && !connection.is_closed()
        {
            cancel::check()?;
            return Ok(connection);
        }
        self.spawn().await
    }

    async fn spawn(&self) -> Result<JsonRpcConnection, BrainError> {
        self.enforce_restart_budget().await?;
        self.terminate_current().await;
        cancel::check()?;
        let configuration = &self.inner.configuration;
        std::fs::create_dir_all(&configuration.codex_home)?;
        std::fs::create_dir_all(&configuration.working_directory)?;

        let mut command = tokio::process::Command::new(&configuration.binary);
        let arguments = configuration.process_arguments.clone().unwrap_or_else(|| {
            let mut arguments = vec!["app-server".to_owned()];
            arguments.extend(configuration.extra_arguments.iter().cloned());
            arguments
        });
        command.args(arguments);
        let mut environment = Self::filtered_environment(&self.inner.environment, &configuration.codex_home);
        for (key, value) in &configuration.extra_environment {
            if key != "CODEX_HOME" {
                environment.insert(key.clone(), value.clone());
            }
        }
        command.env_clear().envs(&environment);
        command.current_dir(&configuration.working_directory);
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true);
        let stderr = if let Some(path) = configuration.extra_environment.get("PERRY_FAKE_STDERR") {
            std::fs::File::create(path).ok().map(Stdio::from)
        } else {
            configuration.stderr_log.as_deref().and_then(Self::capped_log).map(Stdio::from)
        };
        command.stderr(stderr.unwrap_or_else(Stdio::null));
        let (mut child, tree) = ProcessTree::spawn(&mut command)?;
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let connection = JsonRpcConnection::new(stdout, stdin, false);
        {
            let mut state = lock(&self.inner.state);
            state.child = Some(Arc::new(tokio::sync::Mutex::new((child, tree))));
            state.connection = Some(connection.clone());
        }
        connection.start();
        let deadline = {
            let connection = connection.clone();
            let timeout = configuration.handshake_timeout;
            cancel::spawn(async move {
                if cancel::sleep(timeout).await.is_ok() {
                    connection.close();
                }
            })
        };
        let handshake = async {
            connection
                .request(
                    "initialize",
                    JsonValue::object([
                        (
                            "clientInfo",
                            JsonValue::object([
                                ("name", JsonValue::string(&configuration.client_name)),
                                ("version", JsonValue::string(&configuration.client_version)),
                            ]),
                        ),
                        ("capabilities", JsonValue::object([("experimentalApi", JsonValue::Bool(true))])),
                    ]),
                )
                .await?;
            connection.notify("initialized", JsonValue::empty_object()).await
        }
        .await;
        drop(deadline);
        if let Err(error) = handshake {
            self.terminate_current().await;
            return Err(error);
        }
        cancel::check()?;
        Ok(connection)
    }

    /// Stops the child and refuses every later `connection()`; waits for a startup in flight.
    pub async fn terminate(&self) {
        let (mut done, run) = {
            let mut state = lock(&self.inner.state);
            match &state.termination {
                Some(receiver) => (receiver.clone(), None),
                None => {
                    let (sender, receiver) = watch::channel(false);
                    state.termination = Some(receiver.clone());
                    let startup = state.startup.take();
                    (receiver, Some((sender, startup)))
                }
            }
        };
        if let Some((sender, startup)) = run {
            let process = self.clone();
            tokio::spawn(async move {
                if let Some((_, task)) = &startup {
                    task.cancel();
                }
                process.terminate_current().await;
                if let Some((_, task)) = startup {
                    let _ = task.join().await;
                }
                process.terminate_current().await;
                let _ = sender.send(true);
            });
        }
        let _ = done.wait_for(|finished| *finished).await;
    }

    async fn terminate_current(&self) {
        let (child, connection) = {
            let mut state = lock(&self.inner.state);
            (state.child.take(), state.connection.take())
        };
        if let Some(connection) = connection {
            connection.close();
        }
        let Some(child) = child else { return };
        let mut guard = child.lock().await;
        let (child, tree) = &mut *guard;
        if matches!(child.try_wait(), Ok(None)) {
            let _ = tree.terminate();
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        let mut forced = false;
        while matches!(child.try_wait(), Ok(None)) {
            if !forced && tokio::time::Instant::now() >= deadline {
                let _ = tree.kill();
                let _ = child.start_kill();
                forced = true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if tree.is_running() {
            let _ = tree.kill();
        }
    }

    fn capped_log(path: &Path) -> Option<std::fs::File> {
        let (limit, keep) = (512 * 1024, 256 * 1024);
        if let Ok(metadata) = std::fs::metadata(path)
            && metadata.len() > limit
            && let Ok(data) = std::fs::read(path)
        {
            std::fs::write(path, &data[data.len() - keep..]).ok()?;
        }
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::OpenOptions::new().create(true).append(true).open(path).ok()
    }

    async fn enforce_restart_budget(&self) -> Result<(), BrainError> {
        let now = (self.inner.clock)();
        let backoff = {
            let mut state = lock(&self.inner.state);
            state.restarts.retain(|restart| now.seconds_since(*restart) < 60.0);
            if state.restarts.len() >= 3 {
                return Err(unavailable("codex app-server crashed too often"));
            }
            let backoffs = [500, 2_000, 8_000];
            let backoff =
                (!state.restarts.is_empty()).then(|| backoffs[(state.restarts.len() - 1).min(backoffs.len() - 1)]);
            state.restarts.push(now);
            backoff
        };
        if let Some(milliseconds) = backoff {
            (self.inner.sleeps)(Duration::from_millis(milliseconds)).await?;
        }
        Ok(())
    }

    /// The environment the child sees: a short allow-list, a fixed `PATH`, and `CODEX_HOME`.
    pub fn filtered_environment(environment: &BTreeMap<String, String>, codex_home: &Path) -> BTreeMap<String, String> {
        let mut allowed = vec![
            "HOME",
            "USER",
            "LOGNAME",
            "TMPDIR",
            "LANG",
            "LC_ALL",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
        ];
        if cfg!(windows) {
            allowed.extend([
                "SYSTEMROOT",
                "WINDIR",
                "USERPROFILE",
                "APPDATA",
                "LOCALAPPDATA",
                "TEMP",
                "TMP",
                "COMSPEC",
                "PATHEXT",
                "USERNAME",
                "HOMEDRIVE",
                "HOMEPATH",
                "PROGRAMDATA",
            ]);
        }
        let mut filtered = BTreeMap::new();
        for key in allowed {
            let value = environment.iter().find(|(candidate, _)| {
                if cfg!(windows) { candidate.eq_ignore_ascii_case(key) } else { candidate.as_str() == key }
            });
            if let Some((_, value)) = value {
                filtered.insert(key.to_owned(), value.clone());
            }
        }
        if cfg!(windows) {
            let root = filtered.get("SYSTEMROOT").cloned().unwrap_or_else(|| r"C:\Windows".into());
            filtered.insert("PATH".into(), format!(r"{root}\System32;{root};{root}\System32\WindowsPowerShell\v1.0"));
        } else {
            filtered.insert("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into());
            filtered.insert("SHELL".into(), if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" }.into());
        }
        filtered.insert("DISABLE_AUTOUPDATER".into(), "1".into());
        filtered.insert("CODEX_HOME".into(), codex_home.to_string_lossy().into_owned());
        filtered
    }
}
