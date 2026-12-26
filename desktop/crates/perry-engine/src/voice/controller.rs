//! `App/VoiceController.swift`: when the microphone opens and closes for the
//! dictate shortcut, realtime voice and the wake word, and what a finished
//! transcript does. Speech output is in `speech_output`, inserting dictated
//! text in `insertion`.

use std::cell::RefCell;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use perry_brain::talk::speech_text::SpeechTextStream;
use perry_core::keychain_store::{KeychainError, KeychainStore};
use perry_guide::wake_word_gate::WakeWordGate;
use perry_overlay::state::{BuddyState, VoicePhase};
use perry_platform::PermissionProbe;
use perry_platform::PermissionStatus;
use perry_platform::accessibility::Accessibility;
use perry_platform::audio_output::AudioOutput;
use perry_platform::clipboard::Clipboard;
use perry_platform::defaults::Defaults;
use perry_platform::input::InputMonitor;
use perry_platform::notifier::Notifier;
use perry_platform::permissions::PlatformPermissions;
use perry_platform::text_insertion::TextInsertion;
use perry_platform::text_to_speech::TextToSpeech;
use perry_platform::workspace::{AppRef, Workspace};
use perry_voice::realtime::models::{
    RealtimeVoiceConfiguration, RealtimeVoiceError, RealtimeVoiceEvent, RealtimeVoiceSessionState,
};
use perry_voice::realtime::provider::{RealtimeProvider, RealtimeVoicePreferences};
use perry_voice::realtime::session::{RealtimeAudio, RealtimeVoiceSession};
use perry_voice::realtime::talk_voice::{RealtimeTalkVoice, RealtimeTalkVoiceOptions};
use perry_voice::stt::DictationError;
use perry_voice::tts::kokoro::KokoroHelper;
use perry_voice::tts::player::NeuralSpeechPlayer;
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::dictation::{DictationAudio, DictationCallbacks, DictationController, language_name};
use super::push_to_talk::PushToTalkController;
use super::wake_word::{WakeWordCallbacks, WakeWordListener};
use crate::preferences;
use perry_voice::stt::session::VoiceInvocationGate;

/// What `VoiceController.Hooks` reports to the rest of the app.
pub struct Hooks {
    pub set_status: Box<dyn Fn(&str)>,
    pub set_transcript_preview: Box<dyn Fn(&str)>,
    pub composer_request: Rc<dyn Fn(crate::session::command_router::SpokenRequest)>,
    pub dispatch: Box<dyn Fn(Option<String>, Option<Uuid>)>,
    pub wake: Box<dyn Fn()>,
    pub session_is_idle: Box<dyn Fn() -> bool>,
    pub wake_listening_changed: Box<dyn Fn(bool)>,
    pub executing_task_id: Box<dyn Fn() -> Option<Uuid>>,
    /// `SoundPlayer.play(.wake)`, through `Shell::play_cue`.
    pub play_wake_cue: Box<dyn Fn()>,
    pub wake_without_command: Box<dyn Fn()>,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            set_status: Box::new(|_| {}),
            set_transcript_preview: Box::new(|_| {}),
            composer_request: Rc::new(|_| {}),
            dispatch: Box::new(|_, _| {}),
            wake: Box::new(|| {}),
            session_is_idle: Box::new(|| false),
            wake_listening_changed: Box::new(|_| {}),
            executing_task_id: Box::new(|| None),
            play_wake_cue: Box::new(|| {}),
            wake_without_command: Box::new(|| {}),
        }
    }
}

/// The default speaker as `AudioRouteMonitor` reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputRoute {
    pub available: bool,
    pub muted: bool,
    pub bluetooth: bool,
}

impl Default for OutputRoute {
    fn default() -> Self {
        Self { available: true, muted: false, bluetooth: false }
    }
}

/// The local Kokoro voice, when this build ships its helper.
#[derive(Clone)]
pub struct KokoroSetup {
    pub helper: Arc<KokoroHelper>,
    pub models: PathBuf,
    pub file_system: Arc<dyn perry_platform::FileSystem>,
    pub downloading: Rc<std::cell::Cell<bool>>,
    pub machine: Arc<dyn perry_platform::machine_probe::MachineProbe>,
}

/// Everything the controller reads or drives outside the engine.
#[derive(Clone)]
pub struct VoiceEnvironment {
    pub defaults: Arc<dyn Defaults>,
    pub support_directory: Option<PathBuf>,
    pub keychain: KeychainStore,
    pub clipboard: Arc<dyn Clipboard>,
    pub notifier: Arc<dyn Notifier>,
    pub workspace: Arc<dyn Workspace>,
    pub accessibility: Arc<dyn Accessibility>,
    pub text_insertion: Arc<dyn TextInsertion>,
    pub permissions: Arc<dyn PermissionProbe>,
    pub input_monitor: Option<Arc<dyn InputMonitor>>,
    pub audio_output: Arc<dyn AudioOutput>,
    pub system_speech: Arc<dyn TextToSpeech>,
    pub dictation: DictationAudio,
    pub kokoro: Option<KokoroSetup>,
    /// The user's region, such as `US`, for ranking system voices.
    pub region: Option<String>,
}

