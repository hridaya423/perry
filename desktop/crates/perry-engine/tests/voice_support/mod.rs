#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use perry_core::keychain_store::KeychainStore;
use perry_engine::voice::controller::{KokoroSetup, Hooks, OutputRoute, VoiceController, VoiceEnvironment};
use perry_engine::voice::dictation::DictationAudio;
use perry_platform::PermissionStatus;
use perry_platform::defaults::MemoryDefaults;
use perry_platform::permissions::PlatformPermissions;
use perry_platform::speech_to_text::SpeechToText;
use perry_platform::testing::accessibility::MemoryAccessibility;
use perry_platform::testing::audio_input::ScriptedAudioInput;
use perry_platform::testing::audio_output::RecordingAudioOutput;
use perry_platform::testing::clipboard::MemoryClipboard;
use perry_platform::testing::input::ScriptedInputMonitor;
use perry_platform::testing::language::TableLanguageDetector;
use perry_platform::testing::notifier::RecordingNotifier;
use perry_platform::testing::speech_to_text::ScriptedSpeechToText;
use perry_platform::testing::text_insertion::RecordingTextInsertion;
use perry_platform::testing::text_to_speech::RecordingTextToSpeech;
use perry_platform::testing::workspace::MemoryWorkspace;
use perry_platform::testing::{FixedPermissionProbe, MemorySecretStore};
use perry_platform::text_to_speech::Voice;
use perry_voice::realtime::models::RealtimeError;
use perry_voice::realtime::pipeline::RealtimeVoiceTransport;
use perry_voice::realtime::responses::{
    RealtimeVoicePacketTag, RealtimeVoiceResponseRequest, RealtimeVoiceTransportEvent,
};
use tokio::sync::Notify;
use uuid::Uuid;

pub fn run_local<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

pub async fn eventually(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    while !condition() {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    true
}

pub fn microphone(status: PermissionStatus, platform: PlatformPermissions) -> Arc<FixedPermissionProbe> {
    Arc::new(FixedPermissionProbe {
        accessibility: true,
        screen_recording: PermissionStatus::Granted,
        input_monitoring: true,
        microphone: status,
        microphone_request_result: status == PermissionStatus::Granted,
        platform,
    })
}

pub type Dispatch = (Option<String>, Option<Uuid>);

pub struct Harness {
    pub controller: VoiceController,
    pub overlay: Rc<perry_engine::overlay_cell::SharedOverlay>,
    pub statuses: Rc<RefCell<Vec<String>>>,
    pub previews: Rc<RefCell<Vec<String>>>,
    pub wake_listening: Rc<RefCell<Vec<bool>>>,
    pub dispatched: Rc<RefCell<Vec<Dispatch>>>,
    pub wakes: Rc<Cell<usize>>,
    pub cues: Rc<Cell<usize>>,
    pub session_idle: Rc<Cell<bool>>,
    pub executing_task: Rc<Cell<Option<Uuid>>>,
    pub defaults: Arc<MemoryDefaults>,
    pub keys: Arc<MemorySecretStore>,
    pub clipboard: Arc<MemoryClipboard>,
    pub notifier: Arc<RecordingNotifier>,
    pub workspace: Arc<MemoryWorkspace>,
    pub accessibility: Arc<MemoryAccessibility>,
    pub insertion: Arc<RecordingTextInsertion>,
    pub input_monitor: Arc<ScriptedInputMonitor>,
    pub audio_input: Arc<ScriptedAudioInput>,
    pub speech: Arc<ScriptedSpeechToText>,
    pub audio_output: Arc<RecordingAudioOutput>,
    pub voices: Arc<RecordingTextToSpeech>,
    pub support: Option<tempfile::TempDir>,
}

pub struct Options {
    pub support: bool,
    pub microphone: PermissionStatus,
    pub accessibility: MemoryAccessibility,
    pub insertion: RecordingTextInsertion,
    pub voices: Vec<Voice>,
    pub engine: Option<Arc<dyn SpeechToText>>,
    pub kokoro: Option<KokoroSetup>,
    pub platform: PlatformPermissions,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            support: false,
            microphone: PermissionStatus::Granted,
            accessibility: MemoryAccessibility::default(),
            insertion: RecordingTextInsertion::default(),
            voices: Vec::new(),
            engine: None,
            kokoro: None,
            platform: PlatformPermissions::default(),
        }
    }
}

