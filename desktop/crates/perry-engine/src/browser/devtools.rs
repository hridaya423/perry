//! `ChromeDevTools` and `ChromeEndpoint`: one Chrome DevTools Protocol
//! connection to the person's Chromium browser, and how to find it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use futures::future::BoxFuture;
use futures::{SinkExt, StreamExt};
use perry_brain::json_value::JsonValue;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserError {
    RemoteDebuggingOff,
    NotRunning,
    PermissionBlocked,
    NoTab,
    ProtectedPage,
    TimedOut(String),
    ConnectionLost,
    ConnectionRefused,
    Chrome(String),
}

impl std::fmt::Display for BrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RemoteDebuggingOff => f.write_str(
                "Remote debugging is off in the browser. Call browser.connect: it asks the user, then turns it on.",
            ),
            Self::NotRunning => f.write_str(
                "No browser is letting Perry in. If Chrome, Edge, Brave or Arc is open, call browser.connect: it asks the user, then turns on remote debugging.",
            ),
            Self::PermissionBlocked => {
                f.write_str("Chrome is waiting for you to click Allow on its “Allow remote debugging?” prompt.")
            }
            Self::NoTab => f.write_str("There’s no web page open in the browser."),
            Self::ProtectedPage => f.write_str("I won’t look at or use a page that holds sensitive information."),
            Self::TimedOut(method) => write!(f, "The browser took too long to answer ({method})."),
            Self::ConnectionLost | Self::ConnectionRefused => f.write_str("The connection to the browser closed. Try again."),
            Self::Chrome(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for BrowserError {}

/// The system a browser table is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Windows,
    Linux,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// The folder a browser's profile path is relative to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileBase {
    /// The home folder (macOS `Library/Application Support/...`).
    Home,
    /// `%LOCALAPPDATA%`, else `~/AppData/Local`.
    LocalAppData,
    /// `$XDG_CONFIG_HOME`, else `~/.config`.
    Config,
}

/// `ChromeEndpoint.Browser`: where a Chromium browser keeps its profile, and its app id
/// (macOS bundle ID, Windows executable name, Linux desktop file ID).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Browser {
    pub profile: &'static str,
    pub base: ProfileBase,
    pub app_id: &'static str,
}

const fn browser(base: ProfileBase, profile: &'static str, app_id: &'static str) -> Browser {
    Browser { profile, base, app_id }
}

const MACOS: [Browser; 15] = [
    browser(ProfileBase::Home, "Library/Application Support/Google/Chrome", "com.google.Chrome"),
    browser(ProfileBase::Home, "Library/Application Support/Google/Chrome Beta", "com.google.Chrome.beta"),
    browser(ProfileBase::Home, "Library/Application Support/Google/Chrome Dev", "com.google.Chrome.dev"),
    browser(ProfileBase::Home, "Library/Application Support/Google/Chrome Canary", "com.google.Chrome.canary"),
    browser(
        ProfileBase::Home,
        "Library/Application Support/Google/Chrome for Testing",
        "com.google.chrome.for.testing",
    ),
    browser(ProfileBase::Home, "Library/Application Support/Chromium", "org.chromium.Chromium"),
    browser(ProfileBase::Home, "Library/Application Support/Arc/User Data", "company.thebrowser.Browser"),
    browser(ProfileBase::Home, "Library/Application Support/Dia/User Data", "company.thebrowser.dia"),
    browser(ProfileBase::Home, "Library/Application Support/Comet", "ai.perplexity.comet"),
    browser(ProfileBase::Home, "Library/Application Support/Microsoft Edge", "com.microsoft.edgemac"),
    browser(ProfileBase::Home, "Library/Application Support/Microsoft Edge Beta", "com.microsoft.edgemac.Beta"),
    browser(ProfileBase::Home, "Library/Application Support/Microsoft Edge Dev", "com.microsoft.edgemac.Dev"),
    browser(ProfileBase::Home, "Library/Application Support/Microsoft Edge Canary", "com.microsoft.edgemac.Canary"),
    browser(ProfileBase::Home, "Library/Application Support/BraveSoftware/Brave-Browser", "com.brave.Browser"),
    browser(ProfileBase::Home, "Library/Application Support/Vivaldi", "com.vivaldi.Vivaldi"),
];