pub type PermissionRequest = Rc<dyn Fn() -> Pin<Box<dyn Future<Output = bool>>>>;
pub type CaptureStart = Rc<dyn Fn() -> Result<(), DictationError>>;
pub type ApiKeyRead = Rc<dyn Fn() -> Result<Option<String>, KeychainError>>;
pub type RealtimeFactory =
    Rc<dyn Fn(RealtimeVoiceConfiguration, String, Box<dyn Fn(RealtimeVoiceEvent)>) -> RealtimeVoiceSession>;

const FRESH_STATUS: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub(super) struct State {
    pub(super) current_speech_text: Option<String>,
    pub(super) speech_stream: SpeechTextStream,
    pub(super) realtime_voice_session: Option<RealtimeVoiceSession>,
    pub(super) realtime_transcript_buffer: String,
    pub(super) realtime_command_dispatched: bool,
    pub(super) dictation_attempt_id: Option<Uuid>,
    pub(super) dictation_scoped_task_id: Option<Uuid>,
    pub(super) dictation_inserts_without_prefix: bool,
    pub(super) dictation_worker_task: Option<JoinHandle<()>>,
    pub(super) dictation_insertion_id: Option<Uuid>,
    pub(super) dictation_learn_check_task: Option<JoinHandle<()>>,
    pub(super) voice_invocation: VoiceInvocationGate,
    pub(super) dictation_target_application: Option<AppRef>,
    pub(super) last_dictation_language_identifier: Option<String>,
    pub(super) wake_word_failure_reported: bool,
    pub(super) timers: Vec<JoinHandle<()>>,
    pub(super) last_status_at: Option<std::time::Instant>,
}

pub(super) struct Inner {
    pub(super) overlay: Rc<crate::overlay_cell::SharedOverlay>,
    pub(super) environment: VoiceEnvironment,
    pub(super) hooks: Hooks,
    pub(super) state: RefCell<State>,
    pub(super) neural_speech: NeuralSpeechPlayer,
    pub(super) system_speech: NeuralSpeechPlayer,
    pub(super) dictation: DictationController,
    pub(super) push_to_talk: PushToTalkController,
    pub(super) wake_word_listener: WakeWordListener,
    pub(super) output_route: RefCell<Rc<dyn Fn() -> OutputRoute>>,
    pub(super) request_dictation_permission: RefCell<PermissionRequest>,
    pub(super) start_dictation_capture: RefCell<Option<CaptureStart>>,
    pub(super) read_realtime_voice_api_key: RefCell<Option<ApiKeyRead>>,
    pub(super) make_realtime_voice_session: RefCell<Option<RealtimeFactory>>,
}

/// Runs on the main actor.
#[derive(Clone)]
pub struct VoiceController {
    pub(super) inner: Rc<Inner>,
}

fn controller(weak: &Weak<Inner>) -> Option<VoiceController> {
    weak.upgrade().map(|inner| VoiceController { inner })
}

fn later(weak: &Weak<Inner>, work: impl FnOnce(VoiceController) + 'static) {
    let weak = weak.clone();
    tokio::task::spawn_local(async move {
        if let Some(controller) = controller(&weak) {
            work(controller);
        }
    });
}

pub(super) fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

impl VoiceController {
    pub fn new(overlay: Rc<crate::overlay_cell::SharedOverlay>, environment: VoiceEnvironment, hooks: Hooks) -> Self {
        let inner = Rc::new_cyclic(|weak: &Weak<Inner>| {
            let dictation = DictationController::new(Some(environment.dictation.clone()), dictation_callbacks(weak));
            let press = weak.clone();
            let release = weak.clone();
            let push_to_talk = PushToTalkController::new(
                preferences::dictate_gesture(environment.defaults.as_ref()),
                environment.input_monitor.clone(),
                move || {
                    if let Some(controller) = controller(&press) {
                        controller.begin_dictation(false, true);
                    }
                },
                move || {
                    if let Some(controller) = controller(&release) {
                        controller.finish_dictation();
                    }
                },
            );
            let wake_word_listener = WakeWordListener::new(
                Some((environment.dictation.input.clone(), environment.dictation.engine.clone())),
                wake_word_callbacks(weak),
            );
            let neural_speech = NeuralSpeechPlayer::new(environment.audio_output.clone());
            let system_speech = NeuralSpeechPlayer::new(environment.audio_output.clone());
            let permissions = environment.permissions.clone();
            Inner {
                overlay,
                environment,
                hooks,
                state: RefCell::default(),
                neural_speech,
                system_speech,
                dictation,
                push_to_talk,
                wake_word_listener,
                output_route: RefCell::new(Rc::new(OutputRoute::default)),
                request_dictation_permission: RefCell::new(Rc::new(move || {
                    let permissions = permissions.clone();
                    Box::pin(async move { ensure_permission(permissions.as_ref()) })
                })),
                start_dictation_capture: RefCell::new(None),
                read_realtime_voice_api_key: RefCell::new(None),
                make_realtime_voice_session: RefCell::new(None),
            }
        });
        let controller = Self { inner };
        controller.wire_speech_players();
        controller
    }

