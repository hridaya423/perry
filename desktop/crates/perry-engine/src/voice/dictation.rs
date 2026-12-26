//! `App/DictationController.swift`: on-device dictation from microphone to
//! one final transcript. The microphone is open only between `start` and
//! `finish`, `cancel` or a failure; every engine callback is checked against
//! the capture's generation, so nothing late is delivered.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_core::voice_configuration::{DictationLanguageMode, DictationPreferences};
use perry_platform::audio_input::{AudioDevice, AudioFrames, AudioInput};
use perry_platform::language::LanguageDetector;
use perry_platform::speech_to_text::SpeechToText;
use perry_voice::language::{language_code, locale_identifier};
use perry_voice::mic::{self, MicCapture, rms};
use perry_voice::stt::session::{DictationRecognitionEvent, DictationRecognitionGate, RecognitionSession};
use perry_voice::stt::{DictationError, RecognitionRequest, make_on_device_request};
use tokio::task::JoinHandle;

pub const FINALIZATION_TIMEOUT: Duration = Duration::from_millis(2_500);
/// Audio kept for a replay in another language.
pub const MAXIMUM_BUFFERED_SECONDS: usize = 30;

/// The devices and engines dictation runs on. `supported_languages` are the
/// recognizer languages installed on this computer; `preferred_languages` are
/// the user's, most preferred first.
#[derive(Clone)]
pub struct DictationAudio {
    pub input: Arc<dyn AudioInput>,
    pub engine: Arc<dyn SpeechToText>,
    pub languages: Arc<dyn LanguageDetector>,
    pub supported_languages: Vec<String>,
    pub preferred_languages: Vec<String>,
}

pub struct DictationCallbacks {
    pub on_timeout_transcript: Option<Box<dyn Fn(String)>>,
    pub on_transcript: Box<dyn Fn(String)>,
    pub on_partial: Box<dyn Fn(String)>,
    pub on_level: Box<dyn Fn(f64, f64)>,
    pub on_failure: Box<dyn Fn(DictationError)>,
    pub on_fallback: Box<dyn Fn()>,
    pub on_language_detected: Box<dyn Fn(Option<String>)>,
    pub on_words: Box<dyn Fn(Vec<SpokenWord>)>,
}

impl Default for DictationCallbacks {
    fn default() -> Self {
        Self {
            on_timeout_transcript: None,
            on_transcript: Box::new(|_| {}),
            on_partial: Box::new(|_| {}),
            on_level: Box::new(|_, _| {}),
            on_failure: Box::new(|_| {}),
            on_fallback: Box::new(|| {}),
            on_language_detected: Box::new(|_| {}),
            on_words: Box::new(|_| {}),
        }
    }
}

struct State {
    mic: MicCapture,
    session: Option<Rc<RecognitionSession>>,
    gate: DictationRecognitionGate,
    language_mode: DictationLanguageMode,
    recognizer_locale: Option<String>,
    custom_words: Vec<String>,
    input_device_id: Option<u32>,
    fallback_attempted: bool,
    buffered: Vec<AudioFrames>,
    buffered_samples: usize,
    finish_timer: Option<JoinHandle<()>>,
    latest_partial: Option<String>,
    finalization_timeout: Duration,
    ends_at_pause: bool,
}

struct Inner {
    callbacks: DictationCallbacks,
    audio: Option<DictationAudio>,
    state: RefCell<State>,
}

/// Runs on the main actor.
#[derive(Clone)]
pub struct DictationController {
    inner: Rc<Inner>,
}