const WINDOWS: [Browser; 10] = [
    browser(ProfileBase::LocalAppData, "Google/Chrome/User Data", "chrome.exe"),
    browser(ProfileBase::LocalAppData, "Google/Chrome Beta/User Data", "chrome.exe"),
    browser(ProfileBase::LocalAppData, "Google/Chrome Dev/User Data", "chrome.exe"),
    browser(ProfileBase::LocalAppData, "Google/Chrome SxS/User Data", "chrome.exe"),
    browser(ProfileBase::LocalAppData, "Microsoft/Edge/User Data", "msedge.exe"),
    browser(ProfileBase::LocalAppData, "Microsoft/Edge Beta/User Data", "msedge.exe"),
    browser(ProfileBase::LocalAppData, "Microsoft/Edge Dev/User Data", "msedge.exe"),
    browser(ProfileBase::LocalAppData, "Microsoft/Edge SxS/User Data", "msedge.exe"),
    browser(ProfileBase::LocalAppData, "BraveSoftware/Brave-Browser/User Data", "brave.exe"),
    browser(ProfileBase::LocalAppData, "Vivaldi/User Data", "vivaldi.exe"),
];

const LINUX: [Browser; 8] = [
    browser(ProfileBase::Config, "google-chrome", "google-chrome.desktop"),
    browser(ProfileBase::Config, "google-chrome-beta", "google-chrome-beta.desktop"),
    browser(ProfileBase::Config, "google-chrome-unstable", "google-chrome-unstable.desktop"),
    browser(ProfileBase::Config, "chromium", "chromium.desktop"),
    browser(ProfileBase::Config, "chromium", "chromium-browser.desktop"),
    browser(ProfileBase::Config, "microsoft-edge", "microsoft-edge.desktop"),
    browser(ProfileBase::Config, "BraveSoftware/Brave-Browser", "brave-browser.desktop"),
    browser(ProfileBase::Config, "vivaldi", "vivaldi-stable.desktop"),
];

/// An app that is running: its id and display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningApp {
    pub app_id: String,
    pub name: String,
}

pub type Environment = HashMap<String, String>;

