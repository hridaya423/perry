use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_core::keychain_store::KeychainStore;
use tokio::sync::oneshot;

use super::models::{RealtimeVoiceConfiguration, RealtimeVoiceEvent, RealtimeVoiceSessionState};
use super::pipeline::RealtimeVoiceTransport;
use super::provider::{Billing, RealtimeProvider, RealtimeVoicePreferences};
use super::session::{RealtimeAudio, RealtimeVoiceSession};

pub type TalkSpeechError = Box<dyn std::error::Error>;

/// Speech in for a Talk turn (`App/Talk/TalkSpeech.swift:8-17`).
#[async_trait(?Send)]
pub trait TalkSpeechInput {
    fn start_if_ready(&self) -> Result<bool, TalkSpeechError> {
        Ok(false)
    }
    async fn start(&self) -> Result<(), TalkSpeechError>;
    async fn finalize(&self) -> (String, Vec<SpokenWord>);
    /// True only when finalize returned a recognizer final for this capture.
    fn has_final_transcript(&self) -> bool {
        false
    }
    fn cancel(&self);
}

/// Speech out for a Talk reply (`App/Talk/TalkSpeech.swift:19-24`).
pub trait TalkSpeechOutput {
    fn is_speaking(&self) -> bool;
    fn speak(&self, sentence: &str);
    fn shut_up(&self);
    /// Gets ready for a reply that is expected soon.
    fn prewarm(&self) {}
}

const INSTRUCTIONS: &str = "You are Perry's voice. Repeat each message you receive verbatim in natural speech — no preamble, no extra words, no answers.";
const LISTENING_POLL: Duration = Duration::from_millis(40);

pub type TransportFactory = Rc<dyn Fn() -> Rc<dyn RealtimeVoiceTransport>>;

struct VoiceInner {
    input: Rc<RealtimeTalkInput>,
    output: Rc<RealtimeTalkOutput>,
    connect_budget: Duration,
    make_session: Box<dyn Fn() -> RealtimeVoiceSession>,
    session: RefCell<RealtimeVoiceSession>,
}

/// Talk's voice through a realtime provider: it transcribes turns and speaks
/// Perry's sentences verbatim, falling back to the given speech engines when
/// the connection cannot listen.
#[derive(Clone)]
pub struct RealtimeTalkVoice {
    inner: Rc<VoiceInner>,
}

pub struct RealtimeTalkVoiceOptions {
    pub make_transport: Option<TransportFactory>,
    pub fallback_input: Rc<dyn TalkSpeechInput>,
    pub fallback_output: Option<Rc<dyn TalkSpeechOutput>>,
    pub connect_budget: Duration,
    pub finalize_budget: Duration,
}

impl RealtimeTalkVoiceOptions {
    pub fn new(fallback_input: Rc<dyn TalkSpeechInput>) -> Self {
        Self {
            make_transport: None,
            fallback_input,
            fallback_output: None,
            connect_budget: Duration::from_secs(2),
            finalize_budget: Duration::from_secs(5),
        }
    }
}

impl RealtimeTalkVoice {
    pub fn new(
        configuration: &RealtimeVoiceConfiguration,
        api_key: impl Into<String>,
        audio: RealtimeAudio,
        options: RealtimeTalkVoiceOptions,
    ) -> Self {
        let api_key = api_key.into();
        let input = Rc::new(RealtimeTalkInput::new(options.fallback_input));
        input.finalize_budget.set(options.finalize_budget);
        let output = Rc::new(RealtimeTalkOutput::new(options.fallback_output));
        let talk_configuration = configuration.clone().instructions(INSTRUCTIONS);
        let weak_input = Rc::downgrade(&input);
        let weak_output = Rc::downgrade(&output);
        let make_transport = options.make_transport;
        let make_session = Box::new(move || {
            let weak_input = weak_input.clone();
            let weak_output = weak_output.clone();
            RealtimeVoiceSession::new(
                talk_configuration.clone(),
                api_key.clone(),
                audio.clone(),
                make_transport.as_ref().map(|make| make()),
                move |event| {
                    if let Some(input) = weak_input.upgrade() {
                        input.handle(&event);
                    }
                    if let Some(output) = weak_output.upgrade() {
                        output.handle(&event);
                    }
                },
            )
        });
        let session = make_session();
        let inner = Rc::new(VoiceInner {
            input: input.clone(),
            output: output.clone(),
            connect_budget: options.connect_budget,
            make_session,
            session: RefCell::new(session),
        });
        *input.voice.borrow_mut() = Rc::downgrade(&inner);
        *output.voice.borrow_mut() = Rc::downgrade(&inner);
        let weak_input = Rc::downgrade(&input);
        *output.is_realtime_active.borrow_mut() =
            Box::new(move || weak_input.upgrade().is_some_and(|input| input.is_using_realtime()));
        Self { inner }
    }

