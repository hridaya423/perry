use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use perry_platform::process::ProcessTree;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use uuid::Uuid;

use super::agent_turn::{AgentTurnBridge, AgentTurnPrompt, AgentTurnStop};
use super::base64;
use crate::brain_model_defaults::{BrainModelDefaults, catalog};
use crate::cancel;
use crate::error::BrainError;
use crate::fs_util::{RemoveOnDrop, create_private_dir};
use crate::http::{EventSink, event_stream};
use crate::json_value::{JsonLookup, JsonValue};
use crate::mcp::scope::{McpScope, McpScopeHost};
use crate::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError,
    ModelProviderErrorKind, ModelRequest, ModelStopReason, ModelTier, ProviderId, ToolExecutionHandler, ToolSpec,
};

pub type ModelsReader = Arc<dyn Fn() -> BrainModelDefaults + Send + Sync>;

struct Inner {
    executable: PathBuf,
    helper: Option<PathBuf>,
    scopes: Option<Arc<dyn McpScopeHost>>,
    models: ModelsReader,
    spare: Mutex<Option<Spare>>,
}

const SPARE_LIFE: Duration = Duration::from_secs(45);

/// Everything a process is told before it knows the request. Only a request that would tell it the same may use it.
#[derive(Clone, PartialEq)]
struct Start {
    arguments: Vec<String>,
    tools: Vec<ToolSpec>,
}

/// One `claude` process waiting for its input. Dropping it ends its whole process tree.
struct Running {
    tree: Arc<ProcessTree>,
    child: tokio::process::Child,
    stderr: StderrTail,
    stderr_task: Option<JoinHandle<()>>,
    /// Empty until a request adopts the process, so no tool can run before then.
    handler: Arc<Mutex<Option<ToolExecutionHandler>>>,
    stop: Arc<AgentTurnStop>,
    _scope: ScopeGuard,
    _workspace: RemoveOnDrop,
}

impl Running {
    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

struct Spare {
    start: Start,
    /// `None` while another thread is still starting it.
    running: Option<Running>,
    ticket: Uuid,
    expires: Instant,
}

/// `ClaudeCodeProvider`: one `claude -p` process per turn, speaking stream-json.
#[derive(Clone)]
pub struct ClaudeCodeProvider {
    inner: Arc<Inner>,
}

pub enum StreamEvent {
    Model(ModelEvent),
    Done(ModelStopReason),
    Failure(BrainError),
}

/// Closes an MCP scope when dropped.
pub(crate) struct ScopeGuard(pub Option<McpScope>);

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        if let Some(scope) = self.0.take() {
            scope.close();
        }
    }
}

/// `Process.terminationStatus`: the exit code, or the signal number when a signal ended it.
pub(crate) fn termination_status(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.code().or_else(|| status.signal()).unwrap_or(-1)
    }
    #[cfg(not(unix))]
    {
        status.code().unwrap_or(-1)
    }
}

/// The last 8 KiB a child wrote to standard error.
#[derive(Default, Clone)]
pub(crate) struct StderrTail(Arc<Mutex<Vec<u8>>>);

impl StderrTail {
    pub(crate) fn append(&self, chunk: &[u8]) {
        let mut data = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        data.extend_from_slice(chunk);
        if data.len() > 8192 {
            let excess = data.len() - 8192;
            data.drain(..excess);
        }
    }

    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())).into_owned()
    }

    pub(crate) fn drain_from(
        &self,
        stderr: impl tokio::io::AsyncRead + Send + Unpin + 'static,
    ) -> tokio::task::JoinHandle<()> {
        let tail = self.clone();
        tokio::spawn(async move {
            let mut stderr = stderr;
            let mut buffer = [0u8; 4096];
            while let Ok(count) = stderr.read(&mut buffer).await {
                if count == 0 {
                    break;
                }
                tail.append(&buffer[..count]);
            }
        })
    }
}

