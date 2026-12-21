//! `CustomConnectors.swift`: MCP servers the person adds, their keys and sign-ins in the secret
//! store, and their tools on the agent's tool host.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use perry_brain::error::BrainError;
use perry_brain::mcp::authorization::{McpAuthChallenge, McpAuthorizationUserAgent, McpAuthorizer, McpOAuthCredential};
use perry_brain::mcp::connector::{HttpMcpTransport, McpConnector, McpHttpPerforming, McpTransport, StdioMcpTransport};
use perry_brain::mcp::oauth_session::McpOAuthSession;
use perry_brain::tools::tool_host::PerryToolHost;
use perry_contract::state::connectors::{ConnectorRow, ConnectorSecret, ConnectorStatus, ConnectorsSlice, Endpoint};
use perry_core::date::Date;
use perry_core::keychain_store::KeychainStore;
use perry_platform::FileSystem;
use serde_json::{Map, Value, json};
use tokio::sync::watch;
use url::Url;
use uuid::Uuid;

pub const KEYCHAIN_SERVICE: &str = "dev.perry.connectors";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CustomEndpoint {
    Command(String),
    Url(Url),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CustomSecret {
    Environment(String),
    Bearer,
    Oauth,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CustomConnector {
    pub id: Uuid,
    pub name: String,
    pub endpoint: CustomEndpoint,
    pub secret: Option<CustomSecret>,
}

impl CustomConnector {
    pub fn new(name: impl Into<String>, endpoint: CustomEndpoint, secret: Option<CustomSecret>) -> Self {
        Self { id: Uuid::new_v4(), name: name.into(), endpoint, secret }
    }

    pub fn summary(&self) -> String {
        match &self.endpoint {
            CustomEndpoint::Command(line) => line.clone(),
            CustomEndpoint::Url(url) => url.as_str().to_owned(),
        }
    }

    /// The secret-store account and tool group: Swift's upper-case `uuidString`.
    pub fn account(id: Uuid) -> String {
        id.hyphenated().to_string().to_uppercase()
    }

    /// Swift's synthesized `Codable` form, as the Mac app's `connectors.json` holds it.
    fn to_json(&self) -> Value {
        let wrapped = |case: &str, value: Value| json!({ case: { "_0": value } });
        let mut object = Map::new();
        object.insert("id".into(), Value::String(Self::account(self.id)));
        object.insert("name".into(), Value::String(self.name.clone()));
        object.insert(
            "endpoint".into(),
            match &self.endpoint {
                CustomEndpoint::Command(line) => wrapped("command", Value::String(line.clone())),
                CustomEndpoint::Url(url) => wrapped("url", Value::String(url.as_str().to_owned())),
            },
        );
        if let Some(secret) = &self.secret {
            object.insert(
                "secret".into(),
                match secret {
                    CustomSecret::Environment(variable) => wrapped("environment", Value::String(variable.clone())),
                    CustomSecret::Bearer => json!({ "bearer": {} }),
                    CustomSecret::Oauth => json!({ "oauth": {} }),
                },
            );
        }
        Value::Object(object)
    }

    fn from_json(value: &Value) -> Option<Self> {
        let single = |value: &Value| -> Option<(String, Value)> {
            let object = value.as_object()?;
            (object.len() == 1).then(|| object.iter().next().map(|(key, value)| (key.clone(), value.clone())))?
        };
        let payload = |value: &Value| value.get("_0").and_then(Value::as_str).map(str::to_owned);
        let id = Uuid::parse_str(value.get("id")?.as_str()?).ok()?;
        let name = value.get("name")?.as_str()?.to_owned();
        let endpoint = match single(value.get("endpoint")?)? {
            (case, value) if case == "command" => CustomEndpoint::Command(payload(&value)?),
            (case, value) if case == "url" => CustomEndpoint::Url(Url::parse(&payload(&value)?).ok()?),
            _ => return None,
        };
        let secret = match value.get("secret") {
            None | Some(Value::Null) => None,
            Some(secret) => Some(match single(secret)? {
                (case, value) if case == "environment" => CustomSecret::Environment(payload(&value)?),
                (case, _) if case == "bearer" => CustomSecret::Bearer,
                (case, _) if case == "oauth" => CustomSecret::Oauth,
                _ => return None,
            }),
        };
        Some(Self { id, name, endpoint, secret })
    }

    fn row(&self) -> ConnectorRow {
        ConnectorRow {
            id: self.id,
            name: self.name.clone(),
            endpoint: match &self.endpoint {
                CustomEndpoint::Command(line) => Endpoint::Command { line: line.clone() },
                CustomEndpoint::Url(url) => Endpoint::Url { url: url.as_str().to_owned() },
            },
            secret: self.secret.as_ref().map(|secret| match secret {
                CustomSecret::Environment(name) => ConnectorSecret::Environment { name: name.clone() },
                CustomSecret::Bearer => ConnectorSecret::Bearer,
                CustomSecret::Oauth => ConnectorSecret::Oauth,
            }),
            summary: self.summary(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Ready { tool_count: usize },
    Failed(String),
}

impl Status {
    pub fn is_failed(&self) -> bool {
        matches!(self, Self::Failed(_))
    }

    fn row(&self) -> ConnectorStatus {
        match self {
            Self::Connecting => ConnectorStatus::Connecting,
            Self::Ready { tool_count } => ConnectorStatus::Ready { tool_count: *tool_count as i64 },
            Self::Failed(message) => ConnectorStatus::Failed { message: message.clone() },
        }
    }
}

/// How a server's command line starts: through the login shell on Linux, as `/bin/zsh -lc` on the
/// Mac; split into a program and its arguments on Windows, where `PATH` × `PATHEXT` finds `npx.cmd`.
pub fn command_invocation(line: &str) -> (String, Vec<String>) {
    if cfg!(windows) {
        let mut words = split_command_line(line).into_iter();
        let program = words.next().unwrap_or_default();
        return (program, words.collect());
    }
    let shell = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" };
    (shell.into(), vec!["-lc".into(), line.into()])
}

/// Words separated by white space; double quotes group, and backslashes stay as typed (Windows paths).
pub fn split_command_line(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut started = false;
    for character in line.chars() {
        match character {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `Duration.formatted(.units(allowed: [.seconds], width: .wide))`.
fn seconds_text(duration: Duration) -> String {
    let seconds = duration.as_secs_f64().round() as u64;
    if seconds == 1 { "1 second".into() } else { format!("{seconds} seconds") }
}

#[derive(Default)]
struct State {
    connectors: Vec<CustomConnector>,
    status: BTreeMap<Uuid, Status>,
    sign_in_not_saved: BTreeSet<Uuid>,
    current_sessions: BTreeMap<Uuid, Uuid>,
    live: BTreeMap<Uuid, Arc<McpConnector>>,
    challenges: BTreeMap<Uuid, McpAuthChallenge>,
}

impl State {
    fn contains(&self, id: Uuid) -> bool {
        self.connectors.iter().any(|connector| connector.id == id)
    }

    fn slice(&self) -> ConnectorsSlice {
        ConnectorsSlice {
            connectors: self.connectors.iter().map(CustomConnector::row).collect(),
            status: self.status.iter().map(|(id, status)| (*id, status.row())).collect(),
            sign_in_not_saved: self.sign_in_not_saved.iter().copied().collect(),
            integrations: Vec::new(),
        }
    }
}

struct Inner {
    file: Option<PathBuf>,
    files: Arc<dyn FileSystem>,
    host: Arc<PerryToolHost>,
    timeout: Duration,
    keychain: KeychainStore,
    http: Arc<dyn McpHttpPerforming>,
    authorizer: McpAuthorizer,
    state: Mutex<State>,
    published: watch::Sender<ConnectorsSlice>,
}

/// The parts `CustomConnectors` runs on.
pub struct CustomConnectorsParts {
    pub directory: Option<PathBuf>,
    pub files: Arc<dyn FileSystem>,
    pub host: Arc<PerryToolHost>,
    pub timeout: Duration,
    pub keychain: KeychainStore,
    pub http: Arc<dyn McpHttpPerforming>,
    pub user_agent: Arc<dyn McpAuthorizationUserAgent>,
}

#[derive(Clone)]
pub struct CustomConnectors {
    inner: Arc<Inner>,
}

impl CustomConnectors {
    pub fn new(parts: CustomConnectorsParts) -> Self {
        let file = parts.directory.map(|directory| directory.join("connectors.json"));
        let connectors = file
            .as_ref()
            .and_then(|file| parts.files.read(file).ok())
            .and_then(|data| serde_json::from_slice::<Vec<Value>>(&data).ok())
            .and_then(|items| items.iter().map(CustomConnector::from_json).collect::<Option<Vec<_>>>())
            .unwrap_or_default();
        let state = State { connectors, ..State::default() };
        let (published, _) = watch::channel(state.slice());
        let authorizer = McpAuthorizer::new(parts.user_agent, parts.http.clone(), "Perry", None, Arc::new(Date::now));
        Self {
            inner: Arc::new(Inner {
                file,
                files: parts.files,
                host: parts.host,
                timeout: parts.timeout,
                keychain: parts.keychain,
                http: parts.http,
                authorizer,
                state: Mutex::new(state),
                published,
            }),
        }
    }

    pub fn connectors(&self) -> Vec<CustomConnector> {
        self.inner.lock().connectors.clone()
    }

    pub fn status(&self) -> BTreeMap<Uuid, Status> {
        self.inner.lock().status.clone()
    }

    pub fn sign_in_not_saved(&self) -> BTreeSet<Uuid> {
        self.inner.lock().sign_in_not_saved.clone()
    }

    /// The `connectors` slice, sent again after every change.
    pub fn subscribe(&self) -> watch::Receiver<ConnectorsSlice> {
        self.inner.published.subscribe()
    }

    pub fn connect_all(&self) {
        let ids: Vec<Uuid> = self.inner.lock().connectors.iter().map(|connector| connector.id).collect();
        for id in ids {
            self.reconnect(id, false);
        }
    }

    pub async fn add(&self, connector: CustomConnector, secret: Option<&str>) -> Status {
        let inner = &self.inner;
        let name = perry_core::text::trim(&connector.name).to_owned();
        if name.is_empty() {
            return Status::Failed("Give the connector a name.".into());
        }
        if let Some(existing) = inner
            .lock()
            .connectors
            .iter()
            .find(|existing| McpConnector::sanitize(&existing.name) == McpConnector::sanitize(&name))
        {
            return Status::Failed(if existing.name.to_lowercase() == name.to_lowercase() {
                format!("A connector called {name} already exists.")
            } else {
                format!("That name is too close to {}. Pick another.", existing.name)
            });
        }
        if let CustomEndpoint::Url(url) = &connector.endpoint
            && perry_core::network_endpoint_policy::require_safe(url.as_str()).is_err()
        {
            return Status::Failed(format!(
                "Use an https address. Plain http only works for servers on this {}.",
                perry_core::machine::COMPUTER
            ));
        }
        let mut connector = connector;
        connector.name = name;
        let account = CustomConnector::account(connector.id);
        match secret.map(perry_core::text::trim).filter(|value| !value.is_empty()) {
            Some(value) => {
                match &connector.endpoint {
                    CustomEndpoint::Command(_) => {
                        let named = matches!(&connector.secret, Some(CustomSecret::Environment(variable)) if is_variable_name(variable));
                        if !named {
                            return Status::Failed(
                                "Name the variable the server reads its key from, like API_KEY.".into(),
                            );
                        }
                    }
                    CustomEndpoint::Url(_) => connector.secret = Some(CustomSecret::Bearer),
                }
                if inner.keychain.save(value, &account).is_err() {
                    return Status::Failed(format!(
                        "I couldn’t save the key to your {}.",
                        perry_core::machine::CREDENTIAL_STORE
                    ));
                }
            }
            None => connector.secret = None,
        }
        inner.update(|state| state.connectors.push(connector.clone()));
        let mut result = inner.establish(connector.clone(), true).await;
        if matches!(result, Status::Ready { .. }) {
            match inner.save() {
                Ok(()) => return result,
                Err(_) => result = Status::Failed("I couldn’t save the connector.".into()),
            }
        }
        inner.disconnect(connector.id);
        inner.update(|state| {
            state.connectors.retain(|existing| existing.id != connector.id);
            state.status.remove(&connector.id);
        });
        if let Status::Failed(message) = &result
            && inner.keychain.delete_checked(&account).is_err()
        {
            let joiner = if message.ends_with('.') { " " } else { ". " };
            result = Status::Failed(format!(
                "{message}{joiner}I couldn’t clear its key from your {}.",
                perry_core::machine::CREDENTIAL_STORE
            ));
        }
        result
    }

    pub fn reconnect(&self, id: Uuid, signing_in: bool) {
        let inner = &self.inner;
        let connector = {
            let state = inner.lock();
            let idle = !state.live.contains_key(&id) || state.sign_in_not_saved.contains(&id);
            if !idle || state.status.get(&id) == Some(&Status::Connecting) {
                return;
            }
            let Some(connector) = state.connectors.iter().find(|connector| connector.id == id).cloned() else {
                return;
            };
            connector
        };
        inner.disconnect(id);
        inner.update(|state| {
            state.sign_in_not_saved.remove(&id);
            state.status.insert(id, Status::Connecting);
        });
        let inner = inner.clone();
        tokio::spawn(async move {
            inner.establish(connector, signing_in).await;
        });
    }

    /// Removes the connector, its tools and its key. Returns what could not be undone, in Swift's words.
    pub fn remove(&self, id: Uuid) -> Option<String> {
        let inner = &self.inner;
        inner.update(|state| {
            state.connectors.retain(|connector| connector.id != id);
            state.status.remove(&id);
            state.sign_in_not_saved.remove(&id);
        });
        inner.disconnect(id);
        let mut failures: Vec<String> = Vec::new();
        if inner.save().is_err() {
            failures.push("I couldn’t save the change. The connector may come back when Perry restarts.".to_owned());
        }
        if inner.keychain.delete_checked(&CustomConnector::account(id)).is_err() {
            failures.push(if failures.is_empty() {
                format!(
                    "I removed the connector, but couldn’t clear its key from your {}.",
                    perry_core::machine::CREDENTIAL_STORE
                )
            } else {
                format!("Its key is also still in your {}.", perry_core::machine::CREDENTIAL_STORE)
            });
        }
        (!failures.is_empty()).then(|| failures.join(" "))
    }

    pub fn disconnect_all(&self) {
        let inner = &self.inner;
        let ids: Vec<Uuid> = inner.lock().live.keys().copied().collect();
        for id in ids {
            inner.disconnect(id);
        }
        inner.update(|state| {
            state.status.clear();
            state.sign_in_not_saved.clear();
            state.current_sessions.clear();
        });
    }

    pub fn forget_all(&self) {
        self.disconnect_all();
        self.inner.update(|state| state.connectors.clear());
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn update<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let mut state = self.lock();
        let result = change(&mut state);
        self.published.send_replace(state.slice());
        result
    }

    async fn establish(self: &Arc<Self>, connector: CustomConnector, signing_in: bool) -> Status {
        let result = self.connect(&connector).await;
        let challenge = self.update(|state| state.challenges.remove(&connector.id));
        let (Some(challenge), true, CustomEndpoint::Url(url)) = (challenge, signing_in, &connector.endpoint) else {
            return result;
        };
        self.update(|state| state.status.insert(connector.id, Status::Connecting));
        let credential = match self.authorizer.sign_in(url, &challenge).await {
            Ok(credential) => credential,
            Err(error) => return self.fail(connector.id, error.to_string()),
        };
        if !self.lock().contains(connector.id) {
            return Status::Failed("Removed while connecting.".into());
        }
        if self.keychain.save(&encode(&credential), &CustomConnector::account(connector.id)).is_err() {
            return self.fail(
                connector.id,
                format!("I couldn’t save the sign-in to your {}.", perry_core::machine::CREDENTIAL_STORE),
            );
        }
        let updated = self.update(|state| {
            let index = state.connectors.iter().position(|existing| existing.id == connector.id)?;
            state.connectors[index].secret = Some(CustomSecret::Oauth);
            Some(state.connectors[index].clone())
        });
        match updated {
            Some(updated) => self.connect(&updated).await,
            None => Status::Failed("Removed while connecting.".into()),
        }
    }

    fn fail(&self, id: Uuid, message: String) -> Status {
        self.update(|state| {
            if state.contains(id) {
                state.status.insert(id, Status::Failed(message.clone()));
            }
        });
        Status::Failed(message)
    }

    async fn connect(self: &Arc<Self>, connector: &CustomConnector) -> Status {
        self.update(|state| state.status.insert(connector.id, Status::Connecting));
        let started = Instant::now();
        let outcome: Result<Option<usize>, BrainError> = async {
            let client = McpConnector::new(self.transport(connector)?, env!("CARGO_PKG_VERSION"));
            let work = async {
                client.initialize().await?;
                client.make_executors(Some(&connector.name), &BTreeMap::new()).await
            };
            let finished = tokio::select! {
                finished = work => finished,
                _ = tokio::time::sleep(self.timeout) => Err(BrainError::Cancelled),
            };
            let executors = match finished {
                Ok(executors) => executors,
                Err(error) => {
                    client.close().await;
                    return Err(error);
                }
            };
            let count = executors.len();
            let kept = self.update(|state| {
                if !state.contains(connector.id) {
                    return false;
                }
                state.live.insert(connector.id, client.clone());
                true
            });
            if !kept {
                client.close().await;
                return Ok(None);
            }
            self.host.set_executors(executors, &CustomConnector::account(connector.id));
            Ok(Some(count))
        }
        .await;
        let result = match outcome {
            Ok(Some(count)) => Status::Ready { tool_count: count },
            Ok(None) => return Status::Failed("Removed while connecting.".into()),
            Err(error) => {
                let unauthorized = matches!(error, BrainError::McpUnauthorized(_));
                if let BrainError::McpUnauthorized(challenge) = &error
                    && connector.secret != Some(CustomSecret::Bearer)
                {
                    let challenge = challenge.challenge.clone();
                    self.update(|state| state.challenges.insert(connector.id, challenge));
                }
                if started.elapsed() >= self.timeout {
                    Status::Failed(format!("The server didn’t answer within {}.", seconds_text(self.timeout)))
                } else if unauthorized && connector.secret == Some(CustomSecret::Bearer) {
                    Status::Failed("The server didn’t accept your key.".into())
                } else {
                    Status::Failed(error.to_string())
                }
            }
        };
        self.update(|state| {
            if state.contains(connector.id) {
                state.status.insert(connector.id, result.clone());
            }
        });
        result
    }

    fn disconnect(&self, id: Uuid) {
        self.host.set_executors(Vec::new(), &CustomConnector::account(id));
        let client = self.update(|state| {
            state.current_sessions.remove(&id);
            state.live.remove(&id)
        });
        if let Some(client) = client {
            tokio::spawn(async move { client.close().await });
        }
    }

    fn transport(self: &Arc<Self>, connector: &CustomConnector) -> Result<Arc<dyn McpTransport>, BrainError> {
        let id = connector.id;
        let account = CustomConnector::account(id);
        let value = match &connector.secret {
            Some(_) => self.keychain.read_checked(&account).map_err(|error| BrainError::other(error.to_string()))?,
            None => None,
        };
        let weak: Weak<Self> = Arc::downgrade(self);
        let on_exit: Box<dyn FnOnce() + Send> = Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner.server_exited(id);
            }
        });
        let transport: Arc<dyn McpTransport> = match (&connector.endpoint, &connector.secret, value) {
            (CustomEndpoint::Command(line), Some(CustomSecret::Environment(variable)), Some(value)) => {
                let (program, arguments) = command_invocation(line);
                let environment = BTreeMap::from([(variable.clone(), value)]);
                Arc::new(StdioMcpTransport::new(&program, &arguments, Some(&environment), Some(on_exit))?)
            }
            (CustomEndpoint::Command(line), _, _) => {
                let (program, arguments) = command_invocation(line);
                Arc::new(StdioMcpTransport::new(&program, &arguments, None, Some(on_exit))?)
            }
            (CustomEndpoint::Url(url), Some(CustomSecret::Bearer), Some(value)) => Arc::new(HttpMcpTransport::new(
                url.clone(),
                BTreeMap::from([("Authorization".to_owned(), format!("Bearer {value}"))]),
                None,
                self.http.clone(),
            )?),
            (CustomEndpoint::Url(url), Some(CustomSecret::Oauth), Some(value)) => {
                let Ok(credential) = serde_json::from_str::<McpOAuthCredential>(&value) else {
                    return Ok(Arc::new(HttpMcpTransport::new(url.clone(), BTreeMap::new(), None, self.http.clone())?));
                };
                let session_id = Uuid::new_v4();
                self.update(|state| state.current_sessions.insert(id, session_id));
                let keychain = self.keychain.clone();
                let weak = Arc::downgrade(self);
                let session = McpOAuthSession::new(
                    credential,
                    self.http.clone(),
                    Arc::new(Date::now),
                    Arc::new(move |credential| {
                        keychain
                            .save(&encode(credential), &account)
                            .map_err(|error| BrainError::other(error.to_string()))
                    }),
                    Arc::new(move || {
                        if let Some(inner) = weak.upgrade() {
                            inner.update(|state| {
                                if state.current_sessions.get(&id) == Some(&session_id) && state.contains(id) {
                                    state.sign_in_not_saved.insert(id);
                                }
                            });
                        }
                    }),
                );
                Arc::new(HttpMcpTransport::new(
                    url.clone(),
                    BTreeMap::new(),
                    Some(Arc::new(session)),
                    self.http.clone(),
                )?)
            }
            (CustomEndpoint::Url(url), _, _) => {
                Arc::new(HttpMcpTransport::new(url.clone(), BTreeMap::new(), None, self.http.clone())?)
            }
        };
        Ok(transport)
    }

    fn server_exited(&self, id: Uuid) {
        let was_live = self.update(|state| state.live.remove(&id).is_some());
        if !was_live {
            return;
        }
        self.host.set_executors(Vec::new(), &CustomConnector::account(id));
        self.update(|state| state.status.insert(id, Status::Failed("The server stopped.".into())));
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(file) = &self.file else { return Ok(()) };
        let connectors = Value::Array(self.lock().connectors.iter().map(CustomConnector::to_json).collect());
        if let Some(directory) = file.parent() {
            self.files.create_dir_all(directory)?;
        }
        self.files.write_atomic(file, &perry_core::json::encode_value(&connectors, perry_core::json::Format::COMPACT))
    }
}

fn encode(credential: &McpOAuthCredential) -> String {
    String::from_utf8(
        perry_core::json::encode(credential, perry_core::json::Format::COMPACT).expect("a credential encodes"),
    )
    .expect("JSON is UTF-8")
}