    /// The configured provider's voice, or `None` with no provider, endpoint
    /// or key. A key migration changes `preferences.provider`, which the
    /// engine then stores.
    pub fn configured(
        keychain: &KeychainStore,
        preferences: &mut RealtimeVoicePreferences,
        audio: RealtimeAudio,
        options: RealtimeTalkVoiceOptions,
    ) -> Option<Self> {
        let provider = RealtimeProvider::current(preferences)?;
        let configuration = provider.configuration(preferences)?;
        let api_key = provider.api_key(keychain, preferences).ok().flatten().filter(|key| !key.is_empty())?;
        Some(Self::new(&configuration, api_key, audio, options))
    }

    pub fn input(&self) -> Rc<RealtimeTalkInput> {
        self.inner.input.clone()
    }

    pub fn output(&self) -> Rc<RealtimeTalkOutput> {
        self.inner.output.clone()
    }

    pub fn session(&self) -> RealtimeVoiceSession {
        self.inner.session.borrow().clone()
    }

    /// Connects ahead of the first turn, only for providers that bill per
    /// token. The microphone stays closed until a turn begins.
    pub fn warm_up(&self) {
        if RealtimeProvider::new(self.session().configuration().provider).billing != Billing::PerToken {
            return;
        }
        ensure_session(&self.inner).start_without_input();
    }

    pub async fn ensure_listening(&self) -> bool {
        ensure_listening(&self.inner).await
    }
}

fn ensure_session(inner: &VoiceInner) -> RealtimeVoiceSession {
    let replace = {
        let session = inner.session.borrow();
        session.is_shut_down() || matches!(session.state(), RealtimeVoiceSessionState::Failed(_))
    };
    if replace {
        *inner.session.borrow_mut() = (inner.make_session)();
    }
    inner.session.borrow().clone()
}

async fn ensure_listening(inner: &VoiceInner) -> bool {
    let session = ensure_session(inner);
    if session.state() == RealtimeVoiceSessionState::Idle {
        session.start_without_input();
    }
    let deadline = Instant::now() + inner.connect_budget;
    while session.state() == RealtimeVoiceSessionState::Connecting && Instant::now() < deadline {
        tokio::time::sleep(LISTENING_POLL).await;
    }
    session.state() == RealtimeVoiceSessionState::Listening
}

pub struct RealtimeTalkInput {
    fallback: Rc<dyn TalkSpeechInput>,
    voice: RefCell<Weak<VoiceInner>>,
    finalize_budget: Cell<Duration>,
    began_at: Cell<Instant>,
    ended_at: Cell<Option<Instant>>,
    final_transcript: RefCell<String>,
    settled: Cell<bool>,
    finalization: RefCell<Option<oneshot::Sender<()>>>,
    is_using_realtime: Cell<bool>,
}

impl RealtimeTalkInput {
    fn new(fallback: Rc<dyn TalkSpeechInput>) -> Self {
        Self {
            fallback,
            voice: RefCell::new(Weak::new()),
            finalize_budget: Cell::new(Duration::from_secs(5)),
            began_at: Cell::new(Instant::now()),
            ended_at: Cell::new(None),
            final_transcript: RefCell::default(),
            settled: Cell::new(false),
            finalization: RefCell::new(None),
            is_using_realtime: Cell::new(false),
        }
    }

    pub fn is_using_realtime(&self) -> bool {
        self.is_using_realtime.get()
    }

    pub fn set_finalize_budget(&self, budget: Duration) {
        self.finalize_budget.set(budget);
    }

    fn voice(&self) -> Option<Rc<VoiceInner>> {
        self.voice.borrow().upgrade()
    }