pub fn harness(options: Options) -> Harness {
    let support = options.support.then(|| tempfile::tempdir().unwrap());
    let statuses = Rc::new(RefCell::new(Vec::new()));
    let previews = Rc::new(RefCell::new(Vec::new()));
    let wake_listening = Rc::new(RefCell::new(Vec::new()));
    let dispatched = Rc::new(RefCell::new(Vec::new()));
    let wakes = Rc::new(Cell::new(0));
    let cues = Rc::new(Cell::new(0));
    let session_idle = Rc::new(Cell::new(true));
    let executing_task = Rc::new(Cell::new(None));
    let defaults = Arc::new(MemoryDefaults::default());
    let keys = Arc::new(MemorySecretStore::default());
    let clipboard = Arc::new(MemoryClipboard::default());
    let notifier = Arc::new(RecordingNotifier::default());
    let workspace = Arc::new(MemoryWorkspace { process_id: 4242, ..Default::default() });
    let accessibility = Arc::new(options.accessibility);
    let insertion = Arc::new(options.insertion);
    let input_monitor = Arc::new(ScriptedInputMonitor::default());
    let audio_input = Arc::new(ScriptedAudioInput::default());
    let speech = Arc::new(ScriptedSpeechToText { on_device: true, ..Default::default() });
    let audio_output = Arc::new(RecordingAudioOutput::default());
    let voices = Arc::new(RecordingTextToSpeech { voices: options.voices, ..Default::default() });
    let overlay = perry_engine::overlay_cell::SharedOverlay::shared();
    let hooks = Hooks {
        composer_request: Rc::new(|_| {}),
        set_status: {
            let statuses = statuses.clone();
            Box::new(move |text| statuses.borrow_mut().push(text.to_owned()))
        },
        set_transcript_preview: {
            let previews = previews.clone();
            Box::new(move |text| previews.borrow_mut().push(text.to_owned()))
        },
        dispatch: {
            let dispatched = dispatched.clone();
            Box::new(move |text, scope| dispatched.borrow_mut().push((text, scope)))
        },
        wake: {
            let wakes = wakes.clone();
            Box::new(move || wakes.set(wakes.get() + 1))
        },
        session_is_idle: {
            let idle = session_idle.clone();
            Box::new(move || idle.get())
        },
        wake_listening_changed: {
            let wake_listening = wake_listening.clone();
            Box::new(move |listening| wake_listening.borrow_mut().push(listening))
        },
        executing_task_id: {
            let executing = executing_task.clone();
            Box::new(move || executing.get())
        },
        wake_without_command: Box::new(|| {}),
        play_wake_cue: {
            let cues = cues.clone();
            Box::new(move || cues.set(cues.get() + 1))
        },
    };
    let environment = VoiceEnvironment {
        defaults: defaults.clone(),
        support_directory: support.as_ref().map(|directory| directory.path().to_path_buf()),
        keychain: KeychainStore::new("dev.perry.keys", keys.clone()),
        clipboard: clipboard.clone(),
        notifier: notifier.clone(),
        workspace: workspace.clone(),
        accessibility: accessibility.clone(),
        text_insertion: insertion.clone(),
        permissions: microphone(options.microphone, options.platform),
        input_monitor: Some(input_monitor.clone()),
        audio_output: audio_output.clone(),
        system_speech: voices.clone(),
        dictation: DictationAudio {
            input: audio_input.clone(),
            engine: options.engine.unwrap_or_else(|| speech.clone()),
            languages: Arc::new(TableLanguageDetector::default()),
            supported_languages: vec!["en-US".into(), "fr-FR".into()],
            preferred_languages: vec!["en-US".into()],
        },
        kokoro: options.kokoro,
        region: Some("US".into()),
    };
    let controller = VoiceController::new(overlay.clone(), environment, hooks);
    Harness {
        controller,
        overlay,
        statuses,
        previews,
        wake_listening,
        dispatched,
        wakes,
        cues,
        session_idle,
        executing_task,
        defaults,
        keys,
        clipboard,
        notifier,
        workspace,
        accessibility,
        insertion,
        input_monitor,
        audio_input,
        speech,
        audio_output,
        voices,
        support,
    }
}

