use std::collections::{BTreeMap, HashMap};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use perry_core::TrustTier;
use perry_platform::process::ProcessTree;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;
use url::Url;

use super::authorization::{McpAuthChallenge, McpAuthError, McpUnauthorized};
use super::oauth_session::McpOAuthSession;
use super::server::PROTOCOL_VERSION;
use crate::error::BrainError;
use crate::http::{
    HttpDataLoading, HttpLineStreaming, HttpRequest, HttpResponse, LineStream, ReqwestLineStreaming, SseParser,
};
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{ModelContentPart, ToolCall, ToolSpec};
use crate::providers::base64_decode;
use crate::talk::tool_surface::ToolSurface;
use crate::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};

#[async_trait]
pub trait McpTransport: Send + Sync {
    async fn request(&self, method: &str, params: Option<JsonValue>) -> Result<JsonValue, BrainError>;
    async fn notify(&self, method: &str, params: Option<JsonValue>) -> Result<(), BrainError>;
    async fn close(&self);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpError {
    pub code: i64,
    pub message: String,
}

impl McpError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpTool {
    pub name: String,
    pub description: String,
    pub input_schema: JsonValue,
    pub read_only_hint: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpInfo {
    pub server_name: String,
    pub server_version: String,
    pub protocol_version: String,
}

struct ConnectorState {
    ready: bool,
    server_name: String,
}

/// `MCPConnector`: a client for one MCP server's tools.
pub struct McpConnector {
    transport: Arc<dyn McpTransport>,
    client_name: String,
    client_version: String,
    state: Mutex<ConnectorState>,
}

fn mcp_error(code: i64, message: &str) -> BrainError {
    BrainError::Mcp(McpError::new(code, message))
}

impl McpConnector {
    pub fn new(transport: Arc<dyn McpTransport>, client_version: impl Into<String>) -> Arc<Self> {
        Self::named(transport, "perry", client_version)
    }

