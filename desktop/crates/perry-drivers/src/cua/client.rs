//! `CuaDriverClient`: one screen worker's MCP connection to `cua-driver mcp --direct --embedded`
//! over stdio, with its sessions, window targets and the driver processes it started.

use std::collections::{BTreeMap, HashMap};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use futures::StreamExt;
use perry_brain::cancel::{self, CancelToken, TaskHandle};
use perry_brain::codex::json_rpc::{JsonRpcConnection, JsonRpcEvent};
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_core::protected_apps::normalized_app_id;
use perry_core::trust_guard::{TrustGuard, WindowContext};
use perry_platform::process::ProcessTree;
use perry_runtimes::runtime_types::StepResult;
use serde_json::{Map, Value, json};
use tokio::sync::OnceCell;
use tokio::time::Instant;

use crate::cua::configuration::CuaDriverConfiguration;
use crate::cua::window_state::CuaToolOutput;
use crate::models::computer_action::{ComputerAction, ComputerTarget, Operation};
use crate::models::screen::{
    DriverError, ScreenCapturedWindow, ScreenDriverError, ScreenDriverHealth, ScreenTargetHint, ScreenWindowTarget,
};

pub type Discover = Arc<dyn Fn() -> Option<CuaDriverConfiguration> + Send + Sync>;

const READ_TIMEOUT: Duration = Duration::from_secs(6);
const STEP_DELAY_MS: i64 = 300;

/// The window server's own windows, never a target: Stage Manager on macOS, the desktop
/// (`Progman`, titled "Program Manager") on Windows, the shell on GNOME and KDE.
pub const SHELL_WINDOW_APPS: [(&str, &str, Option<&str>); 6] = [
    ("macos", "com.apple.WindowManager", None),
    ("windows", "explorer.exe", Some("Program Manager")),
    ("linux", "org.gnome.Shell.desktop", None),
    ("linux", "gnome-shell", None),
    ("linux", "org.kde.plasmashell.desktop", None),
    ("linux", "plasmashell", None),
];

/// Apps whose windows take input only while in front.
pub const FOREGROUND_ONLY_APPS: [(&str, &str); 4] = [
    ("macos", "com.apple.finder"),
    ("windows", "explorer.exe"),
    ("linux", "org.gnome.nautilus.desktop"),
    ("linux", "org.kde.dolphin.desktop"),
];

fn this_system(system: &str) -> bool {
    let current = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    system == "macos" || system == current
}

fn is_shell_window(bundle_id: &str, title: &str) -> bool {
    SHELL_WINDOW_APPS.iter().any(|(system, app, only_title)| {
        this_system(system) && bundle_id.eq_ignore_ascii_case(app) && only_title.is_none_or(|only| only == title)
    })
}

pub fn secure_field_needs_the_user() -> ScreenDriverError {
    ScreenDriverError::ToolRejected(
        "I can’t enter text in a password field here. Type it yourself, then continue.".into(),
    )
}

fn is_foreground_only(bundle_id: &str) -> bool {
    let app = normalized_app_id(bundle_id);
    FOREGROUND_ONLY_APPS.iter().any(|(system, id)| this_system(system) && app == id.to_lowercase())
}

/// What each system needs to reach the user's session; nothing else of Perry's environment
/// reaches the driver.
#[cfg(windows)]
const INHERITED: &[&str] = &[
    "SystemRoot",
    "SystemDrive",
    "windir",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "USERNAME",
    "APPDATA",
    "LOCALAPPDATA",
    "TEMP",
    "TMP",
    "PATHEXT",
    "ComSpec",
];
#[cfg(not(windows))]
const INHERITED: &[&str] = &[
    "HOME",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "XDG_SESSION_TYPE",
    "XDG_CURRENT_DESKTOP",
    "DBUS_SESSION_BUS_ADDRESS",
    "XAUTHORITY",
];

#[cfg(target_os = "macos")]
const PERMISSIONS_NEEDED: &str =
    "I need Accessibility and Screen Recording access. Turn both on for Perry in System Settings.";
#[cfg(windows)]
const PERMISSIONS_NEEDED: &str =
    "Screen control can’t reach your desktop. Open Perry from your desktop, not as administrator.";
#[cfg(all(unix, not(target_os = "macos")))]
const PERMISSIONS_NEEDED: &str =
    "I need accessibility (AT-SPI) and screen capture. Turn on accessibility in your desktop settings, then try again.";

/// Whether `check_permissions` says the driver can see and act. macOS reports TCC grants and who
/// holds them; Windows reports UI Automation and `PostMessage`; Linux reports X11 (or the opt-in
/// Wayland backend) and the AT-SPI bus.
fn permissions_granted(output: &CuaToolOutput) -> Result<(), &'static str> {
    if cfg!(target_os = "macos") {
        let report = output.permission_report();
        let source = report.as_ref().and_then(|report| report.source.as_ref());
        if source.and_then(|source| source.attribution.as_deref()) != Some("host")
            || source.and_then(|source| source.embedded) != Some(true)
        {
            return Err("Screen control couldn’t confirm that Perry holds its permissions.");
        }
        let report = report.as_ref();
        if report.and_then(|r| r.accessibility) != Some(true) || report.and_then(|r| r.screen_recording) != Some(true) {
            return Err(PERMISSIONS_NEEDED);
        }
        return Ok(());
    }
    let flag = |key: &str| output.structured_flag(key) == Some(true);
    let granted = if cfg!(windows) {
        flag("uia") && flag("post_message")
    } else {
        flag("atspi") && (flag("x11") || flag("wayland_enabled"))
    };
    if granted { Ok(()) } else { Err(PERMISSIONS_NEEDED) }
}