impl DictationController {
    pub fn new(audio: Option<DictationAudio>, callbacks: DictationCallbacks) -> Self {
        let recognizer_locale =
            audio.as_ref().and_then(|audio| make_recognizer(&DictationLanguageMode::Automatic, audio));
        Self {
            inner: Rc::new(Inner {
                callbacks,
                audio,
                state: RefCell::new(State {
                    mic: MicCapture::default(),
                    session: None,
                    gate: DictationRecognitionGate::default(),
                    language_mode: DictationLanguageMode::Automatic,
                    recognizer_locale,
                    custom_words: Vec::new(),
                    input_device_id: None,
                    fallback_attempted: false,
                    buffered: Vec::new(),
                    buffered_samples: 0,
                    finish_timer: None,
                    latest_partial: None,
                    finalization_timeout: FINALIZATION_TIMEOUT,
                    ends_at_pause: false,
                }),
            }),
        }
    }

    pub fn is_running(&self) -> bool {
        self.inner.state.borrow().mic.is_running()
    }

    pub fn gate(&self) -> DictationRecognitionGate {
        self.inner.state.borrow().gate.clone()
    }

    pub fn set_finalization_timeout(&self, timeout: Duration) {
        self.inner.state.borrow_mut().finalization_timeout = timeout;
    }

    /// Each pass ends at the first pause, for listeners that match whole utterances.
    pub fn set_ends_at_pause(&self, ends_at_pause: bool) {
        self.inner.state.borrow_mut().ends_at_pause = ends_at_pause;
    }

    pub fn configure(&self, preferences: &DictationPreferences) {
        if self.is_running() {
            return;
        }
        let locale = self.inner.audio.as_ref().and_then(|audio| make_recognizer(&preferences.language, audio));
        let mut state = self.inner.state.borrow_mut();
        state.language_mode = preferences.language.clone();
        state.custom_words = preferences.custom_words.clone();
        state.input_device_id = preferences.input_device_id;
        state.recognizer_locale = locale;
    }

    pub fn available_input_devices(&self) -> Vec<mic::DictationInputDevice> {
        self.inner.audio.as_ref().map(|audio| mic::available_input_devices(audio.input.as_ref())).unwrap_or_default()
    }

    /// `activeInputDeviceName()`.
    pub fn active_input_device_name(&self) -> String {
        let Some(audio) = &self.inner.audio else { return "microphone".into() };
        let chosen = self.inner.state.borrow().input_device_id;
        let device = match chosen {
            Some(number) => mic::device_with_number(audio.input.as_ref(), number),
            None => audio.input.default_device().or_else(|| mic::preferred_device(audio.input.as_ref())),
        };
        device.map(|device| device.name).filter(|name| !name.is_empty()).unwrap_or_else(|| "microphone".into())
    }

    pub fn start(&self) -> Result<(), DictationError> {
        if self.is_running() {
            return Ok(());
        }
        self.abort_recognition();
        {
            let mut state = self.inner.state.borrow_mut();
            state.gate.advance();
            state.fallback_attempted = false;
        }
        let Some(audio) = self.inner.audio.clone() else { return Err(DictationError::OnDeviceUnavailable) };
        if self.inner.state.borrow().recognizer_locale.is_none() || !audio.engine.supports_on_device() {
            return Err(DictationError::OnDeviceUnavailable);
        }
        let chosen = self.inner.state.borrow().input_device_id;
        let device = match chosen {
            Some(number) => match mic::device_with_number(audio.input.as_ref(), number) {
                Some(device) => Ok(Some(device)),
                None => Err(DictationError::DeviceUnavailable),
            },
            None => Ok(None),
        };
        let first = device.and_then(|device| self.start_capture(&audio, device.as_ref()));
        let Err(error) = first else { return Ok(()) };
        self.abort_recognition();
        let Some(fallback) = mic::preferred_device(audio.input.as_ref()) else { return Err(error) };
        self.inner.state.borrow_mut().fallback_attempted = true;
        match self.start_capture(&audio, Some(&fallback)) {
            Ok(()) => {
                (self.inner.callbacks.on_fallback)();
                Ok(())
            }
            Err(error) => {
                self.abort_recognition();
                Err(error)
            }
        }
    }

    pub fn finish(&self) {
        let session = {
            let mut state = self.inner.state.borrow_mut();
            state.gate.finish_input();
            if !state.mic.is_running() && state.session.is_none() {
                return;
            }
            state.mic.stop();
            state.session.clone()
        };
        if let Some(session) = session {
            session.end_audio();
        }
        self.schedule_finalization_timeout();
    }