    pub fn overlay(&self) -> Rc<crate::overlay_cell::SharedOverlay> {
        self.inner.overlay.clone()
    }

    pub fn dictation(&self) -> &DictationController {
        &self.inner.dictation
    }

    pub fn push_to_talk(&self) -> &PushToTalkController {
        &self.inner.push_to_talk
    }

    pub fn wake_word_listener(&self) -> &WakeWordListener {
        &self.inner.wake_word_listener
    }

    pub fn set_output_route(&self, route: impl Fn() -> OutputRoute + 'static) {
        *self.inner.output_route.borrow_mut() = Rc::new(route);
    }

    pub fn set_request_dictation_permission(
        &self,
        request: impl Fn() -> Pin<Box<dyn Future<Output = bool>>> + 'static,
    ) {
        *self.inner.request_dictation_permission.borrow_mut() = Rc::new(request);
    }

    pub fn set_start_dictation_capture(&self, start: impl Fn() -> Result<(), DictationError> + 'static) {
        *self.inner.start_dictation_capture.borrow_mut() = Some(Rc::new(start));
    }

    pub fn set_read_realtime_voice_api_key(&self, read: impl Fn() -> Result<Option<String>, KeychainError> + 'static) {
        *self.inner.read_realtime_voice_api_key.borrow_mut() = Some(Rc::new(read));
    }

    pub fn set_make_realtime_voice_session(
        &self,
        make: impl Fn(RealtimeVoiceConfiguration, String, Box<dyn Fn(RealtimeVoiceEvent)>) -> RealtimeVoiceSession + 'static,
    ) {
        *self.inner.make_realtime_voice_session.borrow_mut() = Some(Rc::new(make));
    }

    pub fn realtime_voice_session(&self) -> Option<RealtimeVoiceSession> {
        self.inner.state.borrow().realtime_voice_session.clone()
    }

    pub fn dictation_inserts_without_prefix(&self) -> bool {
        self.inner.state.borrow().dictation_inserts_without_prefix
    }

    pub fn set_dictation_inserts_without_prefix(&self, value: bool) {
        self.inner.state.borrow_mut().dictation_inserts_without_prefix = value;
    }

    /// Whether any microphone this controller owns is open: dictation, the wake word or realtime voice.
    pub fn microphone_open(&self) -> bool {
        self.inner.dictation.is_running()
            || self.inner.wake_word_listener.microphone_open()
            || self.realtime_voice_session().is_some_and(|session| {
                matches!(session.state(), RealtimeVoiceSessionState::Connecting | RealtimeVoiceSessionState::Listening)
            })
    }

    pub(super) fn status(&self, text: &str) {
        self.inner.state.borrow_mut().last_status_at = Some(std::time::Instant::now());
        (self.inner.hooks.set_status)(text);
    }

    /// Whether a status this controller set is still too new to replace: a refusal or failure
    /// followed by speech stays readable when there is no voice to hear it.
    pub(super) fn fresh_status(&self) -> bool {
        self.inner.state.borrow().last_status_at.is_some_and(|at| at.elapsed() < FRESH_STATUS)
    }

    pub(super) fn set_voice(&self, voice: VoicePhase, buddy: Option<BuddyState>) {
        let mut overlay = self.inner.overlay.borrow_mut();
        overlay.voice_state = voice;
        if let Some(buddy) = buddy {
            overlay.buddy_state = buddy;
        }
    }

    pub fn start_input_listeners(&self) {
        self.inner.push_to_talk.start();
    }

