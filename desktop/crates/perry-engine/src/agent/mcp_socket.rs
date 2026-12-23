//! `PerryMCPSocket`: Perry's tools over a local socket (a named pipe on Windows), for the
//! `perry-mcp` helper and for scoped agent turns. `MCPScopeRelay` and `MCPSocketLifecycle`
//! start, pause and stop it with the app.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use async_trait::async_trait;
use perry_brain::cancel::{self, CancelToken};
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::mcp::scope::{McpScope, McpScopeHost};
use perry_brain::mcp::server::{McpBridge, McpServer, socket_auth};
use perry_brain::model_types::{ToolCall, ToolSpec};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::{ApprovalHandler, PerryToolHost, ToolContext, ToolResult};
use perry_platform::local_socket::{LocalConnection, LocalSocket};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::agent::approval::Approver;
use crate::agent::observations::AgentObservationStore;
use crate::agent::worker_lease::{ForegroundWorkerLease, ScreenWorkers};
use crate::browser::lane::BrowserLane;

const LINE_LIMIT: usize = 1_048_576;
const BUFFERED_LINES: usize = 32;

/// `AppMCPBridge`: one MCP client's view of the host, as one agent run.
pub struct AppMcpBridge {
    pub run_id: Uuid,
    pub host: Arc<PerryToolHost>,
    pub approve: Option<ApprovalHandler>,
}

#[async_trait]
impl McpBridge for AppMcpBridge {
    async fn tools(&self) -> Result<Vec<ToolSpec>, BrainError> {
        Ok(self.host.specs(ToolSurface::Agent))
    }

    async fn call(&self, name: &str, arguments: JsonValue) -> Result<ToolResult, BrainError> {
        let mut context = ToolContext::new(ToolSurface::Agent);
        context.run_id = self.run_id;
        context.approve = self.approve.clone();
        Ok(self.host.handle(ToolCall::new(Uuid::new_v4().to_string().to_uppercase(), name, arguments), context).await)
    }
}

/// What a [`PerryMcpSocket`] serves and where.
pub struct McpSocketParts {
    pub host: Arc<PerryToolHost>,
    pub directory: PathBuf,
    pub socket: Arc<dyn LocalSocket>,
    pub workers: Arc<dyn ScreenWorkers>,
    pub lease: Arc<ForegroundWorkerLease>,
    pub observations: Arc<AgentObservationStore>,
    pub browser: Arc<BrowserLane>,
    pub approver: Approver,
    pub version: String,
}

#[derive(Default)]
struct State {
    admission: Option<CancelToken>,
    stopping: bool,
    clients: HashMap<Uuid, CancelToken>,
    scopes: HashMap<String, Arc<dyn McpBridge>>,
    scope_clients: HashMap<String, Vec<Uuid>>,
    tasks: Vec<JoinHandle<()>>,
}

struct Inner {
    parts: McpSocketParts,
    consent: Arc<ToolConsentStore>,
    endpoint: String,
    state: Mutex<State>,
}

/// `PerryMCPSocket`. Clones share one socket.
#[derive(Clone)]
pub struct PerryMcpSocket {
    inner: Arc<Inner>,
}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn admitting(state: &State) -> bool {
        state.admission.is_some() && !state.stopping
    }

    fn scope_bridge(&self, token: &str) -> Option<Arc<dyn McpBridge>> {
        let state = self.lock();
        state
            .scopes
            .iter()
            .find(|(key, _)| socket_auth::constant_time_equal(key, token))
            .map(|(_, bridge)| bridge.clone())
    }

    fn attach(&self, client: Uuid, token: &str) -> bool {
        let mut state = self.lock();
        let Some(key) = state.scopes.keys().find(|key| socket_auth::constant_time_equal(key, token)).cloned() else {
            return false;
        };
        state.scope_clients.entry(key).or_default().push(client);
        true
    }

    fn detach(&self, client: Uuid) {
        for clients in self.lock().scope_clients.values_mut() {
            clients.retain(|id| *id != client);
        }
    }
}

impl PerryMcpSocket {
    pub fn new(parts: McpSocketParts) -> std::io::Result<Self> {
        let endpoint = socket_auth::endpoint(&parts.directory)?;
        let consent = Arc::new(ToolConsentStore::new(Some(parts.directory.clone())));
        Ok(Self { inner: Arc::new(Inner { parts, consent, endpoint, state: Mutex::new(State::default()) }) })
    }

    /// The socket path, or the pipe name on Windows, that clients connect to.
    pub fn endpoint(&self) -> &str {
        &self.inner.endpoint
    }