    pub fn handle(&self, event: &RealtimeVoiceEvent) {
        match event {
            RealtimeVoiceEvent::TranscriptFinal(text) => self.finish(Some(text)),
            RealtimeVoiceEvent::Error(_) => self.finish(None),
            _ => {}
        }
    }

    fn begin(&self) {
        self.began_at.set(Instant::now());
        self.ended_at.set(None);
        self.final_transcript.borrow_mut().clear();
        self.settled.set(false);
        self.is_using_realtime.set(true);
    }

    fn finish(&self, transcript: Option<&str>) {
        if self.settled.get() {
            return;
        }
        self.settled.set(true);
        if let Some(transcript) = transcript.filter(|text| !text.is_empty()) {
            *self.final_transcript.borrow_mut() = transcript.to_owned();
        }
        if let Some(finalization) = self.finalization.borrow_mut().take() {
            let _ = finalization.send(());
        }
    }

    fn words(&self, transcript: &str) -> Vec<SpokenWord> {
        let parts: Vec<&str> = transcript.split(' ').filter(|part| !part.is_empty()).collect();
        if parts.is_empty() {
            return Vec::new();
        }
        let end = self.ended_at.get().unwrap_or_else(Instant::now);
        let span = end.saturating_duration_since(self.began_at.get()).as_secs_f64().max(0.25);
        let step = span / parts.len() as f64;
        parts.iter().enumerate().map(|(index, part)| SpokenWord::new(*part, index as f64 * step, step)).collect()
    }
}

#[async_trait(?Send)]
impl TalkSpeechInput for RealtimeTalkInput {
    fn start_if_ready(&self) -> Result<bool, TalkSpeechError> {
        let Some(session) = self.voice().map(|voice| voice.session.borrow().clone()) else { return Ok(false) };
        if session.state() != RealtimeVoiceSessionState::Listening {
            return Ok(false);
        }
        self.begin();
        session.begin_input();
        Ok(true)
    }

    async fn start(&self) -> Result<(), TalkSpeechError> {
        if self.start_if_ready()? {
            return Ok(());
        }
        let listening = match self.voice() {
            Some(voice) => ensure_listening(&voice).await,
            None => false,
        };
        let session = self.voice().filter(|_| listening).map(|voice| voice.session.borrow().clone());
        let Some(session) = session else {
            self.is_using_realtime.set(false);
            return self.fallback.start().await;
        };
        self.begin();
        session.begin_input();
        Ok(())
    }

    async fn finalize(&self) -> (String, Vec<SpokenWord>) {
        let session = self.voice().map(|voice| voice.session.borrow().clone());
        let Some(session) = session.filter(|_| self.is_using_realtime.get()) else {
            return self.fallback.finalize().await;
        };
        self.ended_at.set(Some(Instant::now()));
        if !self.settled.get() {
            if session.has_pending_input_audio() {
                session.finish_input_transcribing();
            } else {
                session.discard_input();
                self.finish(None);
            }
            if !self.settled.get() {
                let (sender, receiver) = oneshot::channel();
                *self.finalization.borrow_mut() = Some(sender);
                if tokio::time::timeout(self.finalize_budget.get(), receiver).await.is_err() {
                    self.finish(None);
                }
            }
        }
        let transcript = self.final_transcript.borrow().clone();
        let words = self.words(&transcript);
        (transcript, words)
    }

    fn has_final_transcript(&self) -> bool {
        if self.is_using_realtime.get() {
            !self.final_transcript.borrow().is_empty()
        } else {
            self.fallback.has_final_transcript()
        }
    }

    fn cancel(&self) {
        if self.is_using_realtime.get() {
            if let Some(voice) = self.voice() {
                let session = voice.session.borrow().clone();
                session.discard_input();
            }
        } else {
            self.fallback.cancel();
        }
        self.is_using_realtime.set(false);
        self.final_transcript.borrow_mut().clear();
        self.finish(None);
    }
}

pub struct RealtimeTalkOutput {
    fallback: Rc<dyn TalkSpeechOutput>,
    voice: RefCell<Weak<VoiceInner>>,
    is_realtime_active: RefCell<Box<dyn Fn() -> bool>>,
    queued: RefCell<VecDeque<String>>,
    awaiting_response: Cell<bool>,
}

