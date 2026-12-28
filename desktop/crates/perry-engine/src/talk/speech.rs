//! `App/Talk/TalkSpeech.swift`: how a talk turn hears and speaks, over the
//! dictation controller and the voice controller's speech.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_core::voice_configuration::DictationPreferences;
use perry_platform::{PermissionProbe, PermissionStatus};
use perry_voice::realtime::talk_voice::{TalkSpeechError, TalkSpeechInput, TalkSpeechOutput};
use perry_voice::stt::DictationError;
use tokio::sync::Notify;

use crate::voice::controller::VoiceController;
use crate::voice::dictation::{DictationAudio, DictationCallbacks, DictationController};

pub const PARTIAL_STABILITY: Duration = Duration::from_millis(200);
pub const UNCHANGED_SINCE_RELEASE: Duration = Duration::from_millis(600);

#[derive(Default)]
struct HeardState {
    latest_words: Vec<SpokenWord>,
    latest_transcript: String,
    is_final: bool,
    settled: bool,
    recording: bool,
    abandoned: bool,
}

struct Heard {
    state: RefCell<HeardState>,
    settled: Notify,
}

impl Heard {
    fn finish(&self, transcript: Option<String>, is_final: bool) {
        {
            let mut state = self.state.borrow_mut();
            if state.settled {
                return;
            }
            state.settled = true;
            state.recording = false;
            if let Some(transcript) = transcript.filter(|transcript| !transcript.is_empty()) {
                state.is_final = is_final;
                state.latest_transcript = transcript;
            }
        }
        self.settled.notify_waiters();
    }
}

/// `SFSpeechInput`: a talk turn heard by on-device dictation.
pub struct DictationSpeechInput {
    heard: Rc<Heard>,
    dictation: DictationController,
    permissions: Arc<dyn PermissionProbe>,
    pub preferences: RefCell<Box<dyn Fn() -> DictationPreferences>>,
    /// The microphone level, 0 to 1, about every 50 ms while recording, and 0 when it stops.
    pub level: LevelSink,
}

pub type LevelSink = Rc<RefCell<Box<dyn Fn(f64)>>>;

/// The click meter's scale: -60 dBFS to -10 dBFS as 0 to 1.
pub fn meter_level(rms: f64) -> f64 {
    ((20.0 * rms.max(1e-7).log10() + 60.0) / 50.0).clamp(0.0, 1.0)
}

impl DictationSpeechInput {
    pub fn new(audio: DictationAudio, permissions: Arc<dyn PermissionProbe>) -> Self {
        let heard = Rc::new(Heard { state: RefCell::default(), settled: Notify::new() });
        let transcript = Rc::downgrade(&heard);
        let timeout = transcript.clone();
        let partial = Rc::downgrade(&heard);
        let failure = Rc::downgrade(&heard);
        let words = Rc::downgrade(&heard);
        let level: LevelSink = Rc::new(RefCell::new(Box::new(|_| {})));
        let meter = level.clone();
        let metered_at = Cell::new(f64::NEG_INFINITY);
        let dictation = DictationController::new(
            Some(audio),
            DictationCallbacks {
                on_transcript: Box::new(move |text| {
                    if let Some(heard) = transcript.upgrade() {
                        heard.finish(Some(text), true);
                    }
                }),
                on_timeout_transcript: Some(Box::new(move |text| {
                    if let Some(heard) = timeout.upgrade() {
                        heard.finish(Some(text), false);
                    }
                })),
                on_partial: Box::new(move |text| {
                    if let Some(heard) = partial.upgrade() {
                        heard.state.borrow_mut().latest_transcript = text;
                    }
                }),
                on_failure: Box::new(move |_| {
                    if let Some(heard) = failure.upgrade() {
                        heard.finish(None, false);
                    }
                }),
                on_words: Box::new(move |spoken| {
                    if let Some(heard) = words.upgrade() {
                        heard.state.borrow_mut().latest_words = spoken;
                    }
                }),
                on_level: Box::new(move |time, rms| {
                    if time - metered_at.get() >= 0.05 {
                        metered_at.set(time);
                        (meter.borrow())(meter_level(rms));
                    }
                }),
                ..DictationCallbacks::default()
            },
        );
        Self {
            heard,
            dictation,
            permissions,
            preferences: RefCell::new(Box::new(DictationPreferences::default)),
            level,
        }
    }

    pub fn dictation(&self) -> &DictationController {
        &self.dictation
    }

    fn begin(&self) -> Result<(), DictationError> {
        {
            let mut state = self.heard.state.borrow_mut();
            state.latest_words.clear();
            state.latest_transcript.clear();
            state.is_final = false;
            state.settled = false;
        }
        let preferences = (self.preferences.borrow())();
        self.dictation.configure(&preferences);
        self.dictation.start()?;
        self.heard.state.borrow_mut().recording = true;
        Ok(())
    }