#[derive(Debug, Clone, Default)]
struct DriverArguments {
    pid: Option<i32>,
    window_id: Option<i64>,
    session: Option<String>,
    delivery_mode: Option<&'static str>,
    element_token: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    text: Option<String>,
    value: Option<String>,
    delay_ms: Option<i64>,
    direction: Option<String>,
    amount: Option<i64>,
    by: Option<String>,
    key: Option<String>,
    modifiers: Option<Vec<String>>,
    keys: Option<Vec<String>>,
    from_x: Option<f64>,
    from_y: Option<f64>,
    to_x: Option<f64>,
    to_y: Option<f64>,
    duration_ms: Option<i64>,
    steps: Option<i64>,
    on_screen_only: Option<bool>,
    include_screenshot: Option<bool>,
    query: Option<String>,
    max_elements: Option<i64>,
    timeout_ms: Option<i64>,
    tree_format: Option<&'static str>,
}

impl DriverArguments {
    fn json(&self) -> Value {
        let mut map = Map::new();
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                map.insert(key.to_owned(), value);
            }
        };
        put("pid", self.pid.map(Value::from));
        put("window_id", self.window_id.map(Value::from));
        put("session", self.session.clone().map(Value::from));
        put("delivery_mode", self.delivery_mode.map(Value::from));
        put("element_token", self.element_token.clone().map(Value::from));
        put("x", self.x.map(Value::from));
        put("y", self.y.map(Value::from));
        put("text", self.text.clone().map(Value::from));
        put("value", self.value.clone().map(Value::from));
        put("delay_ms", self.delay_ms.map(Value::from));
        put("direction", self.direction.clone().map(Value::from));
        put("amount", self.amount.map(Value::from));
        put("by", self.by.clone().map(Value::from));
        put("key", self.key.clone().map(Value::from));
        put("modifiers", self.modifiers.clone().map(Value::from));
        put("keys", self.keys.clone().map(Value::from));
        put("from_x", self.from_x.map(Value::from));
        put("from_y", self.from_y.map(Value::from));
        put("to_x", self.to_x.map(Value::from));
        put("to_y", self.to_y.map(Value::from));
        put("duration_ms", self.duration_ms.map(Value::from));
        put("steps", self.steps.map(Value::from));
        put("on_screen_only", self.on_screen_only.map(Value::from));
        put("include_screenshot", self.include_screenshot.map(Value::from));
        put("query", self.query.clone().map(Value::from));
        put("max_elements", self.max_elements.map(Value::from));
        put("timeout_ms", self.timeout_ms.map(Value::from));
        put("tree_format", self.tree_format.map(Value::from));
        Value::Object(map)
    }
}

struct DriverCall {
    tool: &'static str,
    arguments: DriverArguments,
}

#[derive(Debug, Clone)]
struct SessionState {
    generation: u64,
    target: ScreenWindowTarget,
    snapshot_id: Option<String>,
    element_labels: BTreeMap<String, String>,
}

type Initialization = Shared<BoxFuture<'static, Result<(), DriverError>>>;

struct Connection {
    generation: u64,
    rpc: JsonRpcConnection,
    monitor: TaskHandle<()>,
    initialization: Option<(Initialization, CancelToken)>,
}

/// A driver this client started. A task waits on the root so it is reaped as soon as it exits,
/// as Foundation's `Process` does; a zombie would still count as running.
struct Owned {
    root_exited: Arc<AtomicBool>,
    tree: ProcessTree,
}

impl Owned {
    fn new(mut child: tokio::process::Child, tree: ProcessTree) -> Self {
        let root_exited = Arc::new(AtomicBool::new(false));
        let exited = root_exited.clone();
        tokio::spawn(async move {
            let _ = child.wait().await;
            exited.store(true, Ordering::SeqCst);
        });
        Self { root_exited, tree }
    }

    /// Windows lowers a job's process count before the process handle is signaled, so the root's
    /// own exit is awaited too.
    fn has_exited(&mut self) -> bool {
        !self.root_is_running() && !self.tree.is_running()
    }

    fn root_is_running(&mut self) -> bool {
        !self.root_exited.load(Ordering::SeqCst)
    }
}

enum Source {
    Discover,
    Resolved(Option<CuaDriverConfiguration>),
}

struct State {
    source: Source,
    connection: Option<Connection>,
    next_generation: u64,
    started_sessions: HashMap<String, u64>,
    session_states: HashMap<String, SessionState>,
    session_targets: HashMap<String, ScreenWindowTarget>,
    owned: HashMap<u64, Owned>,
    retired: bool,
}

impl State {
    fn generation(&self) -> Option<u64> {
        self.connection.as_ref().map(|connection| connection.generation)
    }

    fn forget_sessions(&mut self) {
        self.started_sessions.clear();
        self.session_states.clear();
    }

    fn reap(&mut self) {
        self.owned.retain(|_, owned| !owned.has_exited());
    }
}

/// How a client starts and drives the driver.
#[derive(Debug, Clone, Copy)]
pub struct CuaClientOptions {
    pub allows_restart: bool,
    pub allows_foreground_input: bool,
    pub request_timeout: Duration,
}

impl Default for CuaClientOptions {
    fn default() -> Self {
        Self { allows_restart: true, allows_foreground_input: false, request_timeout: Duration::from_secs(15) }
    }
}

struct Inner {
    options: CuaClientOptions,
    discover: Option<Discover>,
    trust_guard: TrustGuard,
    state: Mutex<State>,
    retirement: OnceCell<Result<(), DriverError>>,
}

/// `CuaDriverClient`.
#[derive(Clone)]
pub struct CuaDriverClient {
    inner: Arc<Inner>,
}

type Outcome<T> = Result<T, DriverError>;

fn screen<T>(error: ScreenDriverError) -> Outcome<T> {
    Err(DriverError::Screen(error))
}

fn check() -> Outcome<()> {
    if cancel::is_cancelled() { Err(DriverError::Cancelled) } else { Ok(()) }
}

impl CuaDriverClient {
    pub fn new(configuration: Option<CuaDriverConfiguration>, options: CuaClientOptions) -> Self {
        Self::with_source(Source::Resolved(configuration), None, options)
    }