    /// `beginDictation(steering:insertsWithoutPrefix:)`.
    pub fn begin_dictation(&self, steering: bool, inserts_without_prefix: bool) {
        {
            let mut state = self.inner.state.borrow_mut();
            state.dictation_attempt_id = None;
            state.dictation_inserts_without_prefix = inserts_without_prefix;
        }
        self.inner.dictation.cancel();
        self.set_voice(VoicePhase::Idle, Some(BuddyState::Idle));
        let scoped = if steering { (self.inner.hooks.executing_task_id)() } else { None };
        let front = self.inner.environment.workspace.frontmost();
        let own = self.inner.environment.workspace.current_process_id();
        {
            let mut state = self.inner.state.borrow_mut();
            state.voice_invocation.begin();
            state.dictation_scoped_task_id = scoped;
            state.dictation_target_application = front.filter(|app| app.process_id != own);
        }
        if let Some(session) = self.realtime_voice_session() {
            match session.state() {
                RealtimeVoiceSessionState::Connecting
                | RealtimeVoiceSessionState::Listening
                | RealtimeVoiceSessionState::Responding => {
                    self.inner.wake_word_listener.stop();
                    self.stop_speech();
                    {
                        let mut state = self.inner.state.borrow_mut();
                        state.realtime_transcript_buffer.clear();
                        state.realtime_command_dispatched = false;
                    }
                    session.begin_input();
                    match session.state() {
                        RealtimeVoiceSessionState::Listening => {
                            self.set_voice(VoicePhase::Listening, Some(BuddyState::Listening));
                            self.status(self.realtime_listening_status());
                        }
                        RealtimeVoiceSessionState::Connecting => self.status("Connecting to realtime voice…"),
                        _ => {}
                    }
                    return;
                }
                RealtimeVoiceSessionState::Idle | RealtimeVoiceSessionState::Failed(_) => {
                    session.stop();
                    self.inner.state.borrow_mut().realtime_voice_session = None;
                }
            }
        }
        {
            let mut state = self.inner.state.borrow_mut();
            state.realtime_transcript_buffer.clear();
            state.realtime_command_dispatched = false;
        }
        let realtime_preferences = self.realtime_preferences();
        if let Some(configuration) = RealtimeProvider::current(&realtime_preferences)
            .and_then(|provider| provider.configuration(&realtime_preferences))
        {
            let api_key = match self.read_realtime_voice_api_key() {
                Ok(key) => key,
                Err(_) => {
                    self.status(&format!(
                        "I couldn’t read the live voice sign-in from the {}, so I’ll use dictation on this {}.",
                        perry_core::machine::CREDENTIAL_STORE,
                        perry_core::machine::COMPUTER
                    ));
                    self.begin_local_dictation();
                    return;
                }
            };
            if let Some(api_key) = api_key.filter(|key| !key.is_empty()) {
                self.inner.wake_word_listener.stop();
                self.stop_speech();
                self.inner.state.borrow_mut().last_dictation_language_identifier = None;
                self.status("Connecting to realtime voice…");
                let weak = Rc::downgrade(&self.inner);
                let on_event: Box<dyn Fn(RealtimeVoiceEvent)> = Box::new(move |event| {
                    if let Some(controller) = controller(&weak) {
                        controller.handle_realtime_voice_event(event);
                    }
                });
                let session = self.make_realtime_voice_session(configuration, api_key, on_event);
                self.inner.state.borrow_mut().realtime_voice_session = Some(session.clone());
                session.start();
                return;
            }
        }
        self.begin_local_dictation();
    }