    pub fn named(
        transport: Arc<dyn McpTransport>,
        client_name: impl Into<String>,
        client_version: impl Into<String>,
    ) -> Arc<Self> {
        Arc::new(Self {
            transport,
            client_name: client_name.into(),
            client_version: client_version.into(),
            state: Mutex::new(ConnectorState { ready: false, server_name: "mcp".into() }),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ConnectorState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub async fn initialize(&self) -> Result<McpInfo, BrainError> {
        let result = self
            .transport
            .request(
                "initialize",
                Some(JsonValue::object([
                    ("protocolVersion", JsonValue::string(PROTOCOL_VERSION)),
                    ("capabilities", JsonValue::empty_object()),
                    (
                        "clientInfo",
                        JsonValue::object([
                            ("name", JsonValue::string(&self.client_name)),
                            ("version", JsonValue::string(&self.client_version)),
                        ]),
                    ),
                ])),
            )
            .await?;
        self.transport.notify("notifications/initialized", None).await?;
        let server_name = result.at("serverInfo").at("name").str().unwrap_or("mcp").to_owned();
        {
            let mut state = self.lock();
            state.ready = true;
            state.server_name = server_name.clone();
        }
        Ok(McpInfo {
            server_name,
            server_version: result.at("serverInfo").at("version").str().unwrap_or("").to_owned(),
            protocol_version: result.at("protocolVersion").str().unwrap_or(PROTOCOL_VERSION).to_owned(),
        })
    }

    fn require_ready(&self) -> Result<(), BrainError> {
        if self.lock().ready { Ok(()) } else { Err(mcp_error(-32002, "MCP server not initialized")) }
    }

    pub async fn list_tools(&self) -> Result<Vec<McpTool>, BrainError> {
        self.require_ready()?;
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = cursor.as_ref().map(|cursor| JsonValue::object([("cursor", JsonValue::string(cursor))]));
            let result = self.transport.request("tools/list", params).await?;
            for tool in result.at("tools").arr().into_iter().flatten() {
                let Some(name) = tool.at("name").str() else { continue };
                tools.push(McpTool {
                    name: name.to_owned(),
                    description: tool.at("description").str().unwrap_or("").to_owned(),
                    input_schema: tool
                        .get("inputSchema")
                        .cloned()
                        .unwrap_or_else(|| JsonValue::object([("type", JsonValue::string("object"))])),
                    read_only_hint: tool.at("annotations").at("readOnlyHint").flag(),
                });
            }
            cursor = result.at("nextCursor").str().map(str::to_owned);
            if cursor.is_none() {
                return Ok(tools);
            }
        }
    }

    pub async fn call_tool(
        &self,
        name: &str,
        arguments: JsonValue,
    ) -> Result<(Vec<ModelContentPart>, bool), BrainError> {
        self.require_ready()?;
        let result = self
            .transport
            .request(
                "tools/call",
                Some(JsonValue::object([("name", JsonValue::string(name)), ("arguments", arguments)])),
            )
            .await?;
        let mut content = Vec::new();
        for part in result.at("content").arr().into_iter().flatten() {
            match part.at("type").str() {
                Some("image") => {
                    if let Some(data) = part.at("data").str().and_then(base64_decode) {
                        content.push(ModelContentPart::image(data, part.at("mimeType").str().unwrap_or("image/png")));
                    }
                }
                _ => {
                    if let Some(text) = part.at("text").str() {
                        content.push(ModelContentPart::text(text));
                    }
                }
            }
        }
        Ok((content, result.at("isError").flag().unwrap_or(false)))
    }

    pub async fn make_executors(
        self: &Arc<Self>,
        prefix: Option<&str>,
        tier_overrides: &BTreeMap<String, TrustTier>,
    ) -> Result<Vec<Arc<dyn ToolExecutor>>, BrainError> {
        self.require_ready()?;
        let name = prefix.map(str::to_owned).unwrap_or_else(|| self.lock().server_name.clone());
        let tools = self.list_tools().await?;
        Ok(tools
            .into_iter()
            .map(|tool| {
                let tier = tier_overrides.get(&tool.name).copied().unwrap_or(if tool.read_only_hint == Some(true) {
                    TrustTier::Green
                } else {
                    TrustTier::Orange
                });
                let spec = ToolSpec::new(
                    format!("mcp.{}.{}", Self::sanitize(&name), tool.name),
                    if tool.description.is_empty() { tool.name.clone() } else { tool.description.clone() },
                    tool.input_schema.clone(),
                )
                .tier(tier)
                .surfaces(&[ToolSurface::Agent])
                .read_only(tool.read_only_hint.unwrap_or(false));
                Arc::new(McpToolExecutor { spec, tool_name: tool.name, connector: self.clone() })
                    as Arc<dyn ToolExecutor>
            })
            .collect())
    }

    pub async fn close(&self) {
        self.transport.close().await;
    }

    pub fn sanitize(raw: &str) -> String {
        let cleaned: String =
            raw.to_lowercase().chars().map(|c| if c.is_alphabetic() || c.is_numeric() { c } else { '-' }).collect();
        let collapsed = cleaned.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
        if collapsed.is_empty() { "mcp".into() } else { collapsed }
    }
}

struct McpToolExecutor {
    spec: ToolSpec,
    tool_name: String,
    connector: Arc<McpConnector>,
}

#[async_trait]
impl ToolExecutor for McpToolExecutor {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        let (content, is_error) = self.connector.call_tool(&self.tool_name, call.arguments.clone()).await?;
        Ok(ToolResult::new(
            call.id,
            if content.is_empty() { vec![ModelContentPart::text("ok")] } else { content },
            is_error,
        ))
    }
}

/// `MCPHTTPPerforming`: whole bodies and line streams over HTTP.
#[async_trait]
pub trait McpHttpPerforming: Send + Sync {
    async fn data(&self, request: HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError>;
    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError>;
}

#[async_trait]
impl McpHttpPerforming for ReqwestLineStreaming {
    async fn data(&self, request: HttpRequest) -> Result<(HttpResponse, Vec<u8>), BrainError> {
        HttpDataLoading::data(self, request).await
    }

    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError> {
        HttpLineStreaming::lines(self, request).await
    }
}

struct HttpState {
    session_id: Option<String>,
    next_id: i64,
    closed: bool,
}

/// `HTTPMCPTransport`: MCP's streamable HTTP transport.
pub struct HttpMcpTransport {
    endpoint: Url,
    performer: Arc<dyn McpHttpPerforming>,
    headers: BTreeMap<String, String>,
    auth: Option<Arc<McpOAuthSession>>,
    state: Mutex<HttpState>,
}

impl HttpMcpTransport {
    pub fn new(
        endpoint: Url,
        headers: BTreeMap<String, String>,
        auth: Option<Arc<McpOAuthSession>>,
        performer: Arc<dyn McpHttpPerforming>,
    ) -> Result<Self, BrainError> {
        perry_core::network_endpoint_policy::require_safe(endpoint.as_str())?;
        Ok(Self {
            endpoint,
            performer,
            headers,
            auth,
            state: Mutex::new(HttpState { session_id: None, next_id: 0, closed: false }),
        })
    }

