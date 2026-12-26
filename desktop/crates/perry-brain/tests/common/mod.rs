#![allow(dead_code)]

pub mod local_server;
pub mod mcp_world;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::future::BoxFuture;
use perry_brain::error::BrainError;
use perry_brain::http::{HttpLineStreaming, HttpRequest, HttpResponse, LineStream};
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelRequest,
    ModelStopReason, ModelTier, ProviderId, ToolCall, ToolSpec,
};
use perry_brain::providers::http_model_provider::{HttpModelProvider, HttpModelProviderOptions};
use perry_brain::providers::provider_preset::ProviderPreset;
use perry_brain::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};
use url::Url;

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

pub fn on_this_computer(swift: &str) -> String {
    let computer = perry_core::machine::COMPUTER;
    swift
        .replacen(
            "- Connected apps: No apps are connected. Fix: Connect one in Settings > Apps.",
            "- Connected apps: No apps are connected. Fix: Ask the user to share the information you need.",
            1,
        )
        .replace("the user's Mac", &format!("the user's {computer}"))
        .replace("on this Mac.", &format!("on this {computer}."))
        .replace("of a Mac assistant", &format!("of a {computer} assistant"))
}

pub fn fixture_text(relative: &str) -> String {
    let path = fixtures().join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("missing fixture {}: {error}", path.display()))
}

#[derive(Debug)]
pub struct TestTimeout;

/// `withTimeout`: fails with `TestTimeout` when `operation` takes longer than `seconds`.
pub async fn with_timeout<T, F: Future<Output = T>>(seconds: f64, operation: F) -> Result<T, TestTimeout> {
    tokio::time::timeout(Duration::from_secs_f64(seconds), operation).await.map_err(|_| TestTimeout)
}

pub async fn drain(mut stream: EventStream) -> Result<Vec<ModelEvent>, BrainError> {
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event?);
    }
    Ok(events)
}