    fn realtime_listening_status(&self) -> &'static str {
        if self.inner.state.borrow().dictation_scoped_task_id.is_none() {
            "Listening through realtime voice. Release the shortcut when you’re done."
        } else {
            "Listening. Release to steer the task."
        }
    }

    fn realtime_preferences(&self) -> RealtimeVoicePreferences {
        let defaults = self.inner.environment.defaults.as_ref();
        RealtimeVoicePreferences {
            provider: preferences::REALTIME_VOICE_PROVIDER.get(defaults),
            endpoint: preferences::REALTIME_VOICE_ENDPOINT.get(defaults),
            model: preferences::REALTIME_VOICE_MODEL.get(defaults),
            voice: preferences::REALTIME_VOICE_VOICE.get(defaults),
            speed: preferences::REALTIME_VOICE_SPEED.get(defaults),
            instructions: preferences::REALTIME_VOICE_INSTRUCTIONS.get(defaults),
            protocol: preferences::REALTIME_VOICE_PROTOCOL.get(defaults),
        }
    }

    /// `RealtimeTalkVoice.configured`: Talk's own realtime voice, or `None` with no provider or key.
    pub fn realtime_talk_voice(&self, options: RealtimeTalkVoiceOptions) -> Option<RealtimeTalkVoice> {
        let mut realtime_preferences = self.realtime_preferences();
        let before = realtime_preferences.provider.clone();
        let audio = RealtimeAudio {
            input: self.inner.environment.dictation.input.clone(),
            output: self.inner.environment.audio_output.clone(),
        };
        let voice =
            RealtimeTalkVoice::configured(&self.inner.environment.keychain, &mut realtime_preferences, audio, options);
        if realtime_preferences.provider != before {
            preferences::REALTIME_VOICE_PROVIDER
                .set(self.inner.environment.defaults.as_ref(), realtime_preferences.provider);
        }
        voice
    }

    /// `RealtimeVoiceSection.refreshKey`: the current provider has a saved key.
    pub fn realtime_key_saved(&self) -> bool {
        matches!(self.read_realtime_voice_api_key(), Ok(Some(_)))
    }

    /// `RealtimeVoiceSection.save(for:)`: saves the trimmed key under the current provider's
    /// account and makes that provider the chosen one.
    pub fn save_realtime_key(&self, secret: &str) -> Result<(), KeychainError> {
        let secret = secret.trim();
        let Some(provider) = RealtimeProvider::current(&self.realtime_preferences()) else { return Ok(()) };
        if secret.is_empty() {
            return Ok(());
        }
        self.inner.environment.keychain.save(secret, &provider.keychain_account())?;
        preferences::REALTIME_VOICE_PROVIDER
            .set(self.inner.environment.defaults.as_ref(), Some(provider.id.raw_value().into()));
        Ok(())
    }

    fn read_realtime_voice_api_key(&self) -> Result<Option<String>, KeychainError> {
        if let Some(read) = self.inner.read_realtime_voice_api_key.borrow().clone() {
            return read();
        }
        let mut realtime_preferences = self.realtime_preferences();
        let Some(provider) = RealtimeProvider::current(&realtime_preferences) else { return Ok(None) };
        let before = realtime_preferences.provider.clone();
        let key = provider.api_key(&self.inner.environment.keychain, &mut realtime_preferences)?;
        if realtime_preferences.provider != before {
            preferences::REALTIME_VOICE_PROVIDER
                .set(self.inner.environment.defaults.as_ref(), realtime_preferences.provider);
        }
        Ok(key)
    }

    fn make_realtime_voice_session(
        &self,
        configuration: RealtimeVoiceConfiguration,
        api_key: String,
        on_event: Box<dyn Fn(RealtimeVoiceEvent)>,
    ) -> RealtimeVoiceSession {
        if let Some(make) = self.inner.make_realtime_voice_session.borrow().clone() {
            return make(configuration, api_key, on_event);
        }
        let audio = RealtimeAudio {
            input: self.inner.environment.dictation.input.clone(),
            output: self.inner.environment.audio_output.clone(),
        };
        RealtimeVoiceSession::new(configuration, api_key, audio, None, on_event)
    }

    fn begin_local_dictation(&self) {
        self.set_voice(VoicePhase::Idle, Some(BuddyState::Idle));
        self.status("Getting the microphone ready…");
        self.inner.wake_word_listener.stop();
        self.stop_speech();
        self.inner.state.borrow_mut().last_dictation_language_identifier = None;
        match self.current_dictation_preferences() {
            Ok(dictation_preferences) => self.inner.dictation.configure(&dictation_preferences),
            Err(_) => {
                self.inner.dictation.configure(&Default::default());
                self.status("I couldn’t read your word replacements.");
            }
        }
        let attempt_id = Uuid::new_v4();
        self.inner.state.borrow_mut().dictation_attempt_id = Some(attempt_id);
        let request = self.inner.request_dictation_permission.borrow().clone();
        let weak = Rc::downgrade(&self.inner);
        tokio::task::spawn_local(async move {
            let granted = request().await;
            let Some(controller) = controller(&weak) else { return };
            if controller.inner.state.borrow().dictation_attempt_id != Some(attempt_id) {
                return;
            }
            if !granted {
                {
                    let mut state = controller.inner.state.borrow_mut();
                    state.dictation_attempt_id = None;
                    state.voice_invocation.cancel();
                }
                controller.set_voice(VoicePhase::Idle, Some(BuddyState::Idle));
                if no_sound_server(controller.inner.environment.permissions.as_ref()) {
                    controller.status(NO_SOUND_SERVER);
                    controller.speak("I can’t hear you because no sound server is running.", false);
                } else {
                    controller.status("The microphone is off. Type your message instead.");
                    controller.speak("Turn on microphone access and I’ll listen.", false);
                }
                return;
            }
            let start = controller.inner.start_dictation_capture.borrow().clone();
            let started = match start {
                Some(start) => start(),
                None => controller.inner.dictation.start(),
            };
            controller.inner.state.borrow_mut().dictation_attempt_id = None;
            match started {
                Ok(()) => {
                    controller.set_voice(VoicePhase::Listening, Some(BuddyState::Listening));
                    let status = if controller.inner.state.borrow().dictation_scoped_task_id.is_none() {
                        format!(
                            "Listening on {}. {}.",
                            controller.inner.dictation.active_input_device_name(),
                            controller.inner.push_to_talk.gesture().release_hint()
                        )
                    } else {
                        "Listening. Release to steer the task.".into()
                    };
                    controller.status(&status);
                    if !controller.inner.state.borrow().dictation_inserts_without_prefix {
                        controller.warm_speech_for_expected_reply();
                    }
                }
                Err(error) => {
                    controller.set_voice(VoicePhase::Idle, Some(BuddyState::Idle));
                    controller.handle_dictation_failure(Some(&error));
                    controller.speak("I couldn’t start listening. Check your microphone.", false);
                }
            }
        });
    }

    /// `finishDictation()`: the shortcut was released. The microphone closes now.
    pub fn finish_dictation(&self) {
        {
            let mut state = self.inner.state.borrow_mut();
            state.voice_invocation.finish_input();
            state.dictation_attempt_id = None;
        }
        if let Some(session) = self.realtime_voice_session() {
            session.finish_input_transcribing();
            self.set_voice(VoicePhase::Processing, Some(BuddyState::Thinking));
            self.status("Working on it…");
            return;
        }
        self.inner.dictation.finish();
        self.set_voice(VoicePhase::Idle, Some(BuddyState::Idle));
    }

    /// `cancelInput()`: Stop. Every microphone and pending result is dropped.
    pub fn cancel_input(&self) {
        let (session, worker, learn) = {
            let mut state = self.inner.state.borrow_mut();
            state.voice_invocation.cancel();
            state.dictation_attempt_id = None;
            state.dictation_scoped_task_id = None;
            state.dictation_inserts_without_prefix = false;
            state.dictation_target_application = None;
            state.dictation_insertion_id = None;
            state.realtime_transcript_buffer.clear();
            (
                state.realtime_voice_session.take(),
                state.dictation_worker_task.take(),
                state.dictation_learn_check_task.take(),
            )
        };
        if let Some(worker) = worker {
            worker.abort();
        }
        if let Some(learn) = learn {
            learn.abort();
        }
        if let Some(session) = session {
            session.stop();
        }
        self.inner.dictation.cancel();
        self.set_voice(VoicePhase::Idle, Some(BuddyState::Idle));
    }

    /// `joinInputWork()`: waits for an insertion in flight.
    pub async fn join_input_work(&self) {
        let worker = {
            let mut state = self.inner.state.borrow_mut();
            if let Some(learn) = state.dictation_learn_check_task.take() {
                learn.abort();
            }
            state.dictation_worker_task.take()
        };
        if let Some(worker) = worker {
            let _ = worker.await;
        }
    }

    fn handle_partial_transcript(&self, text: &str) {
        (self.inner.hooks.set_transcript_preview)(text);
        {
            let mut overlay = self.inner.overlay.borrow_mut();
            overlay.voice_state = VoicePhase::Listening;
            overlay.set_task_bubble_text(Some(text.to_owned()));
        }
        self.status(text);
    }

    fn handle_detected_language(&self, identifier: Option<String>) {
        self.inner.state.borrow_mut().last_dictation_language_identifier = identifier.clone();
        if let Some(identifier) = identifier {
            self.status(&format!("Detected {}.", language_name(&identifier)));
        }
    }

    fn handle_realtime_voice_event(&self, event: RealtimeVoiceEvent) {
        match event {
            RealtimeVoiceEvent::TranscriptDelta(text) => {
                let buffer = {
                    let mut state = self.inner.state.borrow_mut();
                    if state.realtime_transcript_buffer.is_empty()
                        || !text.starts_with(&state.realtime_transcript_buffer)
                    {
                        state.realtime_transcript_buffer.push_str(&text);
                    } else {
                        state.realtime_transcript_buffer = text;
                    }
                    state.realtime_transcript_buffer.clone()
                };
                self.handle_partial_transcript(&buffer);
            }
            RealtimeVoiceEvent::TranscriptFinal(text) => {
                let is_final = !text.is_empty();
                let transcript = {
                    let mut state = self.inner.state.borrow_mut();
                    let buffer = std::mem::take(&mut state.realtime_transcript_buffer);
                    if text.is_empty() { buffer } else { text }
                };
                {
                    let mut state = self.inner.state.borrow_mut();
                    if state.realtime_command_dispatched || transcript.trim().is_empty() {
                        return;
                    }
                    let Some(id) = state.voice_invocation.id() else { return };
                    if !state.voice_invocation.claim(id) {
                        return;
                    }
                    state.realtime_command_dispatched = true;
                }
                self.route_transcript(&transcript, is_final);
            }
            RealtimeVoiceEvent::Error(message) => {
                let Some(session) = self.inner.state.borrow_mut().realtime_voice_session.take() else { return };
                session.stop();
                let input_open = {
                    let mut state = self.inner.state.borrow_mut();
                    state.realtime_transcript_buffer.clear();
                    state.voice_invocation.input_open()
                };
                if message == RealtimeVoiceError::EmptyInput.to_string() {
                    self.handle_dictation_failure(None);
                    self.status("I didn’t hear anything. Hold the shortcut to try again, or type your message.");
                } else if input_open {
                    self.status("Realtime voice failed; continuing with on-device dictation.");
                    self.begin_local_dictation();
                } else {
                    self.inner.state.borrow_mut().voice_invocation.cancel();
                    self.handle_dictation_failure(None);
                    self.status(
                        "Live voice stopped after you finished talking. Hold the shortcut to try again, or type your message.",
                    );
                }
                if !message.is_empty() {
                    (self.inner.hooks.set_transcript_preview)(&message);
                }
            }
            RealtimeVoiceEvent::AssistantTranscriptDelta(text, _) => {
                let mut overlay = self.inner.overlay.borrow_mut();
                overlay.voice_state = VoicePhase::Responding;
                overlay.set_task_bubble_text(Some(text));
            }
            RealtimeVoiceEvent::AssistantTranscriptFinal(text, _) => {
                {
                    let mut overlay = self.inner.overlay.borrow_mut();
                    overlay.voice_state = VoicePhase::Responding;
                    overlay.set_task_bubble_text(Some(text.clone()));
                }
                self.status(&text);
            }
            RealtimeVoiceEvent::ResponseStarted(_) => {
                self.set_voice(VoicePhase::Responding, None);
                self.status("Replying…");
            }
            RealtimeVoiceEvent::ResponseFinished(_) => {
                let mut overlay = self.inner.overlay.borrow_mut();
                overlay.voice_state = VoicePhase::Idle;
                overlay.buddy_state = BuddyState::Idle;
                overlay.expire_task_bubble(1.5, now());
            }
            RealtimeVoiceEvent::ResponseInterrupted(_)
            | RealtimeVoiceEvent::SpeechStarted
            | RealtimeVoiceEvent::SessionReady => {
                let input_open = self.inner.state.borrow().voice_invocation.input_open();
                let listening = self
                    .realtime_voice_session()
                    .is_some_and(|session| session.state() == RealtimeVoiceSessionState::Listening);
                if input_open && listening {
                    self.set_voice(VoicePhase::Listening, Some(BuddyState::Listening));
                    self.status(self.realtime_listening_status());
                }
            }
            RealtimeVoiceEvent::SpeechStopped | RealtimeVoiceEvent::Audio(..) | RealtimeVoiceEvent::Ignored => {}
        }
    }

    pub(super) fn handle_dictation_failure(&self, error: Option<&DictationError>) {
        self.inner.state.borrow_mut().voice_invocation.cancel();
        self.set_voice(VoicePhase::Idle, Some(BuddyState::Blocked));
        let message =
            error.map_or_else(|| "I couldn’t hear you. Type your message instead.".to_owned(), ToString::to_string);
        self.status(&message);
    }

    /// `bluetoothPrerollDelay(isBluetooth:)`: Bluetooth headphones drop the
    /// first moment of audio after a route switch.
    pub fn bluetooth_preroll_delay(is_bluetooth: bool) -> Duration {
        if is_bluetooth { Duration::from_millis(600) } else { Duration::ZERO }
    }

    /// `handleAudioRouteChange(_:)`: the default speaker changed to `device_name`.
    pub fn handle_audio_route_change(&self, device_name: &str) {
        if let Some(session) = self.realtime_voice_session() {
            session.refresh_audio_route();
        }
        if !self.is_speaking() {
            return;
        }
        let preroll = Self::bluetooth_preroll_delay((self.inner.output_route.borrow())().bluetooth);
        if preroll.is_zero() {
            self.announce_route_switch(device_name);
            return;
        }
        let weak = Rc::downgrade(&self.inner);
        let device_name = device_name.to_owned();
        let timer = tokio::task::spawn_local(async move {
            tokio::time::sleep(preroll).await;
            if let Some(controller) = controller(&weak) {
                controller.announce_route_switch(&device_name);
            }
        });
        self.inner.state.borrow_mut().timers.push(timer);
    }

    fn announce_route_switch(&self, device_name: &str) {
        if !self.is_speaking() {
            return;
        }
        let reply = self.inner.state.borrow().current_speech_text.clone();
        let route_message = format!("I switched the reply to {device_name}.");
        self.status(&format!("Audio moved to {device_name}."));
        self.speak(&route_message, false);
        let Some(reply) = reply else { return };
        let weak = Rc::downgrade(&self.inner);
        let timer = tokio::task::spawn_local(async move {
            tokio::time::sleep(Duration::from_millis(800)).await;
            let Some(controller) = controller(&weak) else { return };
            let current = controller.inner.state.borrow().current_speech_text.clone();
            if controller.is_speaking() && current.as_deref() == Some(route_message.as_str()) {
                controller.speak(&reply, false);
            }
        });
        self.inner.state.borrow_mut().timers.push(timer);
    }

    /// `handleMutedOutput()`: the speaker was muted mid-reply.
    pub fn handle_muted_output(&self) {
        let current = self.inner.state.borrow().current_speech_text.clone();
        let Some(current) = current.filter(|_| self.is_speaking()) else { return };
        self.copy_reply_to_clipboard(&current, "Audio output was muted; the reply is on your clipboard.");
    }

    pub fn update_push_to_talk_gesture(&self, gesture: crate::shortcuts::gesture::Gesture) {
        self.inner.push_to_talk.update(gesture);
    }

    pub fn update_wake_word_enabled(&self, enabled: bool) {
        let defaults = self.inner.environment.defaults.clone();
        preferences::WAKE_WORD_ENABLED.set(defaults.as_ref(), enabled);
        self.inner.state.borrow_mut().wake_word_failure_reported = false;
        if !enabled {
            self.stop_wake_word_listener();
            return;
        }
        let request = self.inner.request_dictation_permission.borrow().clone();
        let weak = Rc::downgrade(&self.inner);
        tokio::task::spawn_local(async move {
            let granted = request().await;
            let Some(controller) = controller(&weak) else { return };
            if !granted {
                preferences::WAKE_WORD_ENABLED.set(defaults.as_ref(), false);
                (controller.inner.hooks.wake_listening_changed)(false);
                controller.status("Wake word needs microphone and speech permission; the hotkey still works.");
                return;
            }
            controller.refresh_wake_word_listener();
        });
    }

    /// `refreshWakeWordListener()`: listens only while the wake word is on, Perry is idle and no live voice session runs.
    pub fn refresh_wake_word_listener(&self) {
        let defaults = self.inner.environment.defaults.as_ref();
        if !preferences::WAKE_WORD_ENABLED.get(defaults) || !(self.inner.hooks.session_is_idle)() {
            self.stop_wake_word_listener();
            return;
        }
        if self.realtime_voice_session().is_some_and(|session| session.state() != RealtimeVoiceSessionState::Idle) {
            self.stop_wake_word_listener();
            return;
        }
        if self.inner.environment.permissions.check_microphone() != PermissionStatus::Granted
            || !self.inner.environment.dictation.engine.supports_on_device()
        {
            preferences::WAKE_WORD_ENABLED.set(defaults, false);
            (self.inner.hooks.wake_listening_changed)(false);
            self.status("Wake word is off because microphone or speech permission is unavailable.");
            return;
        }
        self.inner.wake_word_listener.start();
    }

    fn stop_wake_word_listener(&self) {
        self.inner.wake_word_listener.stop();
        (self.inner.hooks.wake_listening_changed)(false);
    }

    fn handle_wake_heard(&self) {
        (self.inner.hooks.play_wake_cue)();
        self.set_voice(VoicePhase::Listening, None);
    }

    fn handle_wake_word(&self, command: &str) {
        (self.inner.hooks.wake_listening_changed)(false);
        self.set_voice(VoicePhase::Idle, None);
        let trimmed = command.trim();
        let idle = (self.inner.hooks.session_is_idle)();
        if idle && trimmed.is_empty() {
            (self.inner.hooks.wake_without_command)();
        }
        if !idle || trimmed.is_empty() {
            self.refresh_wake_word_listener();
            return;
        }
        (self.inner.hooks.wake)();
        (self.inner.hooks.dispatch)(Some(trimmed.to_owned()), None);
    }

    pub(super) fn wake_word_gate(&self) -> WakeWordGate {
        WakeWordGate::enabled(preferences::WAKE_WORD_ENABLED.get(self.inner.environment.defaults.as_ref()))
    }
}

