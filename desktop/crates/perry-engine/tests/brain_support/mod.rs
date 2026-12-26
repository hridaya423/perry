#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::stream::BoxStream;
use perry_brain::codex::process::{CodexAppServerConfiguration, CodexAppServerProcess};
use perry_brain::codex::provider::CodexAppServerProvider;
use perry_brain::error::BrainError;
use perry_brain::http::{HttpLineStreaming, HttpRequest, HttpResponse, LineStream};
use perry_brain::json_value::JsonValue;
use perry_core::keychain_store::KeychainStore;
use perry_engine::brain::controller::{BrainController, BrainOptions};
use perry_platform::child_process::{ChildProcess, OutputStream, SignalTarget, StopSignal};
use perry_platform::defaults::{Defaults, MemoryDefaults};
use perry_platform::testing::MemorySecretStore;

pub fn defaults() -> Arc<MemoryDefaults> {
    Arc::new(MemoryDefaults::default())
}

pub fn options(defaults: Arc<dyn Defaults>) -> BrainOptions {
    let mut options =
        BrainOptions::new(defaults, KeychainStore::new("dev.perry.keys", Arc::new(MemorySecretStore::default())));
    options.discover_local_models = Some(Arc::new(|| Box::pin(async { Vec::new() })));
    options.codex_factory = Some(Arc::new(|| None));
    options
}

pub fn brain(defaults: Arc<dyn Defaults>) -> BrainController {
    BrainController::new(options(defaults))
}

/// perry-brain's `perry-brain-fake`, built as this crate's test-only bin, which stands in for
/// the Swift tests' Python fixtures.
pub fn fake_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_perry-engine-brain-fake"))
}

pub fn fake_codex(root: &Path, scenario: &str) -> (CodexAppServerProvider, CodexAppServerProcess, PathBuf) {
    let log = root.join("requests.jsonl");
    let mut configuration = CodexAppServerConfiguration::new(fake_binary(), root.join("home"), root.join("work"));
    configuration.process_arguments = Some(vec!["codex".into()]);
    configuration.extra_environment = BTreeMap::from([
        ("SCENARIO".to_owned(), scenario.to_owned()),
        ("FAKE_LOG".to_owned(), log.to_string_lossy().into_owned()),
    ]);
    let process = CodexAppServerProcess::new(configuration);
    (CodexAppServerProvider::new(process.clone()), process, log)
}

/// A Codex provider whose binary is never started: routing only needs it to exist.
pub fn idle_codex(root: &Path) -> CodexAppServerProvider {
    CodexAppServerProvider::new(CodexAppServerProcess::new(CodexAppServerConfiguration::new(
        root.join("never-started"),
        root.join("home"),
        root.join("work"),
    )))
}

pub fn response(request: &HttpRequest, lines: Vec<String>) -> (HttpResponse, LineStream) {
    let stream: BoxStream<'static, Result<String, BrainError>> =
        Box::pin(futures::stream::iter(lines.into_iter().map(Ok)));
    (HttpResponse::new(request.url.clone(), 200, Vec::new()), stream)
}

pub fn sse(payload: JsonValue) -> Vec<String> {
    vec![format!("data: {}", payload.to_json_string()), String::new(), "data: [DONE]".into(), String::new()]
}

/// Records each request and fails it, as the Swift `CapturingBrainTransport`.
#[derive(Default)]
pub struct CapturingTransport {
    pub requests: Mutex<Vec<HttpRequest>>,
}

pub const RECORDED: &str = "recorded request";

#[async_trait]
impl HttpLineStreaming for CapturingTransport {
    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError> {
        self.requests.lock().unwrap().push(request);
        Err(BrainError::other(RECORDED))
    }
}

/// Answers the capability probe: text passes, the image check fails, the tool check passes.
pub struct CapabilityTestTransport;

