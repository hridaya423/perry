use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::StreamExt;
use perry_platform::process::ProcessTree;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::agent_turn::{AgentTurnBridge, AgentTurnPrompt, AgentTurnStop};
use super::base64;
use super::claude_code::ScopeGuard;
use crate::cancel;
use crate::codex::json_rpc::{JsonRpcConnection, JsonRpcEvent, JsonRpcIncomingRequest};
use crate::error::BrainError;
use crate::fs_util::{RemoveOnDrop, create_private_dir};
use crate::http::{EventSink, event_stream};
use crate::json_value::{JsonLookup, JsonValue};
use crate::mcp::scope::{McpScope, McpScopeHost};
use crate::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError,
    ModelProviderErrorKind, ModelRequest, ModelStopReason, ProviderId, ToolExecutionHandler,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpAgent {
    pub id: String,
    pub name: String,
    pub command: String,
    pub arguments: Vec<String>,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
}

impl AcpAgent {
    pub fn new(name: impl Into<String>, command: impl Into<String>, arguments: Vec<String>) -> Self {
        Self {
            id: perry_core::uuid_string(Uuid::new_v4()),
            name: name.into(),
            command: command.into(),
            arguments,
            environment: BTreeMap::new(),
        }
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    pub fn environment(mut self, environment: BTreeMap<String, String>) -> Self {
        self.environment = environment;
        self
    }

    pub fn known() -> Vec<AcpAgent> {
        [
            ("cursor", "Cursor", "cursor-agent", "acp"),
            ("gemini", "Gemini CLI", "gemini", "--experimental-acp"),
            ("opencode", "OpenCode", "opencode", "acp"),
            ("goose", "Goose", "goose", "acp"),
        ]
        .into_iter()
        .map(|(id, name, command, argument)| AcpAgent::new(name, command, vec![argument.into()]).id(id))
        .collect()
    }

    /// The program to run: an absolute command if executable, else the first match in `paths`.
    pub fn executable(&self, paths: &[String]) -> Option<PathBuf> {
        let command = Path::new(&self.command);
        if command.is_absolute() {
            return super::acp_registry::is_executable(command).then(|| command.to_path_buf());
        }
        let extensions: &[&str] = if cfg!(windows) { &["", ".exe", ".cmd", ".bat"] } else { &[""] };
        paths.iter().find_map(|directory| {
            extensions
                .iter()
                .map(|extension| Path::new(directory).join(format!("{}{extension}", self.command)))
                .find(|candidate| super::acp_registry::is_executable(candidate))
        })
    }

    /// Where agent CLIs usually install, per system. Swift's list is the macOS one.
    pub fn search_paths() -> Vec<String> {
        let home = crate::fs_util::home_directory().to_string_lossy().into_owned();
        if cfg!(windows) {
            let appdata = std::env::var("APPDATA").unwrap_or_else(|_| format!(r"{home}\AppData\Roaming"));
            let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| format!(r"{home}\AppData\Local"));
            vec![
                format!(r"{home}\.local\bin"),
                format!(r"{appdata}\npm"),
                format!(r"{home}\.bun\bin"),
                format!(r"{local}\Programs\cursor-agent"),
                format!(r"{home}\scoop\shims"),
            ]
        } else if cfg!(target_os = "macos") {
            vec![
                format!("{home}/.local/bin"),
                "/opt/homebrew/bin".into(),
                "/usr/local/bin".into(),
                format!("{home}/.npm-global/bin"),
                format!("{home}/.bun/bin"),
                "/usr/bin".into(),
            ]
        } else {
            vec![
                format!("{home}/.local/bin"),
                "/home/linuxbrew/.linuxbrew/bin".into(),
                "/usr/local/bin".into(),
                format!("{home}/.npm-global/bin"),
                format!("{home}/.bun/bin"),
                "/usr/bin".into(),
            ]
        }
    }
}

#[derive(Default)]
struct LedgerCall {
    kinds: BTreeSet<String>,
    titles: BTreeSet<String>,
    provider: Option<String>,
    tool_name: Option<String>,
    meta_tool_name: Option<String>,
}

/// What an ACP agent said about each tool call, so Perry allows only its own tools.
#[derive(Default)]
pub struct AcpToolCallLedger {
    state: Mutex<(BTreeSet<String>, HashMap<String, LedgerCall>)>,
}