    pub fn with_defaults(endpoint: Url) -> Result<Self, BrainError> {
        Self::new(endpoint, BTreeMap::new(), None, Arc::new(ReqwestLineStreaming::shared()))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HttpState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn base_request(&self, token: Option<&str>) -> HttpRequest {
        let mut request = HttpRequest::new(self.endpoint.clone());
        request.set_header("Accept", "application/json, text/event-stream");
        request.set_header("Content-Type", "application/json");
        request.set_header("MCP-Protocol-Version", PROTOCOL_VERSION);
        if let Some(session) = self.lock().session_id.clone() {
            request.set_header("Mcp-Session-Id", session);
        }
        for (key, value) in &self.headers {
            request.set_header(key, value.clone());
        }
        if let Some(token) = token {
            request.set_header("Authorization", format!("Bearer {token}"));
        }
        request.timeout = Duration::from_secs(120);
        request
    }

    async fn post(&self, message: &JsonValue, may_refresh: bool) -> Result<JsonValue, BrainError> {
        let token = match &self.auth {
            Some(auth) => match auth.access_token().await {
                Ok(token) => Some(token),
                Err(BrainError::McpAuth(McpAuthError::SignInRequired)) => {
                    return Err(McpUnauthorized::new(McpAuthChallenge::default()).into());
                }
                Err(error) => return Err(error),
            },
            None => None,
        };
        let mut request = self.base_request(token.as_deref());
        request.method = "POST".into();
        request.body = Some(message.data());
        let wants_id = message.at("id").num().map(|id| id as i64);

        let (response, mut lines) = self.performer.lines(request).await?;
        if let Some(session) = response.header("Mcp-Session-Id").filter(|session| !session.is_empty()) {
            self.lock().session_id = Some(session.to_owned());
        }
        if response.status == 401 {
            let challenge = McpAuthChallenge::parse(response.header("WWW-Authenticate"));
            let (Some(auth), Some(token), true) = (&self.auth, &token, may_refresh) else {
                return Err(McpUnauthorized::new(challenge).into());
            };
            match auth.refreshed(token).await {
                Ok(_) => {}
                Err(BrainError::McpAuth(McpAuthError::SignInRequired)) => {
                    return Err(McpUnauthorized::new(challenge).into());
                }
                Err(error) => return Err(error),
            }
            return Box::pin(self.post(message, false)).await;
        }
        if !(200..300).contains(&response.status) {
            return Err(mcp_error(-32000, &format!("MCP HTTP {}", response.status)));
        }
        let is_sse =
            response.header("Content-Type").is_some_and(|value| value.to_lowercase().contains("text/event-stream"));
        let mut parser = SseParser::new();
        let mut json_body = String::new();
        while let Some(line) = lines.next().await {
            let line = line?;
            if is_sse {
                let Some(event) = parser.feed(&line) else { continue };
                let Ok(parsed) = JsonValue::parse(event.data.as_bytes()) else { continue };
                if wants_id.is_none() || parsed.at("id").num().map(|id| id as i64) == wants_id {
                    return Ok(parsed);
                }
            } else {
                json_body += &line;
            }
        }
        if !is_sse {
            if json_body.is_empty() {
                return Ok(JsonValue::empty_object());
            }
            return JsonValue::parse(json_body.as_bytes())
                .map_err(|_| mcp_error(-32000, "malformed MCP response body"));
        }
        if let Some(event) = parser.finish()
            && let Ok(parsed) = JsonValue::parse(event.data.as_bytes())
            && parsed.at("id").num().map(|id| id as i64) == wants_id
        {
            return Ok(parsed);
        }
        Err(mcp_error(-32000, "MCP stream ended without a matching response"))
    }
}

fn rpc_error(error: &JsonValue) -> BrainError {
    mcp_error(
        error.at("code").num().map(|code| code as i64).unwrap_or(-32603),
        error.at("message").str().unwrap_or("MCP error"),
    )
}

#[async_trait]
impl McpTransport for HttpMcpTransport {
    async fn request(&self, method: &str, params: Option<JsonValue>) -> Result<JsonValue, BrainError> {
        let id = {
            let mut state = self.lock();
            if state.closed {
                return Err(mcp_error(-32000, "transport closed"));
            }
            state.next_id += 1;
            state.next_id
        };
        let mut fields = BTreeMap::from([
            ("jsonrpc".to_owned(), JsonValue::string("2.0")),
            ("id".to_owned(), JsonValue::Number(id as f64)),
            ("method".to_owned(), JsonValue::string(method)),
        ]);
        if let Some(params) = params {
            fields.insert("params".into(), params);
        }
        let response = self.post(&JsonValue::Object(fields), true).await?;
        if response.at("id").num().map(|value| value as i64) != Some(id) {
            return Err(mcp_error(-32000, "MCP response id mismatch"));
        }
        if let Some(error) = response.get("error") {
            return Err(rpc_error(error));
        }
        Ok(response.get("result").cloned().unwrap_or_else(JsonValue::empty_object))
    }