fn same_ignoring_case(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub struct ChromeEndpoint;

impl ChromeEndpoint {
    pub const OVERRIDE_KEY: &'static str = "PERRY_BROWSER_CDP_URL";

    pub fn browsers(os: Os) -> &'static [Browser] {
        match os {
            Os::MacOs => &MACOS,
            Os::Windows => &WINDOWS,
            Os::Linux => &LINUX,
        }
    }

    /// The browser named `name` among the running ones, or with no name, the frontmost running browser.
    pub fn browser(os: Os, name: Option<&str>, running: &[RunningApp], window_order: &[String]) -> Option<Browser> {
        let table = Self::browsers(os);
        let known = |id: &str| table.iter().any(|browser| Self::id_matches(os, browser.app_id, id));
        let open: Vec<&RunningApp> = running.iter().filter(|app| known(&app.app_id)).collect();
        let app_id = match name {
            Some(name) => open
                .iter()
                .find(|app| same_ignoring_case(&app.name, name) || same_ignoring_case(&app.app_id, name))
                .map(|app| app.app_id.clone()),
            None => window_order
                .iter()
                .find(|owner| open.iter().any(|app| Self::id_matches(os, &app.app_id, owner)))
                .cloned(),
        }?;
        table.iter().find(|browser| Self::id_matches(os, browser.app_id, &app_id)).copied()
    }

    fn id_matches(os: Os, table_id: &str, id: &str) -> bool {
        match os {
            Os::MacOs => table_id == id,
            Os::Windows | Os::Linux => same_ignoring_case(table_id, id),
        }
    }

    pub fn is_browser(os: Os, app_id: &str) -> bool {
        Self::browsers(os).iter().any(|browser| same_ignoring_case(browser.app_id, app_id))
    }

    pub fn profile_directory(browser: &Browser, environment: &Environment, home: &Path) -> PathBuf {
        let from_environment = |key: &str| environment.get(key).filter(|value| !value.is_empty()).map(PathBuf::from);
        let base = match browser.base {
            ProfileBase::Home => home.to_path_buf(),
            ProfileBase::LocalAppData => {
                from_environment("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local"))
            }
            ProfileBase::Config => from_environment("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
        };
        browser.profile.split('/').fold(base, |path, component| path.join(component))
    }

    pub fn active_port_file(browser: &Browser, environment: &Environment, home: &Path) -> PathBuf {
        Self::profile_directory(browser, environment, home).join("DevToolsActivePort")
    }

    /// `DevToolsActivePort`: the port on the first line, the browser endpoint's path on the second.
    pub fn active_port(contents: &str) -> Option<(u16, String)> {
        let lines: Vec<&str> = contents.lines().map(|line| line.trim_matches([' ', '\t'])).collect();
        let port = lines.first()?.parse::<i64>().ok().filter(|port| *port > 0)?;
        Some((u16::try_from(port).ok()?, lines.get(1).map_or(String::new(), |path| (*path).to_owned())))
    }

    /// The "Allow remote debugging" switch in the profile's `Local State`, if it was ever set.
    pub fn remote_debugging_setting(local_state: &[u8]) -> Option<bool> {
        let state = JsonValue::parse(local_state).ok()?;
        state.get("devtools")?.get("remote_debugging")?.get("user-enabled")?.as_bool()
    }

    /// The browser's WebSocket endpoint: the override, else the first profile whose browser answers.
    pub async fn discover(environment: &Environment, home: &Path, os: Os) -> Result<String, BrowserError> {
        if let Some(value) = environment.get(Self::OVERRIDE_KEY)
            && let Ok(url) = url::Url::parse(value)
        {
            if url.scheme() == "ws" || url.scheme() == "wss" {
                return Ok(value.clone());
            }
            return Self::web_socket_url(value).await?.ok_or(BrowserError::NotRunning);
        }
        let mut debugging_off = false;
        for browser in Self::browsers(os) {
            let directory = Self::profile_directory(browser, environment, home);
            if let Ok(local_state) = std::fs::read(directory.join("Local State"))
                && Self::remote_debugging_setting(&local_state) == Some(false)
            {
                debugging_off = true;
            }
            let Some((port, path)) = std::fs::read_to_string(directory.join("DevToolsActivePort"))
                .ok()
                .and_then(|contents| Self::active_port(&contents))
            else {
                continue;
            };
            match Self::web_socket_url(&format!("http://127.0.0.1:{port}")).await {
                Ok(Some(url)) => return Ok(url),
                Ok(None) if !path.is_empty() => return Ok(format!("ws://127.0.0.1:{port}{path}")),
                Ok(None) => {}
                Err(BrowserError::PermissionBlocked) => return Err(BrowserError::PermissionBlocked),
                Err(_) => {}
            }
        }
        Err(if debugging_off { BrowserError::RemoteDebuggingOff } else { BrowserError::NotRunning })
    }

    async fn web_socket_url(base: &str) -> Result<Option<String>, BrowserError> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|error| BrowserError::Chrome(error.to_string()))?;
        let url = format!("{}/json/version", base.trim_end_matches('/'));
        let response = client.get(url).send().await.map_err(|error| BrowserError::Chrome(error.to_string()))?;
        match response.status().as_u16() {
            200 => {
                let body = response.bytes().await.map_err(|error| BrowserError::Chrome(error.to_string()))?;
                Ok(JsonValue::parse(&body)
                    .ok()
                    .and_then(|value| value.get("webSocketDebuggerUrl").and_then(JsonValue::as_str).map(str::to_owned)))
            }
            403 => Err(BrowserError::PermissionBlocked),
            _ => Ok(None),
        }
    }

    /// The home folder, as `FileManager.homeDirectoryForCurrentUser`.
    pub fn home() -> PathBuf {
        perry_brain::fs_util::home_directory()
    }
}