impl AcpToolCallLedger {
    pub fn allow<I: IntoIterator<Item = S>, S: AsRef<str>>(&self, names: I) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.0 = names.into_iter().map(|name| name.as_ref().to_lowercase()).collect();
    }

    pub fn record(&self, update: Option<&JsonValue>) {
        let Some(update) = update else { return };
        let Some(id) = update.at("toolCallId").str() else { return };
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let call = state.1.entry(id.to_owned()).or_default();
        if let Some(kind) = update.at("kind").str() {
            call.kinds.insert(kind.to_owned());
        }
        if let Some(title) = update.at("title").str() {
            call.titles.insert(title.to_lowercase().trim_matches(|c: char| c == ' ' || c == '\t').to_owned());
        }
        if let Some(provider) = update.at("rawInput").at("providerIdentifier").str() {
            call.provider = Some(provider.to_lowercase());
        }
        if let Some(tool) = update.at("rawInput").at("toolName").str() {
            call.tool_name = Some(tool.to_lowercase());
        }
        if let Some(meta) = update.at("_meta").obj()
            && let Some(tool) =
                meta.iter().find(|(key, _)| key.ends_with("/toolName")).and_then(|(_, value)| value.as_str())
        {
            call.meta_tool_name = Some(tool.to_lowercase());
        }
    }

    pub fn is_perry_tool(&self, id: Option<&str>) -> bool {
        let Some(id) = id else { return false };
        let state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let allowed = &state.0;
        let Some(call) = state.1.get(id) else { return false };
        if !call.kinds.iter().all(|kind| kind == "other") {
            return false;
        }
        if call.provider.as_deref() == Some("perry")
            && let Some(tool) = &call.tool_name
            && allowed.contains(tool)
        {
            return true;
        }
        if let Some(tool) = &call.meta_tool_name
            && allowed.iter().any(|name| format!("mcp__perry__{name}") == *tool)
        {
            return true;
        }
        if call.titles.is_empty() {
            return false;
        }
        call.titles.iter().all(|title| {
            allowed.iter().any(|name| {
                [
                    format!("perry: {name}"),
                    format!("perry-{name}: {name}"),
                    format!("mcp__perry__{name}"),
                    format!("perry__{name}"),
                    format!("perry/{name}"),
                    format!("calling {name} from perry"),
                ]
                .contains(title)
            })
        })
    }
}

struct Inner {
    id: ProviderId,
    display_name: String,
    executable: PathBuf,
    arguments: Vec<String>,
    environment: BTreeMap<String, String>,
    helper: Option<PathBuf>,
    scopes: Option<Arc<dyn McpScopeHost>>,
}

/// `AcpAgentProvider`: one Agent Client Protocol agent process per turn.
#[derive(Clone)]
pub struct AcpAgentProvider {
    inner: Arc<Inner>,
}

struct TerminateOnDrop(Arc<ProcessTree>);

impl Drop for TerminateOnDrop {
    fn drop(&mut self) {
        if self.0.is_running() {
            let _ = self.0.terminate();
        }
    }
}

struct SessionCancel {
    connection: JsonRpcConnection,
    session: String,
    armed: bool,
}

impl Drop for SessionCancel {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let connection = self.connection.clone();
        let session = std::mem::take(&mut self.session);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = connection
                    .notify("session/cancel", JsonValue::object([("sessionId", JsonValue::string(session))]))
                    .await;
            });
        }
    }
}