    /// A client that finds the bundled driver on first use, and again after a reload.
    pub fn discovering(discover: Discover, options: CuaClientOptions) -> Self {
        Self::with_source(Source::Discover, Some(discover), options)
    }

    fn with_source(source: Source, discover: Option<Discover>, options: CuaClientOptions) -> Self {
        Self {
            inner: Arc::new(Inner {
                options,
                discover,
                trust_guard: TrustGuard::default(),
                state: Mutex::new(State {
                    source,
                    connection: None,
                    next_generation: 0,
                    started_sessions: HashMap::new(),
                    session_states: HashMap::new(),
                    session_targets: HashMap::new(),
                    owned: HashMap::new(),
                    retired: false,
                }),
                retirement: OnceCell::new(),
            }),
        }
    }

    /// `embeddedEnvironment`: the only variables the driver sees. Updates and telemetry are off,
    /// and the manifest bounds what it may touch.
    pub fn embedded_environment(configuration: &CuaDriverConfiguration) -> BTreeMap<String, String> {
        let mut environment = BTreeMap::new();
        for (key, value) in std::env::vars_os() {
            let (Some(key), Some(value)) = (key.to_str(), value.to_str()) else { continue };
            if INHERITED.iter().any(|name| name.eq_ignore_ascii_case(key)) {
                environment.insert(key.into(), value.into());
            }
        }
        for (key, value) in [
            ("CUA_DRIVER_EMBEDDED", "1"),
            ("CUA_DRIVER_HOST_BUNDLE_ID", configuration.host_bundle_id.as_str()),
            ("CUA_DRIVER_PERMISSION_MODE", "bounded"),
            ("CUA_DRIVER_CAPABILITY_MANIFEST_FILE", &configuration.capability_manifest.to_string_lossy()),
            ("CUA_DRIVER_CAPABILITY_MANIFEST_APPROVED", "1"),
            ("CUA_DRIVER_RS_UPDATE_CHECK", "0"),
            ("CUA_DRIVER_RS_TELEMETRY_ENABLED", "0"),
            ("CUA_DRIVER_WINDOW_CHANGE_TIMEOUT_MS", "200"),
        ] {
            environment.insert(key.into(), value.into());
        }
        environment
    }

    pub async fn health(&self) -> ScreenDriverHealth {
        let unready = |summary: &str| ScreenDriverHealth { ready: false, summary: summary.into() };
        if self.inner.resolved_configuration().is_none() {
            return unready("Screen control isn’t available. Reinstall Perry.");
        }
        let output = match self.inner.ensure_started().await {
            Ok(generation) => self.inner.call_tool("check_permissions", DriverArguments::default(), generation, None).await,
            Err(error) => Err(error),
        };
        match output {
            Ok(output) => match permissions_granted(&output) {
                Ok(()) => ScreenDriverHealth { ready: true, summary: "Screen control is ready.".into() },
                Err(summary) => unready(summary),
            },
            Err(_) => unready("Screen control isn’t responding. Try again."),
        }
    }

    pub fn target(&self, session_id: &str) -> Option<ScreenWindowTarget> {
        let state = self.inner.lock();
        let session = state.session_states.get(session_id)?;
        (Some(session.generation) == state.generation()).then(|| session.target.clone())
    }

    pub async fn capture(&self, hint: Option<&ScreenTargetHint>, session_id: &str) -> Outcome<ScreenCapturedWindow> {
        let target = self.resolve_target(hint, session_id).await?;
        self.capture_resolved(&target, session_id, true).await
    }

    pub async fn resolve_target(&self, hint: Option<&ScreenTargetHint>, session_id: &str) -> Outcome<ScreenWindowTarget> {
        {
            let mut state = self.inner.lock();
            state.session_states.remove(session_id);
            state.session_targets.remove(session_id);
        }
        let generation = self.inner.ensure_session(session_id).await?;
        let windows = self.inner.list_windows(generation, session_id).await?;
        let Some(target) = self.inner.select_target(windows, hint) else {
            return screen(ScreenDriverError::NoTargetWindow);
        };
        self.inner.ensure_target_allowed(&target)?;
        let mut state = self.inner.lock();
        if state.generation() != Some(generation) || state.started_sessions.get(session_id) != Some(&generation) {
            return screen(ScreenDriverError::ProcessExited);
        }
        state.session_targets.insert(session_id.into(), target.clone());
        Ok(target)
    }

    pub async fn capture_resolved(
        &self,
        target: &ScreenWindowTarget,
        session_id: &str,
        include_screenshot: bool,
    ) -> Outcome<ScreenCapturedWindow> {
        check()?;
        let generation = self.inner.validate_resolved_target(target, session_id)?;
        self.inner.live_window(target, generation, session_id).await?;
        let output = self
            .inner
            .call_tool(
                "get_window_state",
                window_state_arguments(target, session_id, include_screenshot, None),
                generation,
                Some(READ_TIMEOUT),
            )
            .await?;
        let screenshot = output.images.first().cloned().unwrap_or_default();
        if include_screenshot && screenshot.is_empty() {
            return screen(ScreenDriverError::NoScreenshot);
        }
        let window = output.window_state();
        let mut state = self.inner.lock();
        if state.generation() != Some(generation) || state.started_sessions.get(session_id) != Some(&generation) {
            return screen(ScreenDriverError::ProcessExited);
        }
        state.session_states.insert(
            session_id.into(),
            SessionState {
                generation,
                target: target.clone(),
                snapshot_id: window.as_ref().and_then(|window| window.snapshot_id.clone()),
                element_labels: window.as_ref().map(|window| window.labels()).unwrap_or_default(),
            },
        );
        state.session_targets.insert(session_id.into(), target.clone());
        Ok(ScreenCapturedWindow {
            target: target.clone(),
            screenshot_data: screenshot,
            screenshot_mime_type: output.image_mime_type.clone().unwrap_or_else(|| "image/png".into()),
            accessibility_snapshot: window.as_ref().and_then(|window| window.action_tokens()),
            accessibility_snapshot_model: window.as_ref().and_then(|window| window.guide_snapshot(target)),
            snapshot_id: window.as_ref().and_then(|window| window.snapshot_id.clone()),
            element_details: window.as_ref().map(|window| window.details()).unwrap_or_default(),
            tree_complete: window.as_ref().and_then(|window| window.truncated) != Some(true),
        })
    }