impl Harness {
    pub fn statuses(&self) -> Vec<String> {
        self.statuses.borrow().clone()
    }

    pub fn last_status(&self) -> Option<String> {
        self.statuses.borrow().last().cloned()
    }

    pub fn muted(&self) {
        self.controller.set_output_route(|| OutputRoute { available: true, muted: true, bluetooth: false });
    }
}

#[derive(Default)]
pub struct PermissionStub {
    result: Cell<Option<bool>>,
    pub request_count: Cell<usize>,
    resolved: Notify,
}

impl PermissionStub {
    pub async fn request(self: Rc<Self>) -> bool {
        self.request_count.set(self.request_count.get() + 1);
        loop {
            if let Some(result) = self.result.get() {
                return result;
            }
            let resolved = self.resolved.notified();
            if let Some(result) = self.result.get() {
                return result;
            }
            resolved.await;
        }
    }

    pub fn resolve(&self, value: bool) {
        self.result.set(Some(value));
        self.resolved.notify_waiters();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    CommitInput(RealtimeVoicePacketTag),
}

#[derive(Default)]
pub struct FixtureTransport {
    pub events: RefCell<VecDeque<RealtimeVoiceTransportEvent>>,
    pub connect_calls: Cell<usize>,
    pub connect_gate: Option<Rc<Notify>>,
    pub accepts_audio: bool,
    pub accepts_commit: bool,
    pub audio: RefCell<Vec<Vec<u8>>>,
    pub operations: RefCell<Vec<Operation>>,
    pub unexpected: RefCell<Vec<String>>,
}

impl FixtureTransport {
    pub fn with_events(events: Vec<RealtimeVoiceTransportEvent>) -> Self {
        Self { events: RefCell::new(events.into()), ..Default::default() }
    }

    pub fn push(&self, event: RealtimeVoiceTransportEvent) {
        self.events.borrow_mut().push_back(event);
    }
}

#[async_trait(?Send)]
impl RealtimeVoiceTransport for FixtureTransport {
    async fn connect(&self) -> Result<(), RealtimeError> {
        self.connect_calls.set(self.connect_calls.get() + 1);
        if let Some(gate) = &self.connect_gate {
            gate.notified().await;
        }
        Ok(())
    }

    async fn send_audio(&self, data: &[u8]) -> Result<(), RealtimeError> {
        if !self.accepts_audio {
            self.unexpected.borrow_mut().push("Unexpected microphone audio".into());
        }
        self.audio.borrow_mut().push(data.to_vec());
        Ok(())
    }

    async fn finish_input(
        &self,
        _tag: RealtimeVoicePacketTag,
        _request: &RealtimeVoiceResponseRequest,
    ) -> Result<(), RealtimeError> {
        self.unexpected.borrow_mut().push("Unexpected input commit".into());
        Ok(())
    }

    async fn commit_input(&self, tag: RealtimeVoicePacketTag) -> Result<(), RealtimeError> {
        if !self.accepts_commit {
            self.unexpected.borrow_mut().push("Unexpected transcription commit".into());
        }
        self.operations.borrow_mut().push(Operation::CommitInput(tag));
        Ok(())
    }

    async fn cancel_response(&self) -> Result<(), RealtimeError> {
        self.unexpected.borrow_mut().push("Unexpected response cancellation".into());
        Ok(())
    }

    async fn send_text(&self, _text: &str, _request: &RealtimeVoiceResponseRequest) -> Result<(), RealtimeError> {
        self.unexpected.borrow_mut().push("Unexpected text input".into());
        Ok(())
    }

    async fn receive(&self) -> Result<RealtimeVoiceTransportEvent, RealtimeError> {
        self.events.borrow_mut().pop_front().ok_or(RealtimeError::Cancelled)
    }

    async fn close(&self) {}
}
