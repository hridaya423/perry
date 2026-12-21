#![allow(dead_code)]

pub mod server;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use perry_platform::audio_output::{AudioOutput, PlaybackHandle};
use perry_platform::service::ServiceResult;
use perry_platform::testing::audio_input::ScriptedAudioInput;
use perry_voice::realtime::models::{RealtimeError, RealtimeVoiceConfiguration, RealtimeVoiceEvent};
use perry_voice::realtime::pipeline::{Operation, OperationKind, RealtimeVoiceTransport};
use perry_voice::realtime::responses::{RealtimeVoicePacketTag, RealtimeVoiceResponseRequest, RealtimeVoiceTransportEvent};
use perry_voice::realtime::session::{RealtimeAudio, RealtimeVoiceSession};
use perry_voice::realtime::transport::OpenAiCompatibleRealtimeVoiceTransport;
use tokio::sync::watch;

pub const RESPONSE_REQUEST_TOKEN_PLACEHOLDER: &str = "__PERRY_RESPONSE_REQUEST_TOKEN__";
pub const FIRST_RESPONSE_REQUEST_TOKEN_PLACEHOLDER: &str = "__PERRY_FIRST_RESPONSE_REQUEST_TOKEN__";
pub const METADATA_KEY: &str = RealtimeVoiceResponseRequest::METADATA_KEY;

pub async fn local<F: Future>(future: F) -> F::Output {
    tokio::task::LocalSet::new().run_until(future).await
}

pub async fn yield_now() {
    tokio::task::yield_now().await;
}