impl AcpAgentProvider {
    pub fn new(
        agent: &AcpAgent,
        executable: PathBuf,
        helper: Option<PathBuf>,
        scopes: Option<Arc<dyn McpScopeHost>>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                id: ProviderId::new(format!("acp.{}", agent.id)),
                display_name: agent.name.clone(),
                executable,
                arguments: agent.arguments.clone(),
                environment: agent.environment.clone(),
                helper,
                scopes,
            }),
        }
    }

    fn run(&self, request: ModelRequest, execute_tool: Option<ToolExecutionHandler>) -> EventStream {
        let inner = self.inner.clone();
        event_stream(move |sink| async move { inner.execute(request, execute_tool, sink).await })
    }

    pub fn has_images(messages: &[ModelMessage]) -> bool {
        messages
            .iter()
            .any(|message| matches!(message, ModelMessage::User(parts) if parts.iter().any(ModelContentPart::is_image)))
    }

    /// The agent's environment: Perry's, plus the agent's own, with the usual install folders on `PATH`.
    pub fn environment(extra: &BTreeMap<String, String>, base: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut result = base.clone();
        for (key, value) in extra {
            result.insert(key.clone(), value.clone());
        }
        let path_key = base
            .keys()
            .find(|key| if cfg!(windows) { key.eq_ignore_ascii_case("PATH") } else { key.as_str() == "PATH" })
            .cloned()
            .unwrap_or_else(|| "PATH".into());
        let separator = if cfg!(windows) { ";" } else { ":" };
        let mut parts = AcpAgent::search_paths();
        parts.push(base.get(&path_key).cloned().unwrap_or_default());
        let path = parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(separator);
        result.remove(&path_key);
        result.insert(path_key, path);
        result
    }

    pub fn perry_server(helper: &Path, scope: &McpScope) -> JsonValue {
        JsonValue::object([
            ("name", JsonValue::string("perry")),
            ("command", JsonValue::string(helper.to_string_lossy())),
            ("args", JsonValue::Array(vec![])),
            (
                "env",
                JsonValue::Array(vec![
                    JsonValue::object([
                        ("name", JsonValue::string("PERRY_MCP_SOCKET")),
                        ("value", JsonValue::string(&scope.socket_path)),
                    ]),
                    JsonValue::object([
                        ("name", JsonValue::string("PERRY_MCP_TOKEN")),
                        ("value", JsonValue::string(&scope.token)),
                    ]),
                ]),
            ),
        ])
    }

    pub fn read_only_mode(session: &JsonValue) -> Option<String> {
        let modes: Vec<&str> = session
            .at("modes")
            .at("availableModes")
            .arr()
            .map(|items| items.iter().filter_map(|item| item.at("id").str()).collect())
            .unwrap_or_default();
        ["ask", "plan", "read-only"].into_iter().find(|mode| modes.contains(mode)).map(str::to_owned)
    }

    pub fn message_text(params: &JsonValue) -> Option<String> {
        let update = params.get("update")?;
        if update.at("sessionUpdate").str() != Some("agent_message_chunk")
            || update.at("content").at("type").str() != Some("text")
        {
            return None;
        }
        update.at("content").at("text").str().map(str::to_owned)
    }

    pub fn permission_outcome(params: &JsonValue, ledger: &AcpToolCallLedger) -> JsonValue {
        ledger.record(params.get("toolCall"));
        let empty = Vec::new();
        let options = params.at("options").arr().unwrap_or(&empty);
        let wanted = if ledger.is_perry_tool(params.at("toolCall").at("toolCallId").str()) {
            "allow_once"
        } else {
            "reject_once"
        };
        let Some(option) = options
            .iter()
            .find(|option| option.at("kind").str() == Some(wanted))
            .and_then(|option| option.get("optionId"))
        else {
            return JsonValue::object([("outcome", JsonValue::object([("outcome", JsonValue::string("cancelled"))]))]);
        };
        JsonValue::object([(
            "outcome",
            JsonValue::object([("outcome", JsonValue::string("selected")), ("optionId", option.clone())]),
        )])
    }

    async fn answer(incoming: JsonRpcIncomingRequest, connection: &JsonRpcConnection, ledger: &AcpToolCallLedger) {
        if incoming.method == "session/request_permission" {
            let _ = connection.respond(incoming.id.clone(), Self::permission_outcome(&incoming.params, ledger)).await;
        } else {
            let _ = connection
                .respond_error(incoming.id.clone(), -32601, &format!("Perry does not offer {}.", incoming.method))
                .await;
        }
    }

    pub fn prompt(messages: &[ModelMessage], system: &str, images: bool) -> Vec<JsonValue> {
        let turn = AgentTurnPrompt::new(messages);
        let mut blocks: Vec<JsonValue> = turn
            .latest
            .iter()
            .filter_map(|part| match part {
                ModelContentPart::Text(text) => {
                    Some(JsonValue::object([("type", JsonValue::string("text")), ("text", JsonValue::string(text))]))
                }
                ModelContentPart::Image { data, mime_type } => images.then(|| {
                    JsonValue::object([
                        ("type", JsonValue::string("image")),
                        ("mimeType", JsonValue::string(mime_type)),
                        ("data", JsonValue::string(base64(data))),
                    ])
                }),
            })
            .collect();
        if let Some(earlier) = turn.earlier {
            blocks.insert(
                0,
                JsonValue::object([("type", JsonValue::string("text")), ("text", JsonValue::string(earlier))]),
            );
        }
        if !system.is_empty() {
            blocks.insert(
                0,
                JsonValue::object([
                    ("type", JsonValue::string("text")),
                    (
                        "text",
                        JsonValue::string(format!(
                            "Instructions from Perry, the app you are working inside:\n{system}"
                        )),
                    ),
                ]),
            );
        }
        blocks
    }
}