/// Finds the browser's WebSocket URL each time a connection opens.
pub type Discover = Arc<dyn Fn() -> BoxFuture<'static, Result<String, BrowserError>> + Send + Sync>;

type Reply = oneshot::Sender<Result<JsonValue, BrowserError>>;

struct Connection {
    id: u64,
    outgoing: mpsc::UnboundedSender<Message>,
}

#[derive(Default)]
struct State {
    connection: Option<Connection>,
    connections: u64,
    next_id: i64,
    pending: HashMap<i64, Reply>,
    dialogs: HashMap<String, JsonValue>,
    drag_data: HashMap<String, JsonValue>,
}

struct Inner {
    discover: Discover,
    state: Mutex<State>,
    connecting: tokio::sync::Mutex<()>,
    loads: broadcast::Sender<String>,
}

/// `ChromeDevTools`. Clones share one connection.
#[derive(Clone)]
pub struct ChromeDevTools {
    inner: Arc<Inner>,
}

impl ChromeDevTools {
    pub fn new(discover: Discover) -> Self {
        Self {
            inner: Arc::new(Inner {
                discover,
                state: Mutex::new(State::default()),
                connecting: tokio::sync::Mutex::new(()),
                loads: broadcast::Sender::new(16),
            }),
        }
    }

    /// Discovers the browser from this process's environment and the person's profiles.
    pub fn discovering() -> Self {
        Self::new(Arc::new(|| {
            Box::pin(async {
                let environment: Environment = std::env::vars().collect();
                ChromeEndpoint::discover(&environment, &ChromeEndpoint::home(), Os::current()).await
            })
        }))
    }

    pub async fn send(
        &self,
        method: &str,
        params: JsonValue,
        session: Option<&str>,
        timeout: Duration,
    ) -> Result<JsonValue, BrowserError> {
        let outgoing = self.connected().await?;
        self.request(&outgoing, method, params, session, timeout).await
    }

    pub fn dialog(&self, session: &str) -> Option<JsonValue> {
        self.inner.lock().dialogs.get(session).cloned()
    }

    /// The session of each `Page.loadEventFired` from now on. A hint only: the sender may be an earlier page.
    pub(super) fn loads(&self) -> broadcast::Receiver<String> {
        self.inner.loads.subscribe()
    }

    pub fn take_drag_data(&self, session: &str) -> Option<JsonValue> {
        self.inner.lock().drag_data.remove(session)
    }