#[async_trait]
impl HttpLineStreaming for CapabilityTestTransport {
    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError> {
        let body = request.body_json().expect("JSON body");
        let messages = body.get("messages").and_then(JsonValue::as_array).expect("messages").clone();
        let last = messages.last().expect("a message").clone();
        let (delta, finish) = if last.get("role").and_then(JsonValue::as_str) == Some("tool") {
            let content = last.get("content").and_then(JsonValue::as_str).expect("tool content").to_owned();
            (JsonValue::object([("content", JsonValue::string(content))]), "stop")
        } else if body.get("tools").is_some() {
            (
                JsonValue::object([(
                    "tool_calls",
                    JsonValue::Array(vec![JsonValue::object([
                        ("index", JsonValue::from(0.0)),
                        ("id", JsonValue::string("check")),
                        ("type", JsonValue::string("function")),
                        (
                            "function",
                            JsonValue::object([
                                ("name", JsonValue::string("perry_capability_check")),
                                ("arguments", JsonValue::string("{\"value\":\"test\"}")),
                            ]),
                        ),
                    ])]),
                )]),
                "tool_calls",
            )
        } else if last.get("content").and_then(JsonValue::as_array).is_some_and(|parts| {
            parts.iter().any(|part| part.get("type").and_then(JsonValue::as_str) == Some("image_url"))
        }) {
            (JsonValue::object([("content", JsonValue::string("Cannot read the image"))]), "stop")
        } else {
            (JsonValue::object([("content", JsonValue::string("PERRY_READY"))]), "stop")
        };
        let payload = JsonValue::object([(
            "choices",
            JsonValue::Array(vec![JsonValue::object([("delta", delta), ("finish_reason", JsonValue::string(finish))])]),
        )]);
        Ok(response(&request, sse(payload)))
    }
}

/// Answers each request with the next scripted content and finish reason.
pub struct GuideTransport {
    pub responses: Mutex<Vec<(String, Option<String>)>>,
    pub requests: Mutex<Vec<HttpRequest>>,
}

impl GuideTransport {
    pub fn new(responses: Vec<(&str, Option<&str>)>) -> Self {
        Self {
            responses: Mutex::new(
                responses.into_iter().map(|(text, finish)| (text.to_owned(), finish.map(str::to_owned))).collect(),
            ),
            requests: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl HttpLineStreaming for GuideTransport {
    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError> {
        self.requests.lock().unwrap().push(request.clone());
        let (text, finish) = self.responses.lock().unwrap().remove(0);
        let payload = JsonValue::object([(
            "choices",
            JsonValue::Array(vec![JsonValue::object([
                ("delta", JsonValue::object([("content", JsonValue::string(text))])),
                ("finish_reason", finish.map_or(JsonValue::Null, JsonValue::string)),
            ])]),
        )]);
        Ok(response(&request, sse(payload)))
    }
}

/// `LocalEngineProcess` in the Swift tests: a process that runs until terminated.
#[derive(Default)]
pub struct FakeProcess {
    pub stopped: AtomicBool,
    pub terminations: AtomicUsize,
}

impl FakeProcess {
    pub fn terminations(&self) -> usize {
        self.terminations.load(Ordering::SeqCst)
    }
}

pub struct SharedProcess(pub Arc<FakeProcess>);

impl ChildProcess for SharedProcess {
    fn id(&self) -> u32 {
        0
    }
    fn group(&self) -> Option<u32> {
        None
    }
    fn take_stdout(&self) -> Option<OutputStream> {
        None
    }
    fn take_stderr(&self) -> Option<OutputStream> {
        None
    }
    fn try_wait(&self) -> io::Result<Option<i32>> {
        Ok(self.0.stopped.load(Ordering::SeqCst).then_some(0))
    }
    fn wait(&self) -> io::Result<i32> {
        Ok(0)
    }
    fn group_is_running(&self) -> bool {
        !self.0.stopped.load(Ordering::SeqCst)
    }
    fn send(&self, _target: SignalTarget, _signal: StopSignal) -> io::Result<()> {
        self.0.terminations.fetch_add(1, Ordering::SeqCst);
        self.0.stopped.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn target_exists(&self, _target: SignalTarget) -> bool {
        !self.0.stopped.load(Ordering::SeqCst)
    }
}

pub fn temp_dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}