    async fn notify(&self, method: &str, params: Option<JsonValue>) -> Result<(), BrainError> {
        if self.lock().closed {
            return Ok(());
        }
        let mut fields = BTreeMap::from([
            ("jsonrpc".to_owned(), JsonValue::string("2.0")),
            ("method".to_owned(), JsonValue::string(method)),
        ]);
        if let Some(params) = params {
            fields.insert("params".into(), params);
        }
        let _ = self.post(&JsonValue::Object(fields), true).await;
        Ok(())
    }

    async fn close(&self) {
        let had_session = {
            let mut state = self.lock();
            state.closed = true;
            state.session_id.is_some()
        };
        if !had_session {
            return;
        }
        let token = self.auth.as_ref().map(|auth| auth.current_access_token());
        let mut request = self.base_request(token.as_deref());
        request.method = "DELETE".into();
        let _ = self.performer.data(request).await;
        self.lock().session_id = None;
    }
}

type Pending = HashMap<i64, oneshot::Sender<Result<JsonValue, BrainError>>>;

struct StdioState {
    pending: Pending,
    next_id: i64,
    finished: bool,
}

struct StdioShared {
    state: Mutex<StdioState>,
}

impl StdioShared {
    fn lock(&self) -> std::sync::MutexGuard<'_, StdioState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn fail_all(&self) {
        let stranded: Vec<_> = self.lock().pending.drain().map(|(_, sender)| sender).collect();
        for sender in stranded {
            let _ = sender.send(Err(mcp_error(-32000, "MCP server exited")));
        }
    }
}

/// `StdioMCPTransport`: an MCP server child speaking newline-delimited JSON-RPC.
pub struct StdioMcpTransport {
    shared: Arc<StdioShared>,
    stdin: tokio::sync::Mutex<Option<tokio::process::ChildStdin>>,
    tree: ProcessTree,
    reader: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl StdioMcpTransport {
    /// The program to start for `command`. On Windows a bare name is searched on `PATH` with each
    /// `PATHEXT` extension, since process creation alone finds only `.exe` files and `npx` is `npx.cmd`.
    pub fn program(command: &str, environment: Option<&BTreeMap<String, String>>) -> std::path::PathBuf {
        if !cfg!(windows) || command.contains(['/', '\\']) || std::path::Path::new(command).extension().is_some() {
            return command.into();
        }
        let variable = |name: &str| {
            environment
                .and_then(|environment| {
                    environment.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.clone())
                })
                .or_else(|| std::env::var(name).ok())
                .unwrap_or_default()
        };
        let extensions = variable("PATHEXT");
        let extensions: Vec<&str> =
            if extensions.is_empty() { vec![".COM", ".EXE", ".BAT", ".CMD"] } else { extensions.split(';').collect() };
        for directory in std::env::split_paths(&variable("PATH")) {
            for extension in &extensions {
                let candidate = directory.join(format!("{command}{}", extension.to_ascii_lowercase()));
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
        command.into()
    }

    /// Starts `command`. A bare name is looked up on `PATH`, as `/usr/bin/env` does on the Mac.
    pub fn new(
        command: &str,
        arguments: &[String],
        environment: Option<&BTreeMap<String, String>>,
        on_exit: Option<Box<dyn FnOnce() + Send>>,
    ) -> Result<Self, BrainError> {
        let mut process = tokio::process::Command::new(Self::program(command, environment));
        process.args(arguments);
        if let Some(environment) = environment {
            process.envs(environment);
        }
        process.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(false);
        let (mut child, tree) = ProcessTree::spawn(&mut process)?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout is piped");
        let shared = Arc::new(StdioShared {
            state: Mutex::new(StdioState { pending: HashMap::new(), next_id: 0, finished: false }),
        });
        let reader_shared = shared.clone();
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).split(b'\n');
            while let Ok(Some(line)) = lines.next_segment().await {
                let Ok(message) = JsonValue::parse(&line) else { continue };
                let Some(id) = message.at("id").num().map(|id| id as i64) else { continue };
                let sender = reader_shared.lock().pending.remove(&id);
                let outcome = match message.get("error") {
                    Some(error) => Err(rpc_error(error)),
                    None => Ok(message.get("result").cloned().unwrap_or_else(JsonValue::empty_object)),
                };
                if let Some(sender) = sender {
                    let _ = sender.send(outcome);
                }
            }
            reader_shared.fail_all();
            let _ = child.wait().await;
            reader_shared.lock().finished = true;
            reader_shared.fail_all();
            if let Some(on_exit) = on_exit {
                on_exit();
            }
        });
        Ok(Self { shared, stdin: tokio::sync::Mutex::new(stdin), tree, reader: Mutex::new(Some(reader)) })
    }