    async fn request(
        &self,
        outgoing: &mpsc::UnboundedSender<Message>,
        method: &str,
        params: JsonValue,
        session: Option<&str>,
        timeout: Duration,
    ) -> Result<JsonValue, BrowserError> {
        let (reply, answer) = oneshot::channel();
        let id = {
            let mut state = self.inner.lock();
            state.next_id += 1;
            let id = state.next_id;
            state.pending.insert(id, reply);
            id
        };
        struct Pending<'a>(&'a Inner, i64);
        impl Drop for Pending<'_> {
            fn drop(&mut self) {
                self.0.lock().pending.remove(&self.1);
            }
        }
        let _pending = Pending(&self.inner, id);
        let mut message = vec![
            ("id", JsonValue::Number(id as f64)),
            ("method", JsonValue::string(method)),
            ("params", if params == JsonValue::Null { JsonValue::empty_object() } else { params }),
        ];
        if let Some(session) = session {
            message.push(("sessionId", JsonValue::string(session)));
        }
        outgoing
            .send(Message::text(JsonValue::object(message).to_json_string()))
            .map_err(|_| BrowserError::ConnectionLost)?;
        tokio::time::timeout(timeout, answer)
            .await
            .map_err(|_| BrowserError::TimedOut(method.to_owned()))?
            .map_err(|_| BrowserError::ConnectionLost)?
    }

    async fn connected(&self) -> Result<mpsc::UnboundedSender<Message>, BrowserError> {
        let _connecting = self.inner.connecting.lock().await;
        if let Some(connection) = &self.inner.lock().connection
            && !connection.outgoing.is_closed()
        {
            return Ok(connection.outgoing.clone());
        }
        let url = (self.inner.discover)().await?;
        let mut config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default();
        config.max_message_size = Some(64 * 1024 * 1024);
        config.max_frame_size = Some(64 * 1024 * 1024);
        let (socket, _) = tokio_tungstenite::connect_async_with_config(url.as_str(), Some(config), false)
            .await
            .map_err(|error| match error {
                tokio_tungstenite::tungstenite::Error::Io(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                    BrowserError::ConnectionRefused
                }
                _ => BrowserError::ConnectionLost,
            })?;
        let (mut write, mut read) = socket.split();
        let (outgoing, mut queue) = mpsc::unbounded_channel::<Message>();
        let id = {
            let mut state = self.inner.lock();
            state.connections += 1;
            let id = state.connections;
            state.connection = Some(Connection { id, outgoing: outgoing.clone() });
            id
        };
        let writer_outgoing = outgoing.clone();
        tokio::spawn(async move {
            while let Some(message) = queue.recv().await {
                if write.send(message).await.is_err() {
                    break;
                }
            }
            let _ = write.close().await;
            drop(writer_outgoing);
        });
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            while let Some(Ok(message)) = read.next().await {
                let Some(inner) = weak.upgrade() else { return };
                let data = match message {
                    Message::Text(text) => text.as_bytes().to_vec(),
                    Message::Binary(bytes) => bytes.to_vec(),
                    Message::Close(_) => break,
                    _ => continue,
                };
                inner.handle(&data);
            }
            if let Some(inner) = weak.upgrade() {
                inner.closed(id);
            }
        });
        if let Err(error) = self
            .request(&outgoing, "Browser.getVersion", JsonValue::empty_object(), None, Duration::from_secs(120))
            .await
        {
            self.inner.closed(id);
            return Err(error);
        }
        Ok(outgoing)
    }
}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn handle(&self, data: &[u8]) {
        let Ok(value) = JsonValue::parse(data) else { return };
        let mut state = self.lock();
        if let Some(id) = value.get("id").and_then(JsonValue::as_f64).map(|id| id as i64)
            && let Some(reply) = state.pending.remove(&id)
        {
            let result = match value.get("error") {
                Some(error) => Err(BrowserError::Chrome(
                    error
                        .get("message")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("Chrome refused the request.")
                        .to_owned(),
                )),
                None => Ok(value.get("result").cloned().unwrap_or_else(JsonValue::empty_object)),
            };
            let _ = reply.send(result);
            return;
        }
        let Some(method) = value.get("method").and_then(JsonValue::as_str) else { return };
        let session = value.get("sessionId").and_then(JsonValue::as_str).map(str::to_owned);
        match (method, session) {
            ("Page.javascriptDialogOpening", Some(session)) => match value.get("params") {
                Some(params) => {
                    state.dialogs.insert(session, params.clone());
                }
                None => {
                    state.dialogs.remove(&session);
                }
            },
            ("Page.javascriptDialogClosed", Some(session)) => {
                state.dialogs.remove(&session);
            }
            ("Page.loadEventFired", Some(session)) => {
                let _ = self.loads.send(session);
            }
            ("Input.dragIntercepted", Some(session)) => match value.get("params").and_then(|params| params.get("data"))
            {
                Some(data) => {
                    state.drag_data.insert(session, data.clone());
                }
                None => {
                    state.drag_data.remove(&session);
                }
            },
            ("Target.detachedFromTarget", _) => {
                if let Some(detached) =
                    value.get("params").and_then(|params| params.get("sessionId")).and_then(JsonValue::as_str)
                {
                    state.dialogs.remove(detached);
                    state.drag_data.remove(detached);
                }
            }
            _ => {}
        }
    }

    /// The connection `id` closed: when it is the current one, every waiting call fails.
    fn closed(&self, id: u64) {
        let mut state = self.lock();
        if state.connection.as_ref().is_none_or(|connection| connection.id != id) {
            return;
        }
        state.connection = None;
        state.dialogs.clear();
        state.drag_data.clear();
        for (_, reply) in state.pending.drain() {
            let _ = reply.send(Err(BrowserError::ConnectionLost));
        }
    }
}