pub fn text(events: &[ModelEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            ModelEvent::TextDelta(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

pub fn tool_calls(events: &[ModelEvent]) -> Vec<ToolCall> {
    events
        .iter()
        .filter_map(|event| match event {
            ModelEvent::ToolCall(call) => Some(call.clone()),
            _ => None,
        })
        .collect()
}

pub fn stop_reason(events: &[ModelEvent]) -> Option<ModelStopReason> {
    events
        .iter()
        .filter_map(|event| match event {
            ModelEvent::Done(reason) => Some(reason.clone()),
            _ => None,
        })
        .next_back()
}

pub fn obj<const N: usize>(entries: [(&str, JsonValue); N]) -> JsonValue {
    JsonValue::object(entries)
}

pub fn s(text: &str) -> JsonValue {
    JsonValue::string(text)
}

pub fn sample_tool() -> ToolSpec {
    ToolSpec::new(
        "get_weather",
        "Look up weather",
        obj([("type", s("object")), ("properties", obj([("city", obj([("type", s("string"))]))]))]),
    )
}

pub fn sample_request(tools: Vec<ToolSpec>) -> ModelRequest {
    ModelRequest::new(vec![ModelMessage::User(vec![ModelContentPart::text("hi")])])
        .system("system prompt")
        .tools(tools)
        .tier(ModelTier::Fast)
}

pub fn tool_schema(properties: Vec<(&str, JsonValue)>, required: &[&str]) -> JsonValue {
    obj([
        ("type", s("object")),
        ("properties", JsonValue::object(properties)),
        ("required", JsonValue::Array(required.iter().map(|name| s(name)).collect())),
    ])
}

/// `ScriptedProvider`: replays one queued event list per request.
pub struct ScriptedProvider {
    pub capabilities: ModelCapabilities,
    pub capacity: Option<i64>,
    queue: Mutex<Vec<Vec<ModelEvent>>>,
    requests: Mutex<Vec<ModelRequest>>,
}

impl ScriptedProvider {
    pub fn new(responses: Vec<Vec<ModelEvent>>) -> Self {
        Self::with(responses, ModelCapabilities::TOOLS | ModelCapabilities::STREAMING, None)
    }

    pub fn with(responses: Vec<Vec<ModelEvent>>, capabilities: ModelCapabilities, capacity: Option<i64>) -> Self {
        Self { capabilities, capacity, queue: Mutex::new(responses), requests: Mutex::new(Vec::new()) }
    }

    pub fn requests(&self) -> Vec<ModelRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelProvider for ScriptedProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("scripted")
    }
    fn display_name(&self) -> String {
        "Scripted".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        self.capabilities
    }
    fn stream(&self, request: ModelRequest) -> EventStream {
        self.requests.lock().unwrap().push(request);
        let events = {
            let mut queue = self.queue.lock().unwrap();
            if queue.is_empty() { Vec::new() } else { queue.remove(0) }
        };
        Box::pin(futures::stream::iter(events.into_iter().map(Ok)))
    }
    async fn warm(&self) {}
    async fn context_window(&self, _tier: ModelTier) -> Result<Option<i64>, BrainError> {
        Ok(self.capacity)
    }
}

pub type ToolBody = Arc<dyn Fn(ToolCall) -> BoxFuture<'static, Result<ToolResult, BrainError>> + Send + Sync>;

/// `RecordingExecutor`: records each call and answers with `body` (default `ok`).
pub struct RecordingExecutor {
    pub spec: ToolSpec,
    calls: Mutex<Vec<ToolCall>>,
    body: Mutex<ToolBody>,
}

impl RecordingExecutor {
    pub fn new(spec: ToolSpec) -> Arc<Self> {
        Arc::new(Self {
            spec,
            calls: Mutex::new(Vec::new()),
            body: Mutex::new(Arc::new(|call: ToolCall| {
                Box::pin(async move { Ok(ToolResult::text(call.id, "ok", false)) })
            })),
        })
    }

    pub fn set_body<F, Fut>(&self, body: F)
    where
        F: Fn(ToolCall) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<ToolResult, BrainError>> + Send + 'static,
    {
        *self.body.lock().unwrap() = Arc::new(move |call| Box::pin(body(call)));
    }

    pub fn calls(&self) -> Vec<ToolCall> {
        self.calls.lock().unwrap().clone()
    }

    pub fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

#[async_trait]
impl ToolExecutor for RecordingExecutor {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        self.calls.lock().unwrap().push(call.clone());
        let body = self.body.lock().unwrap().clone();
        body(call).await
    }
}

/// `FixtureLineStreaming`: answers every request with one status, headers and body, split into lines.
pub struct FixtureLineStreaming {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
    delay: Duration,
    requests: Mutex<Vec<HttpRequest>>,
}

impl FixtureLineStreaming {
    pub fn new(status: u16, headers: Vec<(&str, &str)>, body: impl Into<String>) -> Arc<Self> {
        Self::delayed(status, headers, body, 0)
    }

    pub fn delayed(status: u16, headers: Vec<(&str, &str)>, body: impl Into<String>, delay_ms: u64) -> Arc<Self> {
        Arc::new(Self {
            status,
            headers: headers.into_iter().map(|(name, value)| (name.to_owned(), value.to_owned())).collect(),
            body: body.into(),
            delay: Duration::from_millis(delay_ms),
            requests: Mutex::new(Vec::new()),
        })
    }

    pub fn fixture(status: u16, headers: Vec<(&str, &str)>, name: &str) -> Arc<Self> {
        Self::new(status, headers, fixture_text(&format!("sse/{name}.txt")))
    }

    pub fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl HttpLineStreaming for FixtureLineStreaming {
    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError> {
        let url = request.url.clone();
        self.requests.lock().unwrap().push(request);
        let response = HttpResponse::new(url, self.status, self.headers.clone());
        let mut lines: Vec<String> = self.body.split('\n').map(str::to_owned).collect();
        lines.pop();
        let delay = self.delay;
        let token = perry_brain::cancel::current();
        let stream = async_stream(move |sink| async move {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            if token.as_ref().is_some_and(|token| token.is_cancelled()) {
                sink(Err(BrainError::Cancelled));
                return;
            }
            for line in lines {
                sink(Ok(line));
            }
        });
        Ok((response, stream))
    }
}

fn async_stream<F, Fut>(body: F) -> LineStream
where
    F: FnOnce(Box<dyn Fn(Result<String, BrainError>) + Send>) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(body(Box::new(move |item| {
        let _ = sender.send(item);
    })));
    let guard = AbortOnDrop(task);
    Box::pin(futures::stream::unfold((receiver, guard), |(mut receiver, guard)| async move {
        receiver.recv().await.map(|item| (item, (receiver, guard)))
    }))
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// `HTTPModelProvider.preset(_:baseURL:key:transport:)`.
pub fn preset(
    preset_id: &str,
    base_url: Option<Url>,
    key: &str,
    transport: Arc<dyn HttpLineStreaming>,
) -> HttpModelProvider {
    let preset = ProviderPreset::preset(preset_id).expect("preset");
    HttpModelProvider::new(
        preset.wire,
        ProviderId::new(preset_id),
        preset.name,
        base_url.unwrap_or_else(|| preset.base_url.clone().expect("base url")),
        preset.suggested.clone().expect("suggested models"),
        HttpModelProviderOptions::default().key(key).transport(transport),
    )
}

/// `PerryThread.Turn(question:answer:)`: no labels, stamped now.
pub fn turn(question: impl Into<String>, answer: impl Into<String>) -> perry_brain::thread_store::Turn {
    perry_brain::thread_store::Turn::new(question, answer, Vec::new(), perry_core::Date::now())
}

/// `PerryThread(turns:)`: a fresh id with these turns.
pub fn thread_with(turns: Vec<perry_brain::thread_store::Turn>) -> perry_brain::thread_store::PerryThread {
    let mut thread = perry_brain::thread_store::PerryThread::new(uuid::Uuid::new_v4());
    thread.turns = turns;
    thread
}

/// `ThreadStore.beginTurn(to:question:)`: a fresh run id, no Perry and no waiting input.
pub fn begin_turn(
    store: &perry_brain::thread_store::ThreadStore,
    id: uuid::Uuid,
    question: &str,
) -> Result<perry_brain::thread_store::PerryThread, BrainError> {
    store.begin_turn(id, question, None, uuid::Uuid::new_v4(), None)
}

pub fn first_text(message: &ModelMessage) -> Option<&str> {
    match message {
        ModelMessage::User(parts) => match parts.first() {
            Some(ModelContentPart::Text(text)) => Some(text.as_str()),
            _ => None,
        },
        _ => None,
    }
}

/// Every event until the stream ends or fails, and the failure if it failed.
pub async fn drain_partial(mut stream: EventStream) -> (Vec<ModelEvent>, Option<BrainError>) {
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        match event {
            Ok(event) => events.push(event),
            Err(error) => return (events, Some(error)),
        }
    }
    (events, None)
}

/// The `ModelProviderError` a stream failed with; panics on success or another error.
pub async fn provider_failure(stream: EventStream) -> perry_brain::model_types::ModelProviderError {
    match drain(stream).await {
        Err(BrainError::Provider(error)) => error,
        other => panic!("expected a ModelProviderError, got {:?}", other.map(|events| events.len())),
    }
}

pub struct FakeExecutable {
    pub path: PathBuf,
    _directory: tempfile::TempDir,
}

pub fn fake_executable(mode: &str) -> FakeExecutable {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(format!("fake-{mode}-{}{}", uuid::Uuid::new_v4(), std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_perry-brain-fake"), &path).unwrap();
    FakeExecutable { path, _directory: directory }
}

pub fn fake_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_perry-brain-fake"))
}