struct ActiveTool(watch::Sender<usize>);

impl Drop for ActiveTool {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

async fn next_progress(
    lines: &mut tokio::io::Lines<impl tokio::io::AsyncBufRead + Unpin>,
) -> std::io::Result<Option<JsonValue>> {
    while let Some(line) = lines.next_line().await? {
        let payload = JsonValue::parse(line.as_bytes()).unwrap_or_default();
        // Claude's retry notices must not renew the silence deadline.
        if payload.at("type").str() == Some("system") && payload.at("subtype").str() == Some("api_retry") {
            continue;
        }
        return Ok(Some(payload));
    }
    Ok(None)
}

async fn watch_silence<T>(
    tools: &mut watch::Receiver<usize>,
    operation: impl Future<Output = T>,
) -> Result<T, BrainError> {
    tokio::pin!(operation);
    loop {
        let idle = *tools.borrow_and_update() == 0;
        tokio::select! {
            biased;
            _ = cancel::cancelled() => return Err(BrainError::Cancelled),
            result = &mut operation => return Ok(result),
            Ok(()) = tools.changed() => continue,
            _ = tokio::time::sleep(std::time::Duration::from_secs(30)), if idle => {
                return Err(BrainError::Provider(ModelProviderError::new(
                    ModelProviderErrorKind::Unavailable,
                    ProviderId::new(ProviderId::CLAUDE_CODE),
                    "Claude Code stopped responding. Check what finished before asking again.",
                )));
            }
        }
    }
}

impl ClaudeCodeProvider {
    pub fn new(executable: impl Into<PathBuf>, helper: Option<PathBuf>, scopes: Option<Arc<dyn McpScopeHost>>) -> Self {
        Self::with_models(executable, helper, scopes, Arc::new(catalog::claude_code))
    }

    pub fn with_models(
        executable: impl Into<PathBuf>,
        helper: Option<PathBuf>,
        scopes: Option<Arc<dyn McpScopeHost>>,
        models: ModelsReader,
    ) -> Self {
        let spare = Mutex::new(None);
        Self { inner: Arc::new(Inner { executable: executable.into(), helper, scopes, models, spare }) }
    }

    fn run(&self, request: ModelRequest, execute_tool: Option<ToolExecutionHandler>) -> EventStream {
        let provider = self.clone();
        let caller = cancel::current().unwrap_or_default();
        event_stream(
            move |sink| async move { cancel::linked(&caller, provider.execute(request, execute_tool, sink)).await },
        )
    }