    /// Whether the window shows a password field now, read without changing the session's
    /// snapshot.
    pub async fn shows_password_field(&self, target: &ScreenWindowTarget, session_id: &str) -> Outcome<bool> {
        check()?;
        let generation = self.inner.validate_resolved_target(target, session_id)?;
        self.inner.live_window(target, generation, session_id).await?;
        let output = self
            .inner
            .call_tool(
                "get_window_state",
                window_state_arguments(target, session_id, false, None),
                generation,
                Some(READ_TIMEOUT),
            )
            .await?;
        Ok(output.window_state().is_none_or(|window| window.shows_secure_field()))
    }

    pub async fn execute(&self, action: &ComputerAction, session_id: &str) -> Outcome<StepResult> {
        check()?;
        self.inner.ensure_session(session_id).await?;
        let session = self.inner.refresh_session_target(session_id).await?;
        if let Some(expected) = &action.expected_window {
            let target = &session.target;
            if target.process_id != expected.process_id
                || target.window_id != i64::from(expected.window_id)
                || target.bundle_id.to_lowercase() != expected.bundle_id.to_lowercase()
            {
                return screen(ScreenDriverError::TargetMismatch);
            }
        }
        let output = self.inner.perform(&action.operation, &session, session_id).await?;
        Ok(StepResult {
            step_id: action.step_id.clone(),
            success: true,
            message: if output.text.is_empty() { action.operation.default_message() } else { output.text },
        })
    }

    pub async fn insert_text(&self, text: &str, hint: &ScreenTargetHint, session_id: &str) -> Outcome<ScreenWindowTarget> {
        if text.is_empty() {
            return screen(empty_text());
        }
        let target = self.resolve_target(Some(hint), session_id).await?;
        self.insert_text_resolved(text, &target, session_id).await
    }

    pub async fn insert_text_resolved(
        &self,
        text: &str,
        target: &ScreenWindowTarget,
        session_id: &str,
    ) -> Outcome<ScreenWindowTarget> {
        if text.is_empty() {
            return screen(empty_text());
        }
        check()?;
        let generation = self.inner.validate_resolved_target(target, session_id)?;
        self.inner.live_window(target, generation, session_id).await?;
        let mut arguments = self.inner.window_arguments(target, session_id);
        arguments.text = Some(text.into());
        arguments.delay_ms = Some(10);
        let output = self.inner.call_tool("type_text", arguments, generation, None).await?;
        if !output.effect_confirmed() {
            return screen(ScreenDriverError::ToolRejected("I couldn’t confirm the text went into the field.".into()));
        }
        let current = self.inner.refresh_resolved_target(target, session_id).await?;
        if &current != target {
            return screen(ScreenDriverError::ToolRejected(
                "The target window changed before text insertion could be verified.".into(),
            ));
        }
        let mut state = self.inner.lock();
        state.session_states.insert(
            session_id.into(),
            SessionState {
                generation: current.connection_generation,
                target: current.clone(),
                snapshot_id: None,
                element_labels: BTreeMap::new(),
            },
        );
        state.session_targets.insert(session_id.into(), current.clone());
        Ok(current)
    }

    pub async fn shutdown(&self) {
        let connection = {
            let mut state = self.inner.lock();
            state.forget_sessions();
            state.session_targets.clear();
            state.connection.take()
        };
        self.inner.tear_down(connection, true);
    }

    pub async fn retire(&self) -> Outcome<()> {
        self.inner.lock().retired = true;
        let inner = self.inner.clone();
        self.inner
            .retirement
            .get_or_init(|| async move { CancelToken::new().scope(inner.finish_retirement()).await })
            .await
            .clone()
    }

    pub async fn reload_configuration(&self) {
        if self.inner.lock().retired {
            return;
        }
        self.shutdown().await;
        if self.inner.discover.is_some() {
            self.inner.lock().source = Source::Discover;
        }
    }
}

fn empty_text() -> ScreenDriverError {
    ScreenDriverError::ToolRejected("Text insertion requires non-empty text.".into())
}