    pub fn cancel(&self) {
        self.abort_recognition();
    }

    /// Opens a fixed-language recognition with no engine behind it, as the
    /// Swift tests' `beginRecognitionFixture()`, and returns its generation.
    #[doc(hidden)]
    pub fn begin_recognition_fixture(&self) -> i64 {
        self.cancel();
        let mut state = self.inner.state.borrow_mut();
        state.language_mode = DictationLanguageMode::Fixed { identifier: "en-US".into() };
        state.session = Some(Rc::new(RecognitionSession::detached()));
        state.gate.advance()
    }

    fn schedule_finalization_timeout(&self) {
        let (generation, timeout) = {
            let mut state = self.inner.state.borrow_mut();
            if let Some(timer) = state.finish_timer.take() {
                timer.abort();
            }
            (state.gate.generation(), state.finalization_timeout)
        };
        let weak = Rc::downgrade(&self.inner);
        let timer = tokio::task::spawn_local(async move {
            tokio::time::sleep(timeout).await;
            let Some(inner) = weak.upgrade() else { return };
            let controller = DictationController { inner };
            let partial = {
                let mut state = controller.inner.state.borrow_mut();
                if state.gate.generation() != generation {
                    return;
                }
                state.finish_timer = None;
                state.latest_partial.clone()
            };
            match partial {
                Some(partial) => controller.deliver_transcript(partial, generation, false),
                None => {
                    controller.abort_recognition();
                    (controller.inner.callbacks.on_failure)(DictationError::Unavailable);
                }
            }
        });
        self.inner.state.borrow_mut().finish_timer = Some(timer);
    }

    fn start_capture(&self, audio: &DictationAudio, device: Option<&AudioDevice>) -> Result<(), DictationError> {
        let (generation, request, locale) = {
            let state = self.inner.state.borrow();
            (
                state.gate.generation(),
                RecognitionRequest {
                    ends_at_pause: state.ends_at_pause,
                    ..make_on_device_request(audio.engine.supports_on_device(), &state.custom_words)?
                },
                state.recognizer_locale.clone(),
            )
        };
        let weak = Rc::downgrade(&self.inner);
        let session =
            Rc::new(RecognitionSession::start(audio.engine.as_ref(), &request, locale.as_deref(), move |event| {
                if let Some(inner) = weak.upgrade() {
                    DictationController { inner }.handle_recognition(event, generation, None);
                }
            })?);
        let feeding = Rc::downgrade(&session);
        let weak = Rc::downgrade(&self.inner);
        let mut mic = MicCapture::default();
        let started = mic.start(audio.input.as_ref(), device, move |frames| {
            let Some(inner) = weak.upgrade() else { return };
            let controller = DictationController { inner };
            controller.retain_audio(&frames);
            if let Some(session) = feeding.upgrade() {
                session.append(frames.clone());
            }
            (controller.inner.callbacks.on_level)(frames.timestamp, rms(&frames));
        });
        if let Err(error) = started {
            session.cancel();
            return Err(error);
        }
        let mut state = self.inner.state.borrow_mut();
        state.mic = mic;
        state.session = Some(session);
        Ok(())
    }

    fn recover_from_input_failure(&self) {
        let (input_open, fallback_attempted) = {
            let state = self.inner.state.borrow();
            (state.gate.input_open(), state.fallback_attempted)
        };
        if !input_open || fallback_attempted {
            self.abort_recognition();
            (self.inner.callbacks.on_failure)(DictationError::Unavailable);
            return;
        }
        self.abort_recognition();
        self.inner.state.borrow_mut().gate.advance();
        let Some(audio) = self.inner.audio.clone() else {
            self.abort_recognition();
            (self.inner.callbacks.on_failure)(DictationError::DeviceUnavailable);
            return;
        };
        let Some(fallback) = mic::preferred_device(audio.input.as_ref()) else {
            self.abort_recognition();
            (self.inner.callbacks.on_failure)(DictationError::DeviceUnavailable);
            return;
        };
        self.inner.state.borrow_mut().fallback_attempted = true;
        match self.start_capture(&audio, Some(&fallback)) {
            Ok(()) => (self.inner.callbacks.on_fallback)(),
            Err(error) => {
                (self.inner.callbacks.on_failure)(error);
                self.abort_recognition();
            }
        }
    }