    async fn execute(
        self,
        request: ModelRequest,
        execute_tool: Option<ToolExecutionHandler>,
        sink: EventSink,
    ) -> Result<(), BrainError> {
        let id = ProviderId::new(ProviderId::CLAUDE_CODE);
        let start = self.start(&request);
        // One still starting is given up: taking it here makes the starting thread end it.
        let spare = self.spare().take_if(|spare| spare.start == start).and_then(|spare| spare.running);
        let mut running = match spare.and_then(|mut running| running.is_alive().then_some(running)) {
            Some(running) => running,
            None => self.spawn(&start)?,
        };
        let (active, mut tools) = watch::channel(0usize);
        if let Some(execute_tool) = execute_tool {
            let execute_tool: ToolExecutionHandler = Arc::new(move |call| {
                active.send_modify(|count| *count += 1);
                let guard = ActiveTool(active.clone());
                let result = execute_tool(call);
                Box::pin(async move {
                    let _guard = guard;
                    result.await
                })
            });
            *running.handler.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(execute_tool);
        }
        let Running { tree, child, stderr, stderr_task, stop, .. } = &mut running;
        {
            let tree = tree.clone();
            stop.set_on_stop(move || {
                let _ = tree.terminate();
            });
        }
        let run = async {
            let mut stdin = child.stdin.take().expect("stdin is piped");
            let message = Self::input_line(&request.messages);
            let delivered = watch_silence(&mut tools, stdin.write_all(&message)).await?.is_ok();
            drop(stdin);
            if !delivered {
                let _ = tree.terminate();
            }
            let stdout = child.stdout.take().expect("stdout is piped");
            let mut lines = BufReader::new(stdout).lines();
            if delivered {
                loop {
                    let Some(payload) = watch_silence(&mut tools, next_progress(&mut lines)).await?? else { break };
                    let Some(event) = Self::payload_event(&payload, &id) else { continue };
                    match event {
                        StreamEvent::Done(reason) => {
                            sink.send(ModelEvent::Done(reason));
                            // The result is terminal even if a descendant keeps a pipe open.
                            tokio::select! {
                                _ = cancel::cancelled() => return Err(BrainError::Cancelled),
                                _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()) => {}
                            }
                            return Ok(());
                        }
                        StreamEvent::Failure(error) => return Err(error),
                        StreamEvent::Model(event) => sink.send(event),
                    }
                }
            }
            let status = watch_silence(&mut tools, async {
                let status = child.wait().await?;
                if let Some(task) = stderr_task.take() {
                    let _ = task.await;
                }
                Ok::<_, std::io::Error>(status)
            })
            .await??;
            Err(BrainError::Provider(ModelProviderError::new(
                ModelProviderErrorKind::Unavailable,
                id,
                Self::failure_message(&stderr.text(), termination_status(status)),
            )))
        }
        .await;
        if run.is_err() {
            let _ = tree.kill();
        }
        if let Some(reason) = stop.reason() {
            return Err(reason);
        }
        cancel::check()?;
        run
    }

    fn start(&self, request: &ModelRequest) -> Start {
        let models = (self.inner.models)();
        let effort = Some(Self::effort(request.tier));
        Start {
            arguments: Self::base_arguments(&request.system, Some(models.model(request.tier)), effort),
            tools: request.tools.clone(),
        }
    }

    fn spare(&self) -> MutexGuard<'_, Option<Spare>> {
        self.inner.spare.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether the process [`ModelProvider::prepare`] asked for has started and is being kept.
    pub fn is_ready(&self) -> bool {
        self.spare().as_ref().is_some_and(|spare| spare.running.is_some())
    }

    /// Ends the process kept ready by [`ModelProvider::prepare`].
    pub fn drop_spare(&self) {
        *self.spare() = None;
    }

    fn spawn(&self, start: &Start) -> Result<Running, BrainError> {
        let id = ProviderId::new(ProviderId::CLAUDE_CODE);
        let workspace = std::env::temp_dir().join(format!("perry-claude-{}", perry_core::uuid_string(Uuid::new_v4())));
        create_private_dir(&workspace)?;
        let workspace = RemoveOnDrop(workspace);

        let stop = Arc::new(AgentTurnStop::default());
        let handler = Arc::new(Mutex::new(None::<ToolExecutionHandler>));
        let mut arguments = start.arguments.clone();
        let mut scope = ScopeGuard(None);
        if !start.tools.is_empty() {
            let (Some(helper), Some(scopes)) = (&self.inner.helper, &self.inner.scopes) else {
                return Err(BrainError::Provider(ModelProviderError::new(
                    ModelProviderErrorKind::NotConfigured,
                    id,
                    "Perry’s tool helper is missing from this build, so Claude Code can’t use Perry’s tools.",
                )));
            };
            let slot = handler.clone();
            let execute_tool: ToolExecutionHandler = Arc::new(move |call| {
                let run = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
                match run {
                    Some(run) => run(call),
                    None => Box::pin(async { Err(BrainError::Cancelled) }),
                }
            });
            let bridge = Arc::new(AgentTurnBridge::new(&start.tools, execute_tool, stop.clone(), false));
            let wire_names = bridge.wire_names.clone();
            let opened = scopes.open_scope(bridge)?;
            arguments.extend(Self::tool_arguments(helper, &opened, &wire_names));
            scope.0 = Some(opened);
        }

        let mut command = tokio::process::Command::new(&self.inner.executable);
        command
            .args(&arguments)
            .current_dir(&workspace.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let (mut child, tree) = ProcessTree::spawn(&mut command)?;
        let stderr = StderrTail::default();
        let stderr_task = child.stderr.take().map(|pipe| stderr.drain_from(pipe));
        Ok(Running {
            tree: Arc::new(tree),
            child,
            stderr,
            stderr_task,
            handler,
            stop,
            _scope: scope,
            _workspace: workspace,
        })
    }

    pub fn effort(tier: ModelTier) -> &'static str {
        if tier == ModelTier::Fast { "low" } else { "medium" }
    }