    fn snapshot(&self) -> (String, Vec<SpokenWord>) {
        let state = self.heard.state.borrow();
        (state.latest_transcript.clone(), state.latest_words.clone())
    }
}

#[async_trait(?Send)]
impl TalkSpeechInput for DictationSpeechInput {
    fn start_if_ready(&self) -> Result<bool, TalkSpeechError> {
        if self.permissions.check_microphone() != PermissionStatus::Granted {
            return Ok(false);
        }
        self.begin()?;
        Ok(true)
    }

    async fn start(&self) -> Result<(), TalkSpeechError> {
        if self.start_if_ready()? {
            return Ok(());
        }
        *self.heard.state.borrow_mut() = HeardState::default();
        let permissions = self.permissions.clone();
        let granted = tokio::task::spawn_blocking(move || permissions.request_microphone()).await.unwrap_or(false);
        if !granted {
            if crate::voice::controller::no_sound_server(self.permissions.as_ref()) {
                return Err(DictationError::Engine(crate::voice::controller::NO_SOUND_SERVER.into()).into());
            }
            return Err(DictationError::PermissionDenied.into());
        }
        if self.heard.state.borrow().abandoned {
            return Ok(());
        }
        Ok(self.begin()?)
    }

    async fn finalize(&self) -> (String, Vec<SpokenWord>) {
        let (settled, recording) = {
            let state = self.heard.state.borrow();
            (state.settled, state.recording)
        };
        if settled {
            return self.snapshot();
        }
        if !recording {
            self.heard.state.borrow_mut().abandoned = true;
            self.heard.finish(None, false);
            return self.snapshot();
        }
        let settled = self.heard.settled.notified();
        tokio::pin!(settled);
        settled.as_mut().enable();
        self.dictation.finish();
        (self.level.borrow())(0.0);
        let heard = Rc::downgrade(&self.heard);
        let dictation = self.dictation.clone();
        let stable_partial = tokio::task::spawn_local(async move {
            let mut previous =
                heard.upgrade().map(|heard| heard.state.borrow().latest_transcript.clone()).unwrap_or_default();
            let mut updated_since_release = false;
            let mut unchanged = Duration::ZERO;
            loop {
                tokio::time::sleep(PARTIAL_STABILITY).await;
                let Some(heard) = heard.upgrade() else { return };
                let current = {
                    let state = heard.state.borrow();
                    if state.settled {
                        return;
                    }
                    state.latest_transcript.clone()
                };
                if current != previous {
                    updated_since_release = true;
                    unchanged = Duration::ZERO;
                    previous = current;
                    continue;
                }
                unchanged += PARTIAL_STABILITY;
                if !current.is_empty() && (updated_since_release || unchanged >= UNCHANGED_SINCE_RELEASE) {
                    dictation.cancel();
                    heard.finish(Some(current), false);
                    return;
                }
            }
        });
        if !self.heard.state.borrow().settled {
            settled.await;
        }
        stable_partial.abort();
        self.snapshot()
    }

    fn has_final_transcript(&self) -> bool {
        self.heard.state.borrow().is_final
    }

    fn cancel(&self) {
        self.heard.state.borrow_mut().abandoned = true;
        self.dictation.cancel();
        (self.level.borrow())(0.0);
        self.heard.finish(None, false);
    }
}

/// `ScriptedSpeechInput`: a fixed transcript, one word every 0.4 s, for the lab.
pub struct ScriptedSpeechInput {
    transcript: String,
    words: RefCell<Vec<SpokenWord>>,
}

impl ScriptedSpeechInput {
    pub fn new(transcript: impl Into<String>) -> Self {
        Self { transcript: transcript.into(), words: RefCell::default() }
    }
}

#[async_trait(?Send)]
impl TalkSpeechInput for ScriptedSpeechInput {
    async fn start(&self) -> Result<(), TalkSpeechError> {
        *self.words.borrow_mut() = self
            .transcript
            .split(' ')
            .filter(|part| !part.is_empty())
            .enumerate()
            .map(|(index, part)| SpokenWord::new(part, index as f64 * 0.4, 0.35))
            .collect();
        Ok(())
    }

    async fn finalize(&self) -> (String, Vec<SpokenWord>) {
        (self.transcript.clone(), self.words.borrow().clone())
    }

    fn cancel(&self) {}
}

/// `SharedTalkOutput`: talk replies through the voice controller.
pub struct SharedTalkOutput {
    voice: VoiceController,
}

impl SharedTalkOutput {
    pub fn new(voice: VoiceController) -> Self {
        Self { voice }
    }
}

impl TalkSpeechOutput for SharedTalkOutput {
    fn is_speaking(&self) -> bool {
        self.voice.is_speaking()
    }

    fn speak(&self, sentence: &str) {
        self.voice.enqueue_speech(sentence);
    }

    fn shut_up(&self) {
        self.voice.shut_up();
    }

    fn prewarm(&self) {
        self.voice.warm_speech_for_expected_reply();
    }
}