impl Inner {
    fn error(&self, kind: ModelProviderErrorKind, message: String) -> BrainError {
        BrainError::Provider(ModelProviderError::new(kind, self.id.clone(), message))
    }

    async fn execute(
        &self,
        request: ModelRequest,
        execute_tool: Option<ToolExecutionHandler>,
        sink: EventSink,
    ) -> Result<(), BrainError> {
        let workspace = std::env::temp_dir().join(format!("perry-acp-{}", perry_core::uuid_string(Uuid::new_v4())));
        create_private_dir(&workspace)?;
        let _workspace = RemoveOnDrop(workspace.clone());

        let stop = Arc::new(AgentTurnStop::default());
        let ledger = Arc::new(AcpToolCallLedger::default());
        let mut scope = ScopeGuard(None);
        if execute_tool.is_some() && !request.tools.is_empty() && (self.helper.is_none() || self.scopes.is_none()) {
            return Err(self.error(
                ModelProviderErrorKind::NotConfigured,
                format!(
                    "Perry’s tool helper is missing from this build, so {} can’t use Perry’s tools.",
                    self.display_name
                ),
            ));
        }

        let base: BTreeMap<String, String> = std::env::vars().collect();
        let mut command = tokio::process::Command::new(&self.executable);
        command
            .args(&self.arguments)
            .current_dir(&workspace)
            .env_clear()
            .envs(AcpAgentProvider::environment(&self.environment, &base))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let (mut child, tree) = ProcessTree::spawn(&mut command)?;
        let tree = Arc::new(tree);
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let _child = child;
        let _terminate = TerminateOnDrop(tree.clone());

        let connection = JsonRpcConnection::new(stdout, stdin, true);
        let mut events = connection.events();
        connection.start();
        {
            let tree = tree.clone();
            stop.set_on_stop(move || {
                let _ = tree.terminate();
            });
        }

        let listener = {
            let connection = connection.clone();
            let ledger = ledger.clone();
            let sink = sink.clone();
            cancel::spawn(async move {
                while let Some(event) = events.next().await {
                    match event {
                        JsonRpcEvent::Notification(note) if note.method == "session/update" => {
                            ledger.record(note.params.get("update"));
                            if let Some(text) = AcpAgentProvider::message_text(&note.params) {
                                sink.send(ModelEvent::TextDelta(text));
                            }
                        }
                        JsonRpcEvent::IncomingRequest(incoming) => {
                            AcpAgentProvider::answer(incoming, &connection, &ledger).await
                        }
                        _ => {}
                    }
                }
            })
        };

        let turn: Result<ModelStopReason, BrainError> = async {
            let initialized = connection
                .request(
                    "initialize",
                    JsonValue::object([
                        ("protocolVersion", JsonValue::Number(1.0)),
                        (
                            "clientCapabilities",
                            JsonValue::object([
                                (
                                    "fs",
                                    JsonValue::object([
                                        ("readTextFile", JsonValue::Bool(false)),
                                        ("writeTextFile", JsonValue::Bool(false)),
                                    ]),
                                ),
                                ("terminal", JsonValue::Bool(false)),
                            ]),
                        ),
                    ]),
                )
                .await?;
            let accepts_images =
                initialized.at("agentCapabilities").at("promptCapabilities").at("image").flag() == Some(true);
            if !accepts_images && AcpAgentProvider::has_images(&request.messages) {
                return Err(self.error(
                    ModelProviderErrorKind::Unavailable,
                    format!(
                        "{} can’t read screenshots. Choose a model that can see your screen in Settings, Models.",
                        self.display_name
                    ),
                ));
            }
            let mut mcp_servers = Vec::new();
            let negotiated = if accepts_images {
                ModelCapabilities::VISION | ModelCapabilities::TOOLS | ModelCapabilities::STREAMING
            } else {
                ModelCapabilities::TOOLS | ModelCapabilities::STREAMING
            };
            let tools: Vec<_> =
                request.tools.iter().filter(|tool| tool.required_capabilities.is_subset(negotiated)).cloned().collect();
            if let (Some(execute_tool), Some(helper), Some(scopes)) = (&execute_tool, &self.helper, &self.scopes)
                && !tools.is_empty()
            {
                let bridge =
                    Arc::new(AgentTurnBridge::new(&tools, execute_tool.clone(), stop.clone(), !accepts_images));
                ledger.allow(bridge.wire_names.keys());
                let opened = scopes.open_scope(bridge)?;
                mcp_servers = vec![AcpAgentProvider::perry_server(helper, &opened)];
                scope.0 = Some(opened);
            }
            let session = connection
                .request(
                    "session/new",
                    JsonValue::object([
                        ("cwd", JsonValue::string(workspace.to_string_lossy())),
                        ("mcpServers", JsonValue::Array(mcp_servers)),
                    ]),
                )
                .await?;
            let Some(session_id) = session.at("sessionId").str().map(str::to_owned) else {
                return Err(self.error(
                    ModelProviderErrorKind::Malformed,
                    format!("{} did not start a session.", self.display_name),
                ));
            };
            if let Some(mode) = AcpAgentProvider::read_only_mode(&session) {
                connection
                    .request(
                        "session/set_mode",
                        JsonValue::object([
                            ("sessionId", JsonValue::string(&session_id)),
                            ("modeId", JsonValue::string(mode)),
                        ]),
                    )
                    .await?;
            }
            let mut notice = SessionCancel { connection: connection.clone(), session: session_id.clone(), armed: true };
            let result = connection
                .request(
                    "session/prompt",
                    JsonValue::object([
                        ("sessionId", JsonValue::string(&session_id)),
                        (
                            "prompt",
                            JsonValue::Array(AcpAgentProvider::prompt(
                                &request.messages,
                                &request.system,
                                accepts_images,
                            )),
                        ),
                    ]),
                )
                .await;
            notice.armed = matches!(result, Err(BrainError::Cancelled)) || cancel::is_cancelled();
            drop(notice);
            let result = result?;
            if let Some(reason) = stop.reason() {
                return Err(reason);
            }
            Ok(if result.at("stopReason").str() == Some("max_tokens") {
                ModelStopReason::MaxTokens
            } else {
                ModelStopReason::EndTurn
            })
        }
        .await;

        match turn {
            Ok(reason) => {
                connection.close();
                let _ = listener.join().await;
                sink.send(ModelEvent::Done(reason));
                Ok(())
            }
            Err(error) => {
                drop(listener);
                if let Some(reason) = stop.reason() {
                    return Err(reason);
                }
                if error.is_cancelled() || cancel::is_cancelled() {
                    return Err(BrainError::Cancelled);
                }
                if let BrainError::JsonRpc(rpc) = &error {
                    let kind = if rpc.message.to_lowercase().contains("auth") {
                        ModelProviderErrorKind::Unauthenticated
                    } else {
                        ModelProviderErrorKind::Unavailable
                    };
                    return Err(self.error(kind, format!("{} stopped: {}", self.display_name, rpc.message)));
                }
                Err(error)
            }
        }
    }
}

#[async_trait]
impl ModelProvider for AcpAgentProvider {
    fn id(&self) -> ProviderId {
        self.inner.id.clone()
    }

    fn display_name(&self) -> String {
        self.inner.display_name.clone()
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::VISION | ModelCapabilities::TOOLS | ModelCapabilities::STREAMING
    }

    fn executes_tools(&self) -> bool {
        true
    }

    fn stream(&self, mut request: ModelRequest) -> EventStream {
        request.tools.clear();
        self.run(request, None)
    }

    fn stream_with_tools(&self, request: ModelRequest, execute_tool: ToolExecutionHandler) -> EventStream {
        self.run(request, Some(execute_tool))
    }

    async fn warm(&self) {}
}