    /// Mints a fresh token for `perry-mcp`, then listens. Must run inside a Tokio runtime.
    pub fn start(&self) -> Result<(), BrainError> {
        let inner = &self.inner;
        let mut state = inner.lock();
        if state.admission.is_some() || state.stopping {
            return Err(BrainError::other("Perry’s tool connection is already running."));
        }
        std::fs::create_dir_all(&inner.parts.directory)?;
        socket_auth::mint_token(&inner.parts.directory)?;
        let mut connections =
            inner.parts.socket.listen(&inner.endpoint).map_err(|error| BrainError::other(error.to_string()))?;
        let admission = CancelToken::new();
        state.admission = Some(admission.clone());
        let weak = Arc::downgrade(inner);
        state.tasks.push(tokio::spawn(async move {
            loop {
                let connection = tokio::select! {
                    () = admission.cancelled() => return,
                    connection = connections.recv() => connection,
                };
                let (Some(connection), Some(inner)) = (connection, weak.upgrade()) else { return };
                Self::accept(&inner, connection);
            }
        }));
        Ok(())
    }

    fn accept(inner: &Arc<Inner>, connection: Box<dyn LocalConnection>) {
        let id = Uuid::new_v4();
        let token = CancelToken::new();
        let mut state = inner.lock();
        if !Inner::admitting(&state) {
            return;
        }
        state.clients.insert(id, token.clone());
        let weak = Arc::downgrade(inner);
        state.tasks.push(tokio::spawn(async move {
            Self::serve(weak.clone(), connection, id, token).await;
            if let Some(inner) = weak.upgrade() {
                inner.lock().clients.remove(&id);
            }
        }));
    }

    async fn serve(inner: Weak<Inner>, connection: Box<dyn LocalConnection>, id: Uuid, token: CancelToken) {
        let (read, write) = tokio::io::split(connection);
        let (lines, incoming) = mpsc::channel::<String>(BUFFERED_LINES);
        let processing = {
            let inner = inner.clone();
            let token = token.clone();
            async move {
                let Some(strong) = inner.upgrade() else {
                    token.cancel();
                    return;
                };
                Self::process(strong.clone(), incoming, write, id, &token).await;
                token.cancel();
                strong.parts.observations.remove(id);
                strong.parts.browser.release(id).await;
            }
        };
        let processing = tokio::spawn(processing);
        tokio::select! {
            () = token.cancelled() => {}
            () = Self::read_lines(read, lines) => {}
        }
        token.cancel();
        let _ = processing.await;
    }

    async fn read_lines(mut read: ReadHalf<Box<dyn LocalConnection>>, lines: mpsc::Sender<String>) {
        let mut pending: Vec<u8> = Vec::new();
        let mut buffer = [0u8; 8192];
        loop {
            let count = match read.read(&mut buffer).await {
                Ok(0) | Err(_) => return,
                Ok(count) => count,
            };
            pending.extend_from_slice(&buffer[..count]);
            while let Some(newline) = pending.iter().position(|byte| *byte == b'\n') {
                if newline > LINE_LIMIT {
                    return;
                }
                let Ok(line) = String::from_utf8(pending[..newline].to_vec()) else { return };
                pending.drain(..=newline);
                if lines.try_send(line).is_err() {
                    return;
                }
            }
            if pending.len() > LINE_LIMIT {
                return;
            }
        }
    }

    /// Runs to the end instead of being dropped on cancellation, so the worker lent to the
    /// connection is always released: only the waits for a line and the handling of one are
    /// abandoned when `token` fires.
    async fn process(
        inner: Arc<Inner>,
        mut incoming: mpsc::Receiver<String>,
        mut write: WriteHalf<Box<dyn LocalConnection>>,
        id: Uuid,
        token: &CancelToken,
    ) {
        let Some(hello) = Self::next_line(&mut incoming, token).await else { return };
        let Some(auth) = JsonValue::parse(hello.as_bytes())
            .ok()
            .and_then(|value| value.get("token").and_then(JsonValue::as_str).map(str::to_owned))
        else {
            return;
        };
        if let Some(scoped) = inner.scope_bridge(&auth)
            && inner.attach(id, &auth)
        {
            let server = McpServer::new(scoped, inner.parts.version.clone());
            while let Some(line) = Self::next_line(&mut incoming, token).await {
                if inner.scope_bridge(&auth).is_none() {
                    break;
                }
                if !Self::serve_line(&server, &line, &mut write, token).await {
                    break;
                }
            }
            inner.detach(id);
            return;
        }
        if !socket_auth::authorize(&auth, &inner.parts.directory) {
            return;
        }
        let approve = inner.parts.approver.handler(None, inner.consent.clone(), false);
        let bridge = AppMcpBridge { run_id: id, host: inner.parts.host.clone(), approve: Some(approve) };
        let server = McpServer::new(Arc::new(bridge), inner.parts.version.clone());
        let parts = &inner.parts;
        let _ = parts
            .lease
            .with_run(id, parts.workers.as_ref(), || async {
                while let Some(line) = Self::next_line(&mut incoming, token).await {
                    if !Self::serve_line(&server, &line, &mut write, token).await {
                        break;
                    }
                }
                Ok(())
            })
            .await;
    }