/// What Perry says when Linux has no PipeWire or PulseAudio to record from: there is no
/// microphone permission to turn on there.
pub const NO_SOUND_SERVER: &str = "No sound server is running, so I can’t hear you. Start PipeWire or PulseAudio.";

/// Whether a denied microphone means Linux has no sound server rather than a refused permission.
pub fn no_sound_server(permissions: &dyn PermissionProbe) -> bool {
    matches!(permissions.platform(), PlatformPermissions::Linux(_))
        && permissions.check_microphone() == PermissionStatus::Denied
}

fn ensure_permission(permissions: &dyn PermissionProbe) -> bool {
    match permissions.check_microphone() {
        PermissionStatus::Granted => true,
        PermissionStatus::NotDetermined => permissions.request_microphone(),
        PermissionStatus::Denied => false,
    }
}

fn dictation_callbacks(weak: &Weak<Inner>) -> DictationCallbacks {
    fn invocation(weak: &Weak<Inner>) -> Option<Uuid> {
        weak.upgrade().and_then(|inner| inner.state.borrow().voice_invocation.id())
    }
    fn same(controller: &VoiceController, id: Uuid) -> bool {
        controller.inner.state.borrow().voice_invocation.id() == Some(id)
    }
    let transcript = |is_final| {
        let transcript = weak.clone();
        Box::new(move |text: String| {
            let Some(id) = invocation(&transcript) else { return };
            later(&transcript, move |controller| {
                if controller.inner.state.borrow_mut().voice_invocation.claim(id) {
                    controller.route_transcript(&text, is_final);
                }
            });
        })
    };
    let partial = weak.clone();
    let failure = weak.clone();
    let fallback = weak.clone();
    let language = weak.clone();
    DictationCallbacks {
        on_transcript: transcript(true),
        on_timeout_transcript: Some(transcript(false)),
        on_partial: Box::new(move |text| {
            let Some(id) = invocation(&partial) else { return };
            later(&partial, move |controller| {
                if same(&controller, id) {
                    controller.handle_partial_transcript(&text);
                }
            });
        }),
        on_failure: Box::new(move |error| {
            let Some(id) = invocation(&failure) else { return };
            later(&failure, move |controller| {
                if same(&controller, id) {
                    controller.handle_dictation_failure(Some(&error));
                }
            });
        }),
        on_fallback: Box::new(move || {
            let Some(id) = invocation(&fallback) else { return };
            later(&fallback, move |controller| {
                if same(&controller, id) {
                    controller.speak(
                        "Your usual microphone stopped responding, so I switched to the built-in microphone.",
                        false,
                    );
                }
            });
        }),
        on_language_detected: Box::new(move |identifier| {
            let Some(id) = invocation(&language) else { return };
            later(&language, move |controller| {
                if same(&controller, id) {
                    controller.handle_detected_language(identifier);
                }
            });
        }),
        ..DictationCallbacks::default()
    }
}