fn window_state_arguments(
    target: &ScreenWindowTarget,
    session_id: &str,
    include_screenshot: bool,
    query: Option<String>,
) -> DriverArguments {
    DriverArguments {
        pid: Some(target.process_id),
        window_id: Some(target.window_id),
        session: Some(session_id.into()),
        include_screenshot: Some(include_screenshot),
        query,
        max_elements: Some(1000),
        timeout_ms: Some(3000),
        tree_format: Some("elements"),
        ..DriverArguments::default()
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn resolved_configuration(&self) -> Option<CuaDriverConfiguration> {
        if let Source::Resolved(configuration) = &self.lock().source {
            return configuration.clone();
        }
        let configuration = self.discover.as_ref().and_then(|discover| discover());
        self.lock().source = Source::Resolved(configuration.clone());
        configuration
    }

    async fn ensure_session(self: &Arc<Self>, session_id: &str) -> Outcome<u64> {
        let generation = self.ensure_started().await?;
        if self.lock().started_sessions.get(session_id) == Some(&generation) {
            return Ok(generation);
        }
        let arguments = DriverArguments { session: Some(session_id.into()), ..DriverArguments::default() };
        self.call_tool("start_session", arguments, generation, None).await?;
        let mut state = self.lock();
        if state.generation() != Some(generation) {
            return screen(ScreenDriverError::ProcessExited);
        }
        state.started_sessions.insert(session_id.into(), generation);
        Ok(generation)
    }

    async fn ensure_started(self: &Arc<Self>) -> Outcome<u64> {
        check()?;
        let waiting = {
            let mut state = self.lock();
            if state.retired {
                return screen(ScreenDriverError::ProcessExited);
            }
            state.reap();
            match state.connection.as_ref().map(|connection| connection.generation) {
                Some(generation) => {
                    let running = state.owned.get_mut(&generation).is_some_and(Owned::root_is_running);
                    if running {
                        let initialization = state
                            .connection
                            .as_ref()
                            .and_then(|connection| connection.initialization.as_ref().map(|(i, _)| i.clone()));
                        Some((generation, initialization))
                    } else {
                        drop(state);
                        self.fail_connection(generation);
                        None
                    }
                }
                None => None,
            }
        };
        if let Some((generation, initialization)) = waiting {
            if let Some(initialization) = initialization {
                initialization.await?;
            }
            check()?;
            return Ok(generation);
        }
        self.start().await
    }

    async fn start(self: &Arc<Self>) -> Outcome<u64> {
        if !self.options.allows_restart && self.lock().next_generation != 0 {
            return screen(ScreenDriverError::ProcessExited);
        }
        let Some(configuration) = self.resolved_configuration() else {
            return screen(ScreenDriverError::Unavailable);
        };
        let mut command = tokio::process::Command::new(&configuration.executable);
        command
            .args(["mcp", "--direct", "--embedded", "--host-bundle-id", &configuration.host_bundle_id])
            .env_clear()
            .envs(CuaDriverClient::embedded_environment(&configuration))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        let (initialization, generation) = {
            let mut state = self.lock();
            if state.retired {
                return screen(ScreenDriverError::ProcessExited);
            }
            let generation = state.next_generation;
            state.next_generation += 1;
            let Ok((mut child, tree)) = ProcessTree::spawn(&mut command) else {
                return screen(ScreenDriverError::Unavailable);
            };
            let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
                return screen(ScreenDriverError::Unavailable);
            };
            state.owned.insert(generation, Owned::new(child, tree));
            let rpc = JsonRpcConnection::new(output, input, true);
            let mut events = rpc.events();
            let weak: Weak<Inner> = Arc::downgrade(self);
            let monitor = cancel::spawn(async move {
                while let Some(event) = events.next().await {
                    if event == JsonRpcEvent::Closed {
                        break;
                    }
                }
                if cancel::is_cancelled() {
                    return;
                }
                if let Some(inner) = weak.upgrade() {
                    inner.fail_connection(generation);
                }
            });
            let weak: Weak<Inner> = Arc::downgrade(self);
            let timeout = self.options.request_timeout;
            let rpc_for_start = rpc.clone();
            let task = cancel::spawn(async move {
                let Some(inner) = weak.upgrade() else { return screen(ScreenDriverError::ProcessExited) };
                rpc_for_start.start();
                let params = JsonValue::object([
                    ("protocolVersion", JsonValue::string("2025-06-18")),
                    ("capabilities", JsonValue::empty_object()),
                    (
                        "clientInfo",
                        JsonValue::object([("name", JsonValue::string("Perry")), ("version", JsonValue::string("1.0"))]),
                    ),
                ]);
                let outcome = async {
                    inner.send(&rpc_for_start, generation, "initialize", params, timeout).await?;
                    rpc_for_start
                        .notify("notifications/initialized", JsonValue::Null)
                        .await
                        .map_err(|_| DriverError::Screen(ScreenDriverError::ProcessExited))
                }
                .await;
                match outcome {
                    Ok(()) => {
                        let mut state = inner.lock();
                        if let Some(connection) = state.connection.as_mut().filter(|c| c.generation == generation) {
                            connection.initialization = None;
                        }
                        Ok(())
                    }
                    Err(error) => {
                        inner.fail_connection(generation);
                        Err(error)
                    }
                }
            });
            let token = task.token().clone();
            let initialization: Initialization = async move {
                task.join().await.unwrap_or(Err(DriverError::Screen(ScreenDriverError::ProcessExited)))
            }
            .boxed()
            .shared();
            state.connection = Some(Connection {
                generation,
                rpc,
                monitor,
                initialization: Some((initialization.clone(), token)),
            });
            (initialization, generation)
        };
        initialization.await?;
        Ok(generation)
    }

    async fn call_tool(
        &self,
        tool: &str,
        arguments: DriverArguments,
        generation: u64,
        timeout: Option<Duration>,
    ) -> Outcome<CuaToolOutput> {
        match self.invoke(tool, arguments.json(), generation, timeout).await {
            Err(DriverError::Screen(ScreenDriverError::ToolRejected(detail)))
                if self.options.allows_foreground_input
                    && arguments.delivery_mode == Some("background")
                    && detail.contains("Background input refused") =>
            {
                let foreground = DriverArguments { delivery_mode: Some("foreground"), ..arguments };
                self.invoke(tool, foreground.json(), generation, timeout).await
            }
            other => other,
        }
    }

    async fn invoke(&self, tool: &str, arguments: Value, generation: u64, timeout: Option<Duration>) -> Outcome<CuaToolOutput> {
        let rpc = {
            let state = self.lock();
            match &state.connection {
                Some(connection) if !state.retired && connection.generation == generation => connection.rpc.clone(),
                _ => return screen(ScreenDriverError::ProcessExited),
            }
        };
        let params = JsonValue::object([
            ("name", JsonValue::string(tool)),
            ("arguments", JsonValue::from_serde(arguments)),
        ]);
        let result =
            self.send(&rpc, generation, "tools/call", params, timeout.unwrap_or(self.options.request_timeout)).await?;
        let result: Value = serde_json::from_slice(&result.data()).unwrap_or(Value::Null);
        let output = CuaToolOutput::new(&result);
        if output.is_error {
            return screen(ScreenDriverError::ToolRejected(output.text));
        }
        Ok(output)
    }

    async fn send(
        &self,
        rpc: &JsonRpcConnection,
        generation: u64,
        method: &str,
        params: JsonValue,
        timeout: Duration,
    ) -> Outcome<JsonValue> {
        check()?;
        let deadline = Instant::now() + timeout;
        let outcome = tokio::select! {
            outcome = rpc.request(method, params) => outcome,
            _ = tokio::time::sleep_until(deadline) => {
                self.fail_connection(generation);
                return screen(ScreenDriverError::RequestTimedOut);
            }
        };
        match outcome {
            Ok(result) => Ok(result),
            Err(BrainError::Cancelled) => Err(DriverError::Cancelled),
            Err(BrainError::JsonRpc(error)) if error.code != -32098 => {
                screen(ScreenDriverError::ProtocolFailure(error.message))
            }
            Err(_) => screen(ScreenDriverError::ProcessExited),
        }
    }

    fn fail_connection(&self, generation: u64) {
        let connection = {
            let mut state = self.lock();
            if state.generation() != Some(generation) {
                return;
            }
            state.forget_sessions();
            state.connection.take()
        };
        self.tear_down(connection, true);
    }

    /// Closes the pipes and, with `terminate`, asks the driver to exit: `SIGTERM` to its process
    /// group on Linux and macOS. Windows has no polite request, so there the closed stdin is the
    /// request, and retirement or dropping the client ends the job.
    fn tear_down(&self, connection: Option<Connection>, terminate: bool) {
        let Some(connection) = connection else { return };
        connection.monitor.cancel();
        if let Some((_, token)) = &connection.initialization {
            token.cancel();
        }
        connection.rpc.close();
        let generation = connection.generation;
        drop(connection);
        if terminate && cfg!(unix) {
            let mut state = self.lock();
            if let Some(owned) = state.owned.get_mut(&generation)
                && owned.root_is_running()
            {
                let _ = owned.tree.terminate();
            }
        }
    }

    async fn finish_retirement(self: Arc<Self>) -> Outcome<()> {
        let started = Instant::now();
        let connection = {
            let mut state = self.lock();
            state.forget_sessions();
            state.session_targets.clear();
            state.connection.take()
        };
        self.tear_down(connection, false);
        self.signal_owned(false)?;
        if self.wait_for_termination(started + Duration::from_millis(200)).await {
            return Ok(());
        }
        self.signal_owned(true)?;
        if self.wait_for_termination(started + Duration::from_millis(490)).await {
            Ok(())
        } else {
            screen(ScreenDriverError::TerminationUnconfirmed)
        }
    }

    fn signal_owned(&self, kill: bool) -> Outcome<()> {
        let mut state = self.lock();
        for owned in state.owned.values_mut() {
            if owned.has_exited() {
                continue;
            }
            let sent = if kill { owned.tree.kill() } else { owned.tree.terminate() };
            if sent.is_err() {
                return screen(ScreenDriverError::TerminationUnconfirmed);
            }
        }
        Ok(())
    }

    async fn wait_for_termination(&self, deadline: Instant) -> bool {
        loop {
            {
                let mut state = self.lock();
                state.reap();
                if state.owned.is_empty() {
                    return true;
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            tokio::time::sleep_until(deadline.min(now + Duration::from_millis(5))).await;
        }
    }

    async fn list_windows(&self, generation: u64, session_id: &str) -> Outcome<Vec<ScreenWindowTarget>> {
        let arguments = DriverArguments { on_screen_only: Some(false), ..DriverArguments::default() };
        let output = self.call_tool("list_windows", arguments, generation, Some(READ_TIMEOUT)).await?;
        let Some(list) = output.window_list() else {
            return screen(ScreenDriverError::ProtocolFailure("list_windows returned no window list".into()));
        };
        let identify = self.resolved_configuration().and_then(|configuration| configuration.bundle_identifier);
        Ok(list
            .windows
            .into_iter()
            .flatten()
            .filter_map(|window| {
                let bundle_id = window
                    .bundle_id
                    .clone()
                    .or_else(|| identify.as_ref().and_then(|identify| identify(window.pid)))
                    .filter(|bundle_id| !bundle_id.is_empty() && !is_shell_window(bundle_id, &window.title))?;
                Some(ScreenWindowTarget {
                    bundle_id,
                    process_id: window.pid,
                    window_id: window.window_id,
                    connection_generation: generation,
                    session_id: session_id.into(),
                    title: window.title,
                    x: window.x,
                    y: window.y,
                    width: window.width,
                    height: window.height,
                    z_index: window.z_index,
                    is_on_screen: window.is_on_screen.unwrap_or(true),
                    is_on_current_space: window.on_current_space.unwrap_or(true),
                })
            })
            .collect())
    }

    fn select_target(&self, windows: Vec<ScreenWindowTarget>, hint: Option<&ScreenTargetHint>) -> Option<ScreenWindowTarget> {
        let host = normalized_app_id(&self.resolved_configuration()?.host_bundle_id);
        let scoped: Vec<ScreenWindowTarget> = windows
            .into_iter()
            .filter(|window| {
                if normalized_app_id(&window.bundle_id) == host {
                    return false;
                }
                if let Some(bundle_id) = hint.and_then(|hint| hint.bundle_id.as_ref())
                    && window.bundle_id.to_lowercase() != bundle_id.to_lowercase()
                {
                    return false;
                }
                hint.and_then(|hint| hint.process_id).is_none_or(|process_id| process_id == window.process_id)
            })
            .collect();
        if let Some(window_id) = hint.and_then(|hint| hint.window_id) {
            return scoped.into_iter().find(|window| window.window_id == window_id);
        }
        let title = hint.and_then(|hint| hint.window_title.as_deref()).map(str::trim).filter(|title| !title.is_empty());
        let usable: Vec<ScreenWindowTarget> = if title.is_some() {
            scoped
        } else {
            scoped.into_iter().filter(|window| window.width > 80.0 && window.height > 60.0).collect()
        };
        let visible: Vec<&ScreenWindowTarget> =
            usable.iter().filter(|window| window.is_on_screen && window.is_on_current_space).collect();
        let candidates: Vec<&ScreenWindowTarget> = if visible.is_empty() { usable.iter().collect() } else { visible };
        if let Some(title) = title {
            let title = title.to_lowercase();
            return candidates.into_iter().find(|window| window.title.to_lowercase() == title).cloned();
        }
        candidates
            .into_iter()
            .reduce(|best, window| {
                let window_ranks_higher = match (best.z_index, window.z_index) {
                    (Some(left), Some(right)) if left != right => left < right,
                    _ => best.width * best.height < window.width * window.height,
                };
                if window_ranks_higher { window } else { best }
            })
            .cloned()
    }

    fn ensure_target_allowed(&self, target: &ScreenWindowTarget) -> Outcome<()> {
        if self.trust_guard.is_window_blocked(Some(&WindowContext::new(target.bundle_id.clone(), target.title.clone())))
        {
            return screen(ScreenDriverError::ProtectedTarget);
        }
        Ok(())
    }

    fn validate_resolved_target(&self, target: &ScreenWindowTarget, session_id: &str) -> Outcome<u64> {
        if target.session_id != session_id {
            return screen(ScreenDriverError::TargetSessionMismatch);
        }
        let generation = target.connection_generation;
        {
            let state = self.lock();
            if state.generation() != Some(generation) || state.started_sessions.get(session_id) != Some(&generation) {
                return screen(ScreenDriverError::ProcessExited);
            }
        }
        self.ensure_target_allowed(target)?;
        Ok(generation)
    }

    async fn live_window(&self, target: &ScreenWindowTarget, generation: u64, session_id: &str) -> Outcome<ScreenWindowTarget> {
        let current = self
            .list_windows(generation, session_id)
            .await?
            .into_iter()
            .find(|window| window.process_id == target.process_id && window.window_id == target.window_id);
        let Some(current) = current else { return screen(ScreenDriverError::TargetNotFound) };
        self.ensure_target_allowed(&current)?;
        Ok(current)
    }

    async fn refresh_resolved_target(&self, target: &ScreenWindowTarget, session_id: &str) -> Outcome<ScreenWindowTarget> {
        let generation = self.validate_resolved_target(target, session_id)?;
        self.live_window(target, generation, session_id).await
    }

    async fn refresh_session_target(&self, session_id: &str) -> Outcome<SessionState> {
        let previous = {
            let state = self.lock();
            state.session_states.get(session_id).filter(|previous| Some(previous.generation) == state.generation()).cloned()
        };
        if let Some(previous) = previous {
            let target = self.refresh_resolved_target(&previous.target, session_id).await?;
            let refreshed = SessionState { target: target.clone(), ..previous };
            let mut state = self.lock();
            state.session_states.insert(session_id.into(), refreshed.clone());
            state.session_targets.insert(session_id.into(), target);
            return Ok(refreshed);
        }
        let (bound, generation) = {
            let state = self.lock();
            let bound = state.session_targets.get(session_id).cloned();
            match (bound, state.generation()) {
                (Some(bound), Some(generation)) if state.started_sessions.get(session_id) == Some(&generation) => {
                    (bound, generation)
                }
                _ => return screen(ScreenDriverError::TargetNotFound),
            }
        };
        let target = self.live_window(&bound, generation, session_id).await?;
        let session = SessionState { generation, target: target.clone(), snapshot_id: None, element_labels: BTreeMap::new() };
        let mut state = self.lock();
        state.session_states.insert(session_id.into(), session.clone());
        state.session_targets.insert(session_id.into(), target);
        Ok(session)
    }

    fn window_arguments(&self, target: &ScreenWindowTarget, session_id: &str) -> DriverArguments {
        let foreground = self.options.allows_foreground_input && is_foreground_only(&target.bundle_id);
        DriverArguments {
            pid: Some(target.process_id),
            window_id: Some(target.window_id),
            session: Some(session_id.into()),
            delivery_mode: Some(if foreground { "foreground" } else { "background" }),
            ..DriverArguments::default()
        }
    }

    async fn perform(&self, operation: &Operation, session: &SessionState, session_id: &str) -> Outcome<CuaToolOutput> {
        if let Operation::Steps(operations) = operation {
            let mut steps = Vec::new();
            for operation in operations {
                let mut call = self.request(operation, session, session_id, true).await?;
                call.arguments.session = None;
                steps.push(json!({ "tool": call.tool, "args": call.arguments.json() }));
            }
            let arguments = json!({
                "steps": steps,
                "session": session_id,
                "foreground_fallback": self.options.allows_foreground_input,
                "delay_ms": STEP_DELAY_MS,
            });
            return self.invoke("run_steps", arguments, session.generation, None).await;
        }
        let call = self.request(operation, session, session_id, true).await?;
        match self.call_tool(call.tool, call.arguments, session.generation, None).await {
            Err(DriverError::Screen(error)) if error.is_stale_target() => {
                if !operation.target().is_some_and(ComputerTarget::has_fresh_selector) {
                    return screen(error);
                }
                let refreshed = self.request(operation, session, session_id, false).await?;
                self.call_tool(refreshed.tool, refreshed.arguments, session.generation, None).await
            }
            other => other,
        }
    }

    async fn request(
        &self,
        operation: &Operation,
        session: &SessionState,
        session_id: &str,
        trusts_snapshot_token: bool,
    ) -> Outcome<DriverCall> {
        let call = |tool, arguments| Ok(DriverCall { tool, arguments });
        match operation {
            Operation::Click(target) => {
                call("click", self.pointer_arguments(target, session, session_id, trusts_snapshot_token).await?)
            }
            Operation::RightClick(target) => {
                call("right_click", self.pointer_arguments(target, session, session_id, trusts_snapshot_token).await?)
            }
            Operation::DoubleClick(target) => {
                call("double_click", self.pointer_arguments(target, session, session_id, trusts_snapshot_token).await?)
            }
            Operation::TypeText { text, target } => {
                let mut arguments = match target {
                    Some(target) => self.pointer_arguments(target, session, session_id, trusts_snapshot_token).await?,
                    None => self.target_arguments(None, session, session_id, false, trusts_snapshot_token).await?,
                };
                arguments.text = Some(text.clone());
                arguments.delay_ms = Some(10);
                call("type_text", arguments)
            }
            Operation::SetValue { value, target } => {
                let Some(token) = self.element_token(Some(target), session, session_id, trusts_snapshot_token).await? else {
                    return screen(ScreenDriverError::TargetNotFound);
                };
                call(
                    "set_value",
                    DriverArguments {
                        session: Some(session_id.into()),
                        element_token: Some(token),
                        value: Some(value.clone()),
                        ..DriverArguments::default()
                    },
                )
            }
            Operation::Scroll { direction, amount, by, target } => {
                let mut arguments =
                    self.target_arguments(target.as_ref(), session, session_id, false, trusts_snapshot_token).await?;
                arguments.direction = Some(direction.raw_value().into());
                arguments.amount = Some(*amount);
                arguments.by = by.map(|by| by.raw_value().into());
                call("scroll", arguments)
            }
            Operation::PressKey { key, modifiers, target } => {
                let mut arguments =
                    self.target_arguments(target.as_ref(), session, session_id, false, trusts_snapshot_token).await?;
                arguments.key = Some(key.clone());
                arguments.modifiers = modifiers.clone();
                call("press_key", arguments)
            }
            Operation::Hotkey { keys, target } => {
                let mut arguments =
                    self.target_arguments(target.as_ref(), session, session_id, false, trusts_snapshot_token).await?;
                arguments.keys = Some(keys.clone());
                call("hotkey", arguments)
            }
            Operation::Drag { from, to, duration_milliseconds, steps } => {
                let mut arguments = self.window_arguments(&session.target, session_id);
                arguments.from_x = Some(from.x);
                arguments.from_y = Some(from.y);
                arguments.to_x = Some(to.x);
                arguments.to_y = Some(to.y);
                arguments.duration_ms = *duration_milliseconds;
                arguments.steps = *steps;
                call("drag", arguments)
            }
            Operation::Steps(_) => screen(ScreenDriverError::UnsupportedAction),
        }
    }

    async fn target_arguments(
        &self,
        target: Option<&ComputerTarget>,
        session: &SessionState,
        session_id: &str,
        requires_target: bool,
        trusts_snapshot_token: bool,
    ) -> Outcome<DriverArguments> {
        let mut arguments = self.window_arguments(&session.target, session_id);
        if let Some(token) = self.element_token(target, session, session_id, trusts_snapshot_token).await? {
            arguments.element_token = Some(token);
        } else if let Some(point) = target.and_then(ComputerTarget::point) {
            arguments.x = Some(point.x);
            arguments.y = Some(point.y);
        } else if requires_target {
            return screen(ScreenDriverError::TargetNotFound);
        }
        Ok(arguments)
    }

    async fn pointer_arguments(
        &self,
        target: &ComputerTarget,
        session: &SessionState,
        session_id: &str,
        trusts_snapshot_token: bool,
    ) -> Outcome<DriverArguments> {
        let arguments = self.target_arguments(Some(target), session, session_id, true, trusts_snapshot_token).await;
        match (arguments, target.point()) {
            (Err(DriverError::Screen(ScreenDriverError::TargetNotFound)), Some(point)) => {
                let point = ComputerTarget::Point(point);
                self.target_arguments(Some(&point), session, session_id, true, trusts_snapshot_token).await
            }
            (arguments, _) => arguments,
        }
    }

    async fn element_token(
        &self,
        target: Option<&ComputerTarget>,
        session: &SessionState,
        session_id: &str,
        trusts_snapshot_token: bool,
    ) -> Outcome<Option<String>> {
        let Some(target) = target.filter(|target| target.has_fresh_selector()) else { return Ok(None) };
        if trusts_snapshot_token
            && let (Some(id), Some(snapshot_id)) = (target.id(), session.snapshot_id.as_deref())
            && id.starts_with(&format!("{snapshot_id}:"))
        {
            return Ok(Some(id.to_owned()));
        }
        if let Some(label) = target.label().filter(|label| !label.is_empty()) {
            return self.query_element_token(label, session, session_id).await.map(Some);
        }
        let Some(id) = target.id() else { return Ok(None) };
        if let Some(label) = session.element_labels.get(id) {
            return self.query_element_token(label, session, session_id).await.map(Some);
        }
        let token = id.trim_matches(|character| character == '[' || character == ']');
        if !token.starts_with('s') {
            return screen(ScreenDriverError::TargetNotFound);
        }
        Ok(Some(token.to_owned()))
    }

    async fn query_element_token(&self, label: &str, session: &SessionState, session_id: &str) -> Outcome<String> {
        let output = self
            .call_tool(
                "get_window_state",
                window_state_arguments(&session.target, session_id, false, Some(label.into())),
                session.generation,
                Some(READ_TIMEOUT),
            )
            .await?;
        let Some(window) = output.window_state() else { return screen(ScreenDriverError::TargetNotFound) };
        let Some(token) = window.unique_token_matching(label) else { return screen(ScreenDriverError::TargetNotFound) };
        let mut state = self.lock();
        let current = state.session_states.get(session_id).cloned();
        let mut labels = current.as_ref().map(|current| current.element_labels.clone()).unwrap_or_default();
        labels.extend(window.labels());
        state.session_states.insert(
            session_id.into(),
            SessionState {
                generation: session.generation,
                target: session.target.clone(),
                snapshot_id: window.snapshot_id.clone().or_else(|| current.and_then(|current| current.snapshot_id)),
                element_labels: labels,
            },
        );
        Ok(token)
    }
}