    async fn next_line(incoming: &mut mpsc::Receiver<String>, token: &CancelToken) -> Option<String> {
        tokio::select! {
            biased;
            () = token.cancelled() => None,
            line = incoming.recv() => line,
        }
    }

    /// Handles one request under `token`'s scope and writes its reply; `false` once the
    /// connection is cancelled or can't be written to.
    async fn serve_line(
        server: &McpServer,
        line: &str,
        write: &mut WriteHalf<Box<dyn LocalConnection>>,
        token: &CancelToken,
    ) -> bool {
        let handled = token.scope(async {
            let Some(response) = server.handle(line).await else { return true };
            Self::write(write, &response).await.is_ok()
        });
        tokio::select! {
            biased;
            () = token.cancelled() => false,
            ok = handled => ok,
        }
    }

    async fn write(write: &mut WriteHalf<Box<dyn LocalConnection>>, line: &str) -> std::io::Result<()> {
        write.write_all(format!("{line}\n").as_bytes()).await?;
        write.flush().await
    }

    /// Lets one agent turn reach `bridge` through this socket with its own token,
    /// until the returned scope closes.
    pub fn open_scope(&self, bridge: Arc<dyn McpBridge>) -> Result<McpScope, BrainError> {
        let bytes: [u8; 32] = rand::random();
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        {
            let mut state = self.inner.lock();
            if !Inner::admitting(&state) {
                return Err(BrainError::other("Perry’s tool connection isn’t running."));
            }
            state.scopes.insert(token.clone(), bridge);
        }
        let weak = Arc::downgrade(&self.inner);
        let key = token.clone();
        Ok(McpScope::new(self.inner.endpoint.clone(), token, move || {
            let Some(inner) = weak.upgrade() else { return };
            let mut state = inner.lock();
            state.scopes.remove(&key);
            for client in state.scope_clients.remove(&key).unwrap_or_default() {
                if let Some(token) = state.clients.get(&client) {
                    token.cancel();
                }
            }
        }))
    }

    /// Stops accepting connections and ends every open one, without waiting.
    pub fn close_admission(&self) {
        let mut state = self.inner.lock();
        state.stopping = true;
        if let Some(admission) = state.admission.take() {
            admission.cancel();
        }
        for client in state.clients.values() {
            client.cancel();
        }
    }

    /// Closes admission, waits for every connection to finish, then allows [`start`](Self::start) again.
    pub async fn stop(&self) {
        self.close_admission();
        loop {
            let tasks = std::mem::take(&mut self.inner.lock().tasks);
            if tasks.is_empty() {
                break;
            }
            for task in tasks {
                let _ = task.await;
            }
        }
        self.inner.lock().stopping = false;
    }
}

impl McpScopeHost for PerryMcpSocket {
    fn open_scope(&self, bridge: Arc<dyn McpBridge>) -> Result<McpScope, BrainError> {
        PerryMcpSocket::open_scope(self, bridge)
    }
}

/// `MCPScopeRelay`: hands scopes to whichever socket is running now.
#[derive(Default)]
pub struct McpScopeRelay {
    current: Mutex<Option<PerryMcpSocket>>,
}

impl McpScopeRelay {
    pub fn set(&self, socket: Option<PerryMcpSocket>) {
        *self.current.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = socket;
    }
}

impl McpScopeHost for McpScopeRelay {
    fn open_scope(&self, bridge: Arc<dyn McpBridge>) -> Result<McpScope, BrainError> {
        let socket = self.current.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        socket.ok_or_else(|| BrainError::other("Perry’s tool connection isn’t running."))?.open_scope(bridge)
    }
}

pub type MakeSocket = Box<dyn Fn(PathBuf) -> std::io::Result<PerryMcpSocket>>;