impl RealtimeTalkOutput {
    fn new(fallback: Option<Rc<dyn TalkSpeechOutput>>) -> Self {
        Self {
            fallback: fallback.unwrap_or_else(|| Rc::new(SilentTalkOutput)),
            voice: RefCell::new(Weak::new()),
            is_realtime_active: RefCell::new(Box::new(|| false)),
            queued: RefCell::default(),
            awaiting_response: Cell::new(false),
        }
    }

    pub fn is_realtime_active(&self) -> bool {
        (self.is_realtime_active.borrow())()
    }

    fn session(&self) -> Option<RealtimeVoiceSession> {
        self.voice.borrow().upgrade().map(|voice| voice.session.borrow().clone())
    }

    pub fn handle(&self, event: &RealtimeVoiceEvent) {
        match event {
            RealtimeVoiceEvent::ResponseFinished(_) => {
                self.awaiting_response.set(false);
                while !self.awaiting_response.get() {
                    let Some(sentence) = self.queued.borrow_mut().pop_front() else { break };
                    self.send(&sentence);
                }
            }
            RealtimeVoiceEvent::ResponseInterrupted(_) | RealtimeVoiceEvent::Error(_) => {
                self.awaiting_response.set(false);
                self.queued.borrow_mut().clear();
            }
            _ => {}
        }
    }

    fn send(&self, sentence: &str) {
        let sent = self.session().is_some_and(|session| session.speak_text(sentence, false));
        self.awaiting_response.set(sent);
    }
}

impl TalkSpeechOutput for RealtimeTalkOutput {
    fn is_speaking(&self) -> bool {
        if !self.is_realtime_active() {
            return self.fallback.is_speaking();
        }
        let Some(session) = self.session() else { return false };
        match session.state() {
            RealtimeVoiceSessionState::Responding => true,
            RealtimeVoiceSessionState::Listening | RealtimeVoiceSessionState::Connecting => {
                self.awaiting_response.get() || !self.queued.borrow().is_empty()
            }
            RealtimeVoiceSessionState::Idle | RealtimeVoiceSessionState::Failed(_) => false,
        }
    }

    fn speak(&self, sentence: &str) {
        if !self.is_realtime_active() {
            self.fallback.speak(sentence);
            return;
        }
        if self.awaiting_response.get() {
            self.queued.borrow_mut().push_back(sentence.to_owned());
        } else {
            self.send(sentence);
        }
    }

    fn shut_up(&self) {
        self.queued.borrow_mut().clear();
        self.awaiting_response.set(false);
        if let Some(session) = self.session() {
            session.cancel_current_response();
        }
        self.fallback.shut_up();
    }
}

struct SilentTalkOutput;

impl TalkSpeechOutput for SilentTalkOutput {
    fn is_speaking(&self) -> bool {
        false
    }

    fn speak(&self, _sentence: &str) {}

    fn shut_up(&self) {}
}

pub struct TalkSpeechOutputRouter {
    realtime: Box<dyn Fn() -> Option<Rc<RealtimeTalkOutput>>>,
    fallback: Rc<dyn TalkSpeechOutput>,
}

impl TalkSpeechOutputRouter {
    pub fn new(
        realtime: impl Fn() -> Option<Rc<RealtimeTalkOutput>> + 'static,
        fallback: Rc<dyn TalkSpeechOutput>,
    ) -> Self {
        Self { realtime: Box::new(realtime), fallback }
    }
}

impl TalkSpeechOutput for TalkSpeechOutputRouter {
    fn prewarm(&self) {
        if !(self.realtime)().is_some_and(|realtime| realtime.is_realtime_active()) {
            self.fallback.prewarm();
        }
    }

    fn is_speaking(&self) -> bool {
        (self.realtime)().is_some_and(|realtime| realtime.is_speaking()) || self.fallback.is_speaking()
    }

    fn speak(&self, sentence: &str) {
        match (self.realtime)().filter(|realtime| realtime.is_realtime_active()) {
            Some(realtime) => realtime.speak(sentence),
            None => self.fallback.speak(sentence),
        }
    }

    fn shut_up(&self) {
        if let Some(realtime) = (self.realtime)() {
            realtime.shut_up();
        }
        self.fallback.shut_up();
    }
}