    pub fn base_arguments(system: &str, model: Option<&str>, effort: Option<&str>) -> Vec<String> {
        let mut arguments: Vec<String> = [
            "-p",
            "--output-format",
            "stream-json",
            "--input-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--tools",
            "",
            "--strict-mcp-config",
            "--setting-sources",
            "",
            "--no-session-persistence",
            "--permission-mode",
            "dontAsk",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        if !system.is_empty() {
            arguments.extend(["--system-prompt".to_owned(), system.to_owned()]);
        }
        if let Some(model) = model.filter(|model| !model.is_empty()) {
            arguments.extend(["--model".to_owned(), model.to_owned()]);
        }
        if let Some(effort) = effort {
            arguments.extend(["--effort".to_owned(), effort.to_owned()]);
        }
        arguments
    }

    pub fn tool_arguments(
        helper: &Path,
        scope: &McpScope,
        wire_names: &std::collections::BTreeMap<String, String>,
    ) -> Vec<String> {
        let config = JsonValue::object([(
            "mcpServers",
            JsonValue::object([(
                "perry",
                JsonValue::object([
                    ("command", JsonValue::String(helper.to_string_lossy().into_owned())),
                    ("args", JsonValue::Array(vec![])),
                    (
                        "env",
                        JsonValue::object([
                            ("PERRY_MCP_SOCKET", JsonValue::string(&scope.socket_path)),
                            ("PERRY_MCP_TOKEN", JsonValue::string(&scope.token)),
                        ]),
                    ),
                ]),
            )]),
        )]);
        let allowed = wire_names.keys().map(|name| format!("mcp__perry__{name}")).collect::<Vec<_>>().join(",");
        vec!["--mcp-config".into(), config.to_json_string(), "--allowedTools".into(), allowed]
    }

    pub fn input_line(messages: &[ModelMessage]) -> Vec<u8> {
        let turn = AgentTurnPrompt::new(messages);
        let mut blocks: Vec<JsonValue> = turn.latest.iter().map(block).collect();
        if let Some(earlier) = turn.earlier {
            blocks.insert(
                0,
                JsonValue::object([("type", JsonValue::string("text")), ("text", JsonValue::String(earlier))]),
            );
        }
        let line = JsonValue::object([
            ("type", JsonValue::string("user")),
            (
                "message",
                JsonValue::object([("role", JsonValue::string("user")), ("content", JsonValue::Array(blocks))]),
            ),
        ]);
        let mut data = line.data();
        data.push(b'\n');
        data
    }

    pub fn event(line: &str, provider: &ProviderId) -> Option<StreamEvent> {
        Self::payload_event(&JsonValue::parse(line.as_bytes()).ok()?, provider)
    }

    fn payload_event(payload: &JsonValue, provider: &ProviderId) -> Option<StreamEvent> {
        match payload.at("type").str() {
            Some("stream_event") => {
                if payload.at("parent_tool_use_id").str().is_some() {
                    return None;
                }
                let event = payload.get("event")?;
                if event.at("type").str() != Some("content_block_delta")
                    || event.at("delta").at("type").str() != Some("text_delta")
                {
                    return None;
                }
                let text = event.at("delta").at("text").str()?;
                Some(StreamEvent::Model(ModelEvent::TextDelta(text.to_owned())))
            }
            Some("result") => {
                if payload.at("is_error").flag() == Some(true) || payload.at("subtype").str() != Some("success") {
                    let detail = payload
                        .at("result")
                        .str()
                        .or_else(|| payload.at("subtype").str())
                        .unwrap_or("unknown error")
                        .to_owned();
                    let lowered = detail.to_lowercase();
                    let kind = if lowered.contains("login") || lowered.contains("auth") {
                        ModelProviderErrorKind::Unauthenticated
                    } else {
                        ModelProviderErrorKind::Unavailable
                    };
                    return Some(StreamEvent::Failure(BrainError::Provider(ModelProviderError::new(
                        kind,
                        provider.clone(),
                        format!("Claude Code stopped: {detail}"),
                    ))));
                }
                Some(StreamEvent::Done(if payload.at("stop_reason").str() == Some("max_tokens") {
                    ModelStopReason::MaxTokens
                } else {
                    ModelStopReason::EndTurn
                }))
            }
            _ => None,
        }
    }

    pub fn failure_message(stderr: &str, status: i32) -> String {
        let detail = perry_core::text::trim(stderr);
        if detail.is_empty() {
            return format!("Claude Code exited ({status}) without an answer.");
        }
        let characters: Vec<&str> = unicode_segmentation::UnicodeSegmentation::graphemes(detail, true).collect();
        let tail = characters[characters.len().saturating_sub(400)..].concat();
        format!("Claude Code exited ({status}): {tail}")
    }
}

fn block(part: &ModelContentPart) -> JsonValue {
    match part {
        ModelContentPart::Text(text) => {
            JsonValue::object([("type", JsonValue::string("text")), ("text", JsonValue::string(text))])
        }
        ModelContentPart::Image { data, mime_type } => JsonValue::object([
            ("type", JsonValue::string("image")),
            (
                "source",
                JsonValue::object([
                    ("type", JsonValue::string("base64")),
                    ("media_type", JsonValue::string(mime_type)),
                    ("data", JsonValue::String(base64(data))),
                ]),
            ),
        ]),
    }
}

#[async_trait]
impl ModelProvider for ClaudeCodeProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new(ProviderId::CLAUDE_CODE)
    }

    fn display_name(&self) -> String {
        "Claude Code".into()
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

    fn prepare(&self, request: &ModelRequest) {
        let start = self.start(request);
        let expires = Instant::now() + SPARE_LIFE;
        let mut slot = self.spare();
        let kept = slot.take().filter(|spare| spare.start == start);
        let kept = kept.and_then(|mut spare| spare.running.as_mut().is_none_or(Running::is_alive).then_some(spare));
        match kept {
            Some(spare) => *slot = Some(Spare { expires, ..spare }),
            None => {
                let ticket = Uuid::new_v4();
                *slot = Some(Spare { start: start.clone(), running: None, ticket, expires });
                let provider = self.clone();
                // Starting a process can take tens of milliseconds, too long for the caller's thread.
                tokio::task::spawn_blocking(move || {
                    let running = provider.spawn(&start);
                    let mut slot = provider.spare();
                    if slot.as_ref().is_some_and(|spare| spare.ticket == ticket) {
                        match (running, slot.as_mut()) {
                            (Ok(running), Some(spare)) => spare.running = Some(running),
                            // A start that fails here fails again, with its reason shown, when the request is sent.
                            _ => *slot = None,
                        }
                    }
                });
            }
        }
        drop(slot);
        let inner = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            tokio::time::sleep_until(expires).await;
            if let Some(inner) = inner.upgrade() {
                inner.spare.lock().unwrap_or_else(|p| p.into_inner()).take_if(|spare| spare.expires <= expires);
            }
        });
    }
}