/// `MCPSocketLifecycle`: starts the socket a second after launch and pauses it with the app. Main actor only.
pub struct McpSocketLifecycle {
    make_socket: MakeSocket,
    may_start: Box<dyn Fn() -> bool>,
    report_failure: Box<dyn Fn(String)>,
    scopes: Arc<McpScopeRelay>,
    socket: std::cell::RefCell<Option<PerryMcpSocket>>,
    startup: std::cell::RefCell<Option<Startup>>,
    startups: std::cell::Cell<u64>,
}

struct Startup {
    generation: u64,
    token: CancelToken,
    done: futures::future::Shared<futures::future::LocalBoxFuture<'static, ()>>,
}

impl McpSocketLifecycle {
    pub fn new(
        make_socket: MakeSocket,
        may_start: impl Fn() -> bool + 'static,
        report_failure: impl Fn(String) + 'static,
        scopes: Arc<McpScopeRelay>,
    ) -> std::rc::Rc<Self> {
        std::rc::Rc::new(Self {
            make_socket,
            may_start: Box::new(may_start),
            report_failure: Box::new(report_failure),
            scopes,
            socket: std::cell::RefCell::new(None),
            startup: std::cell::RefCell::new(None),
            startups: std::cell::Cell::new(0),
        })
    }

    pub fn scopes(&self) -> Arc<McpScopeRelay> {
        self.scopes.clone()
    }

    fn begin(
        self: &std::rc::Rc<Self>,
        body: impl FnOnce(std::rc::Weak<Self>, CancelToken, u64) -> futures::future::LocalBoxFuture<'static, ()>,
    ) {
        use futures::FutureExt as _;
        let generation = self.startups.get() + 1;
        self.startups.set(generation);
        let token = CancelToken::new();
        let done = body(std::rc::Rc::downgrade(self), token.clone(), generation).shared();
        *self.startup.borrow_mut() = Some(Startup { generation, token, done: done.clone() });
        tokio::task::spawn_local(done);
    }

    fn finish_startup(&self, generation: u64) {
        let mut startup = self.startup.borrow_mut();
        if startup.as_ref().is_some_and(|current| current.generation == generation) {
            *startup = None;
        }
    }

    pub fn start_after_launch(self: &std::rc::Rc<Self>, directory: PathBuf) {
        self.begin(|this, token, generation| {
            Box::pin(async move {
                let slept = token.scope(cancel::sleep(Duration::from_secs(1))).await;
                let Some(this) = this.upgrade() else { return };
                if slept.is_err() || token.is_cancelled() || !(this.may_start)() {
                    return;
                }
                let started =
                    (this.make_socket)(directory).map_err(|error| BrainError::io(&error)).and_then(|socket| {
                        socket.start()?;
                        Ok(socket)
                    });
                this.finish_startup(generation);
                match started {
                    Ok(socket) => {
                        this.scopes.set(Some(socket.clone()));
                        *this.socket.borrow_mut() = Some(socket);
                    }
                    Err(error) => (this.report_failure)(format!("Perry could not start its tool connection: {error}")),
                }
            })
        });
    }

    pub fn suspend(&self) {
        if let Some(startup) = self.startup.borrow().as_ref() {
            startup.token.cancel();
        }
        if let Some(socket) = self.socket.borrow().as_ref() {
            socket.close_admission();
        }
    }

    pub fn resume(self: &std::rc::Rc<Self>) {
        let Some(socket) = self.socket.borrow().clone() else { return };
        let previous = self.startup.borrow().as_ref().map(|startup| startup.done.clone());
        self.begin(|this, token, generation| {
            Box::pin(async move {
                if let Some(previous) = previous {
                    previous.await;
                }
                socket.stop().await;
                let Some(this) = this.upgrade() else { return };
                if token.is_cancelled() || !(this.may_start)() {
                    return;
                }
                this.finish_startup(generation);
                if let Err(error) = socket.start() {
                    (this.report_failure)(format!("Perry could not restart its tool connection: {error}"));
                }
            })
        });
    }

    pub async fn stop(&self) {
        let startup = self.startup.borrow().as_ref().map(|startup| startup.done.clone());
        if let Some(startup) = startup {
            startup.await;
        }
        let socket = self.socket.borrow().clone();
        if let Some(socket) = socket {
            socket.stop().await;
        }
    }

    pub async fn discard(&self) {
        self.stop().await;
        *self.startup.borrow_mut() = None;
        *self.socket.borrow_mut() = None;
        self.scopes.set(None);
    }
}