    /// `handleRecognition(_:generation:reroutedTo:)`.
    pub fn handle_recognition(&self, event: DictationRecognitionEvent, generation: i64, rerouted_to: Option<&str>) {
        if !self.inner.state.borrow().gate.accepts(generation) {
            return;
        }
        match event {
            DictationRecognitionEvent::Transcript { text, is_final: true, words } => {
                (self.inner.callbacks.on_words)(words);
                if text.is_empty() {
                    self.abort_recognition();
                    (self.inner.callbacks.on_failure)(DictationError::Unavailable);
                    return;
                }
                let detected = match rerouted_to {
                    Some(rerouted) => Some(rerouted.to_owned()),
                    None => self.detect_language(&text),
                };
                (self.inner.callbacks.on_language_detected)(detected.clone());
                if rerouted_to.is_none()
                    && let Some(detected) = detected
                    && self.should_reroute(&detected)
                {
                    if let Err(error) = self.reroute_recognition(&detected) {
                        self.abort_recognition();
                        (self.inner.callbacks.on_failure)(error);
                    }
                    return;
                }
                self.deliver_transcript(text, generation, true);
            }
            DictationRecognitionEvent::Transcript { text, is_final: false, words } => {
                (self.inner.callbacks.on_words)(words);
                if !text.is_empty() {
                    self.inner.state.borrow_mut().latest_partial = Some(text.clone());
                    (self.inner.callbacks.on_partial)(text);
                }
            }
            DictationRecognitionEvent::Failure(error) => {
                if rerouted_to.is_none() {
                    self.recover_from_input_failure();
                } else {
                    self.abort_recognition();
                    (self.inner.callbacks.on_failure)(error);
                }
            }
        }
    }

    fn detect_language(&self, transcript: &str) -> Option<String> {
        if self.inner.state.borrow().language_mode != DictationLanguageMode::Automatic {
            return None;
        }
        let audio = self.inner.audio.as_ref()?;
        locale_identifier(audio.languages.as_ref(), transcript, &audio.supported_languages)
    }

    fn should_reroute(&self, detected: &str) -> bool {
        let state = self.inner.state.borrow();
        let (Some(active), Some(detected)) =
            (state.recognizer_locale.as_deref().and_then(language_code), language_code(detected))
        else {
            return false;
        };
        active != detected
    }

    fn reroute_recognition(&self, identifier: &str) -> Result<(), DictationError> {
        let audio = self.inner.audio.clone().ok_or(DictationError::Unavailable)?;
        let wanted = language_code(identifier).unwrap_or_default();
        let locale = audio
            .supported_languages
            .iter()
            .find(|candidate| {
                candidate.eq_ignore_ascii_case(identifier)
                    || language_code(candidate).as_deref() == Some(wanted.as_str())
            })
            .cloned()
            .ok_or(DictationError::Unavailable)?;
        let request = {
            let state = self.inner.state.borrow();
            RecognitionRequest {
                ends_at_pause: state.ends_at_pause,
                ..make_on_device_request(audio.engine.supports_on_device(), &state.custom_words)?
            }
        };
        let replay = self.inner.state.borrow().buffered.clone();
        if replay.is_empty() {
            return Err(DictationError::Unavailable);
        }
        let generation = {
            let mut state = self.inner.state.borrow_mut();
            if let Some(session) = state.session.take() {
                session.cancel();
            }
            state.latest_partial = None;
            state.recognizer_locale = Some(locale.clone());
            let generation = state.gate.advance();
            state.gate.finish_input();
            generation
        };
        let weak = Rc::downgrade(&self.inner);
        let rerouted = identifier.to_owned();
        let session = RecognitionSession::start(audio.engine.as_ref(), &request, Some(&locale), move |event| {
            if let Some(inner) = weak.upgrade() {
                DictationController { inner }.handle_recognition(event, generation, Some(&rerouted));
            }
        })?;
        for frames in replay {
            session.append(frames);
        }
        session.end_audio();
        self.inner.state.borrow_mut().session = Some(Rc::new(session));
        self.schedule_finalization_timeout();
        Ok(())
    }