    async fn write(&self, message: &JsonValue) -> Result<(), BrainError> {
        let mut data = message.data();
        data.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        let Some(pipe) = stdin.as_mut() else { return Err(BrainError::other("The file couldn’t be saved.")) };
        pipe.write_all(&data).await?;
        pipe.flush().await?;
        Ok(())
    }

    fn terminate(&self) {
        if self.tree.is_running() {
            let _ = self.tree.terminate();
        }
    }
}

impl Drop for StdioMcpTransport {
    fn drop(&mut self) {
        if !self.shared.lock().finished {
            self.terminate();
        }
        drop(self.reader.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take());
    }
}

#[async_trait]
impl McpTransport for StdioMcpTransport {
    async fn request(&self, method: &str, params: Option<JsonValue>) -> Result<JsonValue, BrainError> {
        let id = {
            let mut state = self.shared.lock();
            state.next_id += 1;
            state.next_id
        };
        let mut fields = BTreeMap::from([
            ("jsonrpc".to_owned(), JsonValue::string("2.0")),
            ("id".to_owned(), JsonValue::Number(id as f64)),
            ("method".to_owned(), JsonValue::string(method)),
        ]);
        if let Some(params) = params {
            fields.insert("params".into(), params);
        }
        let (sender, receiver) = oneshot::channel();
        {
            let mut state = self.shared.lock();
            if state.finished {
                return Err(mcp_error(-32000, "MCP server exited"));
            }
            state.pending.insert(id, sender);
        }
        if let Err(error) = self.write(&JsonValue::Object(fields)).await {
            self.shared.lock().pending.remove(&id);
            return Err(error);
        }
        receiver.await.unwrap_or_else(|_| Err(mcp_error(-32000, "MCP server exited")))
    }

    async fn notify(&self, method: &str, params: Option<JsonValue>) -> Result<(), BrainError> {
        let mut fields = BTreeMap::from([
            ("jsonrpc".to_owned(), JsonValue::string("2.0")),
            ("method".to_owned(), JsonValue::string(method)),
        ]);
        if let Some(params) = params {
            fields.insert("params".into(), params);
        }
        self.write(&JsonValue::Object(fields)).await
    }

    async fn close(&self) {
        let was_finished = std::mem::replace(&mut self.shared.lock().finished, true);
        if !was_finished {
            self.terminate();
        }
        self.shared.fail_all();
    }
}