fn wake_word_callbacks(weak: &Weak<Inner>) -> WakeWordCallbacks {
    let wake = weak.clone();
    let heard = weak.clone();
    let failure = weak.clone();
    let started = weak.clone();
    WakeWordCallbacks {
        on_wake: Box::new(move |command| later(&wake, move |controller| controller.handle_wake_word(&command))),
        on_heard: Box::new(move || later(&heard, |controller| controller.handle_wake_heard())),
        on_failure: Box::new(move |reason| {
            later(&failure, move |controller| {
                if controller.inner.wake_word_listener.is_running() {
                    return;
                }
                (controller.inner.hooks.wake_listening_changed)(false);
                let enabled = preferences::WAKE_WORD_ENABLED.get(controller.inner.environment.defaults.as_ref());
                if !enabled || controller.inner.state.borrow().wake_word_failure_reported {
                    return;
                }
                controller.inner.state.borrow_mut().wake_word_failure_reported = true;
                controller.status(&format!("Wake word is unavailable: {reason}. Use the hotkey instead."));
            });
        }),
        on_started: Box::new(move || {
            if let Some(controller) = controller(&started) {
                controller.inner.state.borrow_mut().wake_word_failure_reported = false;
                (controller.inner.hooks.wake_listening_changed)(true);
            }
        }),
    }
}