    fn deliver_transcript(&self, transcript: String, generation: i64, is_final: bool) {
        {
            let mut state = self.inner.state.borrow_mut();
            if !state.gate.claim(generation) {
                return;
            }
            if let Some(timer) = state.finish_timer.take() {
                timer.abort();
            }
        }
        let callbacks = &self.inner.callbacks;
        if !is_final && let Some(timeout) = &callbacks.on_timeout_transcript {
            timeout(transcript);
        } else {
            (callbacks.on_transcript)(transcript);
        }
        self.abort_recognition();
    }

    fn abort_recognition(&self) {
        let (session, timer) = {
            let mut state = self.inner.state.borrow_mut();
            state.gate.invalidate();
            state.mic.stop();
            state.latest_partial = None;
            state.buffered.clear();
            state.buffered_samples = 0;
            (state.session.take(), state.finish_timer.take())
        };
        if let Some(timer) = timer {
            timer.abort();
        }
        if let Some(session) = session {
            session.cancel();
        }
    }

    fn retain_audio(&self, frames: &AudioFrames) {
        let mut state = self.inner.state.borrow_mut();
        let limit =
            MAXIMUM_BUFFERED_SECONDS * frames.format.sample_rate as usize * usize::from(frames.format.channels.max(1));
        if state.buffered_samples + frames.samples.len() > limit {
            return;
        }
        state.buffered_samples += frames.samples.len();
        state.buffered.push(frames.clone());
    }
}

/// `makeRecognizer(for:)`: the recognizer language for a mode.
pub fn make_recognizer(mode: &DictationLanguageMode, audio: &DictationAudio) -> Option<String> {
    let supported = &audio.supported_languages;
    match mode {
        DictationLanguageMode::Fixed { identifier } => {
            supported.iter().find(|candidate| candidate.eq_ignore_ascii_case(identifier)).cloned()
        }
        DictationLanguageMode::Automatic => {
            for identifier in audio.preferred_languages.iter().map(String::as_str).chain(["en-US"]) {
                if let Some(found) = supported.iter().find(|candidate| candidate.eq_ignore_ascii_case(identifier)) {
                    return Some(found.clone());
                }
                if let Some(code) = language_code(identifier)
                    && let Some(found) =
                        supported.iter().find(|candidate| language_code(candidate).as_deref() == Some(code.as_str()))
                {
                    return Some(found.clone());
                }
            }
            supported.first().cloned()
        }
    }
}

const LANGUAGE_NAMES: [(&str, &str); 24] = [
    ("ar", "Arabic"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("de", "German"),
    ("el", "Greek"),
    ("en", "English"),
    ("es", "Spanish"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("nb", "Norwegian Bokmål"),
    ("nl", "Dutch"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ru", "Russian"),
    ("sv", "Swedish"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("zh", "Chinese"),
];

/// `languageName(for:)`: the language's English name with the region code,
/// or the identifier itself for a language not in the table.
pub fn language_name(identifier: &str) -> String {
    let Some(code) = language_code(identifier) else { return identifier.into() };
    let Some((_, name)) = LANGUAGE_NAMES.iter().find(|(known, _)| *known == code) else {
        return identifier.into();
    };
    match identifier.split(['-', '_']).nth(1) {
        Some(region) => format!("{name} ({})", region.to_uppercase()),
        None => (*name).into(),
    }
}