pub async fn wait_until(timeout: Duration, condition: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while !condition() {
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    true
}

pub fn second() -> Duration {
    Duration::from_secs(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureTransportError {
    TextSend,
    ResponseCancellation,
    AudioSend,
}

impl FixtureTransportError {
    pub fn message(self) -> String {
        match self {
            Self::TextSend => "Fixture text send failed.",
            Self::ResponseCancellation => "Fixture response cancellation failed.",
            Self::AudioSend => "Fixture audio send failed.",
        }
        .into()
    }

    pub fn error(self) -> RealtimeError {
        RealtimeError::Transport(self.message())
    }
}

#[derive(Clone)]
pub struct SendGate {
    open: Rc<watch::Sender<bool>>,
    waiting: Rc<Cell<usize>>,
}

impl Default for SendGate {
    fn default() -> Self {
        Self { open: Rc::new(watch::Sender::new(false)), waiting: Rc::default() }
    }
}

impl SendGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn wait(&self) {
        if *self.open.borrow() {
            return;
        }
        self.waiting.set(self.waiting.get() + 1);
        let mut receiver = self.open.subscribe();
        let _ = receiver.wait_for(|open| *open).await;
    }

    pub fn open(&self) {
        self.waiting.set(0);
        self.open.send_replace(true);
    }

    pub fn is_open(&self) -> bool {
        *self.open.borrow()
    }

    pub async fn wait_until_blocked(&self) -> bool {
        let waiting = self.waiting.clone();
        let open = self.open.clone();
        wait_until(second(), move || waiting.get() > 0 || *open.borrow()).await;
        self.waiting.get() > 0
    }

    pub async fn wait_until_open(&self) -> bool {
        let open = self.open.clone();
        wait_until(second(), move || *open.borrow()).await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseOperation {
    CancelResponse,
    FinishInput(RealtimeVoicePacketTag),
    CommitInput(RealtimeVoicePacketTag),
    SendText(String),
}

#[derive(Default)]
pub struct Unexpected(RefCell<Vec<String>>);

impl Unexpected {
    fn record(&self, call: &str) {
        self.0.borrow_mut().push(call.to_owned());
    }
}

impl Drop for Unexpected {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert!(self.0.borrow().is_empty(), "unexpected transport calls: {:?}", self.0.borrow());
        }
    }
}

#[derive(Default)]
pub struct FixtureOptions {
    pub receive_gate: Option<SendGate>,
    pub cancel_response_gate: Option<SendGate>,
    pub send_text_gate: Option<SendGate>,
    pub accepts_text: bool,
    pub accepts_finish_input: bool,
    pub audio_gate: Option<SendGate>,
    pub accepts_audio: bool,
    pub receive_gates: HashMap<usize, SendGate>,
    pub cancel_response_error: Option<FixtureTransportError>,
    pub send_text_error: Option<FixtureTransportError>,
    pub send_text_error_gate: Option<SendGate>,
    pub audio_error: Option<FixtureTransportError>,
    pub close_gate: Option<SendGate>,
}

pub struct ResponseStreamFixture {
    pub decoder: OpenAiCompatibleRealtimeVoiceTransport,
    frames: RefCell<VecDeque<String>>,
    options: FixtureOptions,
    operations: RefCell<Vec<ResponseOperation>>,
    response_requests: RefCell<Vec<RealtimeVoiceResponseRequest>>,
    sent_audio_payloads: RefCell<Vec<Vec<u8>>>,
    receive_count: Cell<usize>,
    close_calls: Cell<usize>,
    failed_text_send_calls: Cell<usize>,
    unexpected: Unexpected,
}

impl ResponseStreamFixture {
    pub fn new(configuration: &RealtimeVoiceConfiguration, frames: &[&str], mut options: FixtureOptions) -> Rc<Self> {
        if let Some(gate) = options.receive_gate.clone() {
            options.receive_gates.insert(1, gate);
        }
        Rc::new(Self {
            decoder: OpenAiCompatibleRealtimeVoiceTransport::new(configuration.clone(), "fixture"),
            frames: RefCell::new(frames.iter().map(|frame| (*frame).to_owned()).collect()),
            options,
            operations: RefCell::default(),
            response_requests: RefCell::default(),
            sent_audio_payloads: RefCell::default(),
            receive_count: Cell::new(0),
            close_calls: Cell::new(0),
            failed_text_send_calls: Cell::new(0),
            unexpected: Unexpected::default(),
        })
    }

    pub fn operation_log(&self) -> Vec<ResponseOperation> {
        self.operations.borrow().clone()
    }

    pub fn audio_payloads(&self) -> Vec<Vec<u8>> {
        self.sent_audio_payloads.borrow().clone()
    }

    pub fn response_request_log(&self) -> Vec<RealtimeVoiceResponseRequest> {
        self.response_requests.borrow().clone()
    }

    pub fn close_call_count(&self) -> usize {
        self.close_calls.get()
    }

    pub fn failed_text_send_count(&self) -> usize {
        self.failed_text_send_calls.get()
    }

    pub async fn wait_until_request_count(self: &Rc<Self>, count: usize) -> bool {
        let fixture = self.clone();
        wait_until(second(), move || fixture.response_requests.borrow().len() >= count).await
    }

    pub async fn wait_until_audio_count(self: &Rc<Self>, count: usize, timeout: Duration) -> bool {
        let fixture = self.clone();
        wait_until(timeout, move || fixture.sent_audio_payloads.borrow().len() >= count).await
    }

    pub async fn wait_until_close_count(self: &Rc<Self>, count: usize) -> bool {
        let fixture = self.clone();
        wait_until(second(), move || fixture.close_calls.get() >= count).await
    }

    pub async fn wait_until_failed_text_send_count(self: &Rc<Self>, count: usize) -> bool {
        let fixture = self.clone();
        wait_until(second(), move || fixture.failed_text_send_calls.get() >= count).await
    }

    pub async fn wait_until_operation_count(self: &Rc<Self>, count: usize) -> bool {
        let fixture = self.clone();
        wait_until(second(), move || fixture.operations.borrow().len() >= count).await
    }
}

#[async_trait(?Send)]
impl RealtimeVoiceTransport for ResponseStreamFixture {
    async fn connect(&self) -> Result<(), RealtimeError> {
        self.unexpected.record("connection");
        Ok(())
    }

    async fn send_audio(&self, data: &[u8]) -> Result<(), RealtimeError> {
        if !self.options.accepts_audio {
            self.unexpected.record("microphone audio");
            return Ok(());
        }
        self.sent_audio_payloads.borrow_mut().push(data.to_vec());
        if let Some(error) = self.options.audio_error {
            return Err(error.error());
        }
        if let Some(gate) = &self.options.audio_gate {
            gate.wait().await;
        }
        Ok(())
    }

    async fn finish_input(
        &self,
        tag: RealtimeVoicePacketTag,
        request: &RealtimeVoiceResponseRequest,
    ) -> Result<(), RealtimeError> {
        if !self.options.accepts_finish_input {
            self.unexpected.record("input commit");
            return Ok(());
        }
        self.operations.borrow_mut().push(ResponseOperation::FinishInput(tag));
        self.response_requests.borrow_mut().push(request.clone());
        Ok(())
    }

    async fn commit_input(&self, tag: RealtimeVoicePacketTag) -> Result<(), RealtimeError> {
        if !self.options.accepts_finish_input {
            self.unexpected.record("transcription commit");
            return Ok(());
        }
        self.decoder.prepare_commit_fixture(tag)?;
        self.operations.borrow_mut().push(ResponseOperation::CommitInput(tag));
        Ok(())
    }

    async fn cancel_response(&self) -> Result<(), RealtimeError> {
        if self.options.receive_gate.is_none()
            && self.options.cancel_response_gate.is_none()
            && self.options.cancel_response_error.is_none()
        {
            self.unexpected.record("response cancellation");
            return Ok(());
        }
        self.operations.borrow_mut().push(ResponseOperation::CancelResponse);
        if let Some(error) = self.options.cancel_response_error {
            return Err(error.error());
        }
        if let Some(gate) = &self.options.cancel_response_gate {
            gate.open();
        }
        Ok(())
    }

    async fn send_text(&self, text: &str, request: &RealtimeVoiceResponseRequest) -> Result<(), RealtimeError> {
        if !self.options.accepts_text {
            self.unexpected.record("text input");
            return Ok(());
        }
        self.operations.borrow_mut().push(ResponseOperation::SendText(text.to_owned()));
        self.response_requests.borrow_mut().push(request.clone());
        if let Some(error) = self.options.send_text_error {
            if let Some(gate) = &self.options.send_text_error_gate {
                gate.wait().await;
            }
            self.failed_text_send_calls.set(self.failed_text_send_calls.get() + 1);
            return Err(error.error());
        }
        if let Some(gate) = &self.options.send_text_gate {
            gate.open();
        }
        Ok(())
    }

    async fn receive(&self) -> Result<RealtimeVoiceTransportEvent, RealtimeError> {
        let Some(frame) = self.frames.borrow_mut().pop_front() else { return Err(RealtimeError::Cancelled) };
        let index = self.receive_count.get();
        self.receive_count.set(index + 1);
        if let Some(gate) = self.options.receive_gates.get(&index) {
            gate.wait().await;
        }
        let first = self.response_requests.borrow().first().map(|request| request.nonce.clone()).unwrap_or_default();
        let last = self.response_requests.borrow().last().map(|request| request.nonce.clone()).unwrap_or_default();
        let resolved = frame
            .replace(FIRST_RESPONSE_REQUEST_TOKEN_PLACEHOLDER, &first)
            .replace(RESPONSE_REQUEST_TOKEN_PLACEHOLDER, &last);
        self.decoder.decode_event(resolved.as_bytes())
    }

    async fn close(&self) {
        self.close_calls.set(self.close_calls.get() + 1);
        if let Some(gate) = &self.options.close_gate {
            gate.wait().await;
        }
    }
}

pub struct ConnectionFixture {
    gate: SendGate,
    connect_count: Cell<usize>,
    receive_count: Cell<usize>,
    unexpected: Unexpected,
}

impl ConnectionFixture {
    pub fn new(gate: SendGate) -> Rc<Self> {
        Rc::new(Self { gate, connect_count: Cell::new(0), receive_count: Cell::new(0), unexpected: Unexpected::default() })
    }

    pub fn connect_count(&self) -> usize {
        self.connect_count.get()
    }

    pub fn receive_count(&self) -> usize {
        self.receive_count.get()
    }

    pub async fn wait_until_connect_count(self: &Rc<Self>, count: usize, timeout: Duration) -> bool {
        let fixture = self.clone();
        wait_until(timeout, move || fixture.connect_count.get() >= count).await
    }
}

#[async_trait(?Send)]
impl RealtimeVoiceTransport for ConnectionFixture {
    async fn connect(&self) -> Result<(), RealtimeError> {
        self.connect_count.set(self.connect_count.get() + 1);
        if self.connect_count.get() != 1 {
            return Err(RealtimeError::Cancelled);
        }
        self.gate.wait().await;
        Ok(())
    }

    async fn send_audio(&self, _data: &[u8]) -> Result<(), RealtimeError> {
        self.unexpected.record("audio");
        Ok(())
    }

    async fn finish_input(
        &self,
        _tag: RealtimeVoicePacketTag,
        _request: &RealtimeVoiceResponseRequest,
    ) -> Result<(), RealtimeError> {
        self.unexpected.record("input commit");
        Ok(())
    }

    async fn commit_input(&self, _tag: RealtimeVoicePacketTag) -> Result<(), RealtimeError> {
        self.unexpected.record("transcription commit");
        Ok(())
    }

    async fn cancel_response(&self) -> Result<(), RealtimeError> {
        self.unexpected.record("response cancellation");
        Ok(())
    }

    async fn send_text(&self, _text: &str, _request: &RealtimeVoiceResponseRequest) -> Result<(), RealtimeError> {
        self.unexpected.record("text");
        Ok(())
    }

    async fn receive(&self) -> Result<RealtimeVoiceTransportEvent, RealtimeError> {
        self.receive_count.set(self.receive_count.get() + 1);
        Err(RealtimeError::Cancelled)
    }

    async fn close(&self) {}
}

#[derive(Clone, Default)]
pub struct OperationRecorder {
    operations: Rc<RefCell<Vec<Operation>>>,
}

impl OperationRecorder {
    pub fn append(&self, operation: Operation) {
        self.operations.borrow_mut().push(operation);
    }

    pub fn audio_payloads(&self) -> Vec<Vec<u8>> {
        self.operations
            .borrow()
            .iter()
            .filter_map(|operation| match &operation.kind {
                OperationKind::Audio(data) => Some(data.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn finish_count(&self) -> usize {
        self.finish_tags().len()
    }

    pub fn finish_tags(&self) -> Vec<RealtimeVoicePacketTag> {
        self.operations
            .borrow()
            .iter()
            .filter(|operation| operation.kind == OperationKind::FinishInput)
            .map(Operation::tag)
            .collect()
    }
}

#[derive(Default)]
struct OutputState {
    frames: Vec<usize>,
    playing: Vec<Arc<Mutex<bool>>>,
}

/// A speaker whose buffers keep playing until the test completes them, like
/// `outputScheduleOverrideForTesting` in the Swift tests.
#[derive(Clone, Default)]
pub struct ControlledAudioOutput {
    state: Arc<Mutex<OutputState>>,
}

impl ControlledAudioOutput {
    pub fn scheduled_frames(&self) -> Vec<usize> {
        self.state.lock().unwrap().frames.clone()
    }

    pub fn scheduled_count(&self) -> usize {
        self.state.lock().unwrap().frames.len()
    }

    pub fn complete(&self, index: usize) {
        *self.state.lock().unwrap().playing[index].lock().unwrap() = false;
    }

    pub fn playing_count(&self) -> usize {
        self.state.lock().unwrap().playing.iter().filter(|playing| *playing.lock().unwrap()).count()
    }
}

struct ControlledHandle(Arc<Mutex<bool>>);

impl PlaybackHandle for ControlledHandle {
    fn is_playing(&self) -> bool {
        *self.0.lock().unwrap()
    }

    fn stop(&mut self) {
        *self.0.lock().unwrap() = false;
    }
}

impl AudioOutput for ControlledAudioOutput {
    fn play(&self, samples: Vec<f32>, _sample_rate: u32) -> ServiceResult<Box<dyn PlaybackHandle>> {
        let playing = Arc::new(Mutex::new(true));
        let mut state = self.state.lock().unwrap();
        state.frames.push(samples.len());
        state.playing.push(playing.clone());
        Ok(Box::new(ControlledHandle(playing)))
    }

    fn play_cue(&self, _file: &Path) -> ServiceResult<()> {
        Ok(())
    }

    fn stop_all(&self) {}
}

pub struct TestAudio {
    pub input: Arc<ScriptedAudioInput>,
    pub output: ControlledAudioOutput,
}

impl TestAudio {
    pub fn new() -> Self {
        Self { input: Arc::new(ScriptedAudioInput::default()), output: ControlledAudioOutput::default() }
    }

    pub fn realtime(&self) -> RealtimeAudio {
        RealtimeAudio { input: self.input.clone(), output: Arc::new(self.output.clone()) }
    }
}

#[derive(Clone, Default)]
pub struct EventLog(Rc<RefCell<Vec<RealtimeVoiceEvent>>>);

impl EventLog {
    pub fn handler(&self) -> impl Fn(RealtimeVoiceEvent) + 'static {
        let events = self.0.clone();
        move |event| events.borrow_mut().push(event)
    }

    pub fn events(&self) -> Vec<RealtimeVoiceEvent> {
        self.0.borrow().clone()
    }

    pub fn errors(&self) -> Vec<String> {
        self.events()
            .into_iter()
            .filter_map(|event| match event {
                RealtimeVoiceEvent::Error(message) => Some(message),
                _ => None,
            })
            .collect()
    }

    pub fn has_error(&self) -> bool {
        !self.errors().is_empty()
    }
}

pub fn example_configuration() -> RealtimeVoiceConfiguration {
    RealtimeVoiceConfiguration::new("wss://example.invalid", "test")
}

pub fn fixture_session(
    configuration: &RealtimeVoiceConfiguration,
    transport: Rc<dyn RealtimeVoiceTransport>,
    audio: &TestAudio,
    on_event: impl Fn(RealtimeVoiceEvent) + 'static,
) -> RealtimeVoiceSession {
    RealtimeVoiceSession::new(configuration.clone(), "fixture", audio.realtime(), Some(transport), on_event)
}

pub fn response_created_frame(response_id: &str, metadata: Option<&str>) -> String {
    match metadata {
        None => format!(r#"{{"type":"response.created","response":{{"id":"{response_id}"}}}}"#),
        Some(metadata) => format!(
            r#"{{"type":"response.created","response":{{"id":"{response_id}","metadata":{{"{METADATA_KEY}":"{metadata}"}}}}}}"#
        ),
    }
}

pub fn created(response_id: &str) -> String {
    response_created_frame(response_id, Some(RESPONSE_REQUEST_TOKEN_PLACEHOLDER))
}

pub fn audio_frame(data: &[u8], response_id: &str) -> String {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(data);
    format!(r#"{{"type":"response.output_audio.delta","response_id":"{response_id}","delta":"{encoded}"}}"#)
}

pub async fn begin_fixture_text_request(
    session: &RealtimeVoiceSession,
    transport: &Rc<ResponseStreamFixture>,
    text: &str,
) -> bool {
    session.begin_empty_input_fixture();
    session.speak_text(text, true);
    transport.wait_until_request_count(1).await
}
