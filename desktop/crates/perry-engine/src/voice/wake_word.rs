//! `App/WakeWordListener.swift`: "Hey Perry", heard on the device while the
//! user has the wake word on and Perry is idle.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use perry_core::end_of_turn_detector::{EndOfTurnDetector, Event, Parameters};
use perry_guide::wake_word_gate::WakeWordGate;
use perry_platform::audio_input::AudioInput;
use perry_platform::speech_to_text::SpeechToText;
use perry_voice::mic::{MicCapture, rms};
use perry_voice::stt::session::{DictationRecognitionEvent, RecognitionSession};
use perry_voice::stt::{DictationError, RecognitionRequest, make_on_device_request};
use tokio::task::JoinHandle;

/// The wake word is recognized in this language only.
pub const WAKE_WORD_LANGUAGE: &str = "en-US";
pub const RESTART_DELAY: Duration = Duration::from_millis(150);

/// `WakeWordMatcher`: finds the phrase in a transcript, then waits for the
/// end of the sentence before handing over what followed it.
#[derive(Debug, Clone, Default)]
pub struct WakeWordMatcher {
    recent: Vec<f64>,
    capture: Option<(EndOfTurnDetector, String)>,
}

impl WakeWordMatcher {
    pub fn tap(&mut self, rms: f64) -> bool {
        if self.capture.is_none() {
            self.record(rms);
        }
        self.capture.is_some()
    }

    pub fn inspect(&mut self, transcript: &str, now: f64) -> bool {
        if let Some((detector, command)) = self.capture.as_mut() {
            *command = Self::remainder(transcript);
            let _ = detector.transcript(now, command, 0.0);
            return false;
        }
        if WakeWordGate::enabled(true).match_in_transcript(transcript).is_none() {
            return false;
        }
        let command = Self::remainder(transcript);
        let mut detector = EndOfTurnDetector::new(now, self.floor(), Parameters::default());
        if !command.is_empty() {
            let _ = detector.transcript(now, &command, 0.0);
        }
        self.capture = Some((detector, command));
        true
    }

    pub fn hear(&mut self, rms: f64, time: f64) -> Option<String> {
        let Some((detector, _)) = self.capture.as_mut() else {
            self.record(rms);
            return None;
        };
        match detector.frame(time, rms) {
            Some(Event::Commit(_) | Event::Abort(_)) => self.capture.take().map(|(_, command)| command),
            _ => None,
        }
    }

    pub fn take_command(&mut self) -> Option<String> {
        self.capture.take().map(|(_, command)| command)
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The transcript after the wake phrase's words, spacing kept as spoken.
    pub fn remainder(transcript: &str) -> String {
        let phrase_words = WakeWordGate::DEFAULT_PHRASE.split(' ').count();
        transcript.split_whitespace().skip(phrase_words).collect::<Vec<_>>().join(" ")
    }

    fn floor(&self) -> Option<f64> {
        if self.recent.is_empty() {
            return None;
        }
        let mut sorted = self.recent.clone();
        sorted.sort_by(f64::total_cmp);
        Some(sorted[sorted.len() / 5])
    }

    fn record(&mut self, rms: f64) {
        self.recent.push(rms);
        if self.recent.len() > 75 {
            let excess = self.recent.len() - 75;
            self.recent.drain(..excess);
        }
    }
}

type BeginListening = Rc<dyn Fn() -> Result<(), String>>;

#[derive(Default)]
struct State {
    wants_to_listen: bool,
    generation: u64,
    active_generation: Option<u64>,
    pending_restart_generation: Option<u64>,
    retry_chain: u64,
    matcher: WakeWordMatcher,
    last_frame_time: f64,
    mic: MicCapture,
    session: Option<Rc<RecognitionSession>>,
    timers: Vec<JoinHandle<()>>,
}

struct Inner {
    on_wake: Box<dyn Fn(String)>,
    on_heard: Box<dyn Fn()>,
    on_failure: Box<dyn Fn(String)>,
    on_started: Box<dyn Fn()>,
    audio: Option<(Arc<dyn AudioInput>, Arc<dyn SpeechToText>)>,
    state: RefCell<State>,
    retry_delays: RefCell<Vec<Duration>>,
    begin_listening: RefCell<Option<BeginListening>>,
}

/// Runs on the main actor.
#[derive(Clone)]
pub struct WakeWordListener {
    inner: Rc<Inner>,
}

pub struct WakeWordCallbacks {
    pub on_wake: Box<dyn Fn(String)>,
    pub on_heard: Box<dyn Fn()>,
    pub on_failure: Box<dyn Fn(String)>,
    pub on_started: Box<dyn Fn()>,
}

impl Default for WakeWordCallbacks {
    fn default() -> Self {
        Self {
            on_wake: Box::new(|_| {}),
            on_heard: Box::new(|| {}),
            on_failure: Box::new(|_| {}),
            on_started: Box::new(|| {}),
        }
    }
}

impl WakeWordListener {
    pub fn new(audio: Option<(Arc<dyn AudioInput>, Arc<dyn SpeechToText>)>, callbacks: WakeWordCallbacks) -> Self {
        Self {
            inner: Rc::new(Inner {
                on_wake: callbacks.on_wake,
                on_heard: callbacks.on_heard,
                on_failure: callbacks.on_failure,
                on_started: callbacks.on_started,
                audio,
                state: RefCell::default(),
                retry_delays: RefCell::new(vec![
                    Duration::from_millis(500),
                    Duration::from_millis(1500),
                    Duration::from_secs(3),
                ]),
                begin_listening: RefCell::new(None),
            }),
        }
    }

    pub fn set_retry_delays(&self, delays: Vec<Duration>) {
        *self.inner.retry_delays.borrow_mut() = delays;
    }

    /// Replaces how listening starts, for tests, as Swift's `beginListening`.
    pub fn set_begin_listening(&self, begin: impl Fn() -> Result<(), String> + 'static) {
        *self.inner.begin_listening.borrow_mut() = Some(Rc::new(begin));
    }

    pub fn start(&self) {
        self.inner.state.borrow_mut().wants_to_listen = true;
        if self.is_running() {
            return;
        }
        self.inner.state.borrow_mut().pending_restart_generation = None;
        self.listen_afresh();
    }

    pub fn stop(&self) {
        {
            let mut state = self.inner.state.borrow_mut();
            state.wants_to_listen = false;
            state.retry_chain = state.retry_chain.wrapping_add(1);
            for timer in state.timers.drain(..) {
                timer.abort();
            }
        }
        self.stop_engine();
    }

    pub fn is_running(&self) -> bool {
        let state = self.inner.state.borrow();
        state.active_generation.is_some() || state.mic.is_running() || state.session.is_some()
    }

    /// Whether the microphone is open for the wake word right now.
    pub fn microphone_open(&self) -> bool {
        self.inner.state.borrow().mic.is_running()
    }

    fn start_listening(&self) -> Result<(), String> {
        let generation = {
            let mut state = self.inner.state.borrow_mut();
            state.generation = state.generation.wrapping_add(1);
            state.active_generation = Some(state.generation);
            state.generation
        };
        let Some((input, engine)) = self.inner.audio.clone() else {
            return Err(unavailable());
        };
        let request = RecognitionRequest {
            ends_at_pause: true,
            ..make_on_device_request(engine.supports_on_device(), &["hey".into(), "Perry".into()])
                .map_err(|_| unavailable())?
        };
        let weak = Rc::downgrade(&self.inner);
        let session = RecognitionSession::start(engine.as_ref(), &request, Some(WAKE_WORD_LANGUAGE), move |event| {
            let Some(inner) = weak.upgrade() else { return };
            let listener = WakeWordListener { inner };
            match event {
                DictationRecognitionEvent::Transcript { text, is_final, .. } => {
                    listener.inspect(&text);
                    if is_final {
                        listener.restart_after_terminal(generation);
                    }
                }
                DictationRecognitionEvent::Failure(_) => listener.restart_after_terminal(generation),
            }
        })
        .map_err(|_| unavailable())?;
        let session = Rc::new(session);
        let feeding = Rc::downgrade(&session);
        let weak = Rc::downgrade(&self.inner);
        let mut mic = MicCapture::default();
        mic.start(input.as_ref(), None, move |frames| {
            if let Some(session) = feeding.upgrade() {
                session.append(frames.clone());
            }
            let Some(inner) = weak.upgrade() else { return };
            let level = rms(&frames);
            let capturing = {
                let mut state = inner.state.borrow_mut();
                state.last_frame_time = frames.timestamp;
                state.matcher.tap(level)
            };
            if capturing {
                WakeWordListener { inner }.hear(level, frames.timestamp);
            }
        })
        .map_err(|error: DictationError| error.to_string())?;
        let mut state = self.inner.state.borrow_mut();
        state.mic = mic;
        state.session = Some(session);
        Ok(())
    }

    fn inspect(&self, transcript: &str) {
        let heard = {
            let mut state = self.inner.state.borrow_mut();
            if !state.wants_to_listen {
                return;
            }
            let now = state.last_frame_time;
            state.matcher.inspect(transcript, now)
        };
        if heard {
            (self.inner.on_heard)();
        }
    }

    fn hear(&self, level: f64, time: f64) {
        let command = {
            let mut state = self.inner.state.borrow_mut();
            if !state.wants_to_listen {
                return;
            }
            state.matcher.hear(level, time)
        };
        if let Some(command) = command {
            self.finish(command);
        }
    }

    fn finish(&self, command: String) {
        self.stop();
        (self.inner.on_wake)(command);
    }

    fn restart_after_terminal(&self, generation: u64) {
        let command = {
            let mut state = self.inner.state.borrow_mut();
            if state.active_generation == Some(generation) { state.matcher.take_command() } else { None }
        };
        if let Some(command) = command {
            self.finish(command);
            return;
        }
        if !self.inner.state.borrow().wants_to_listen {
            self.stop_engine();
            return;
        }
        {
            let state = self.inner.state.borrow();
            if state.active_generation != Some(generation) || state.pending_restart_generation.is_some() {
                return;
            }
        }
        self.inner.state.borrow_mut().pending_restart_generation = Some(generation);
        self.stop_engine();
        let weak = Rc::downgrade(&self.inner);
        let timer = tokio::task::spawn_local(async move {
            tokio::time::sleep(RESTART_DELAY).await;
            let Some(inner) = weak.upgrade() else { return };
            let listener = WakeWordListener { inner };
            {
                let mut state = listener.inner.state.borrow_mut();
                if !state.wants_to_listen || state.pending_restart_generation != Some(generation) {
                    return;
                }
                state.pending_restart_generation = None;
            }
            listener.listen_afresh();
        });
        self.inner.state.borrow_mut().timers.push(timer);
    }

    fn listen_afresh(&self) {
        let chain = {
            let mut state = self.inner.state.borrow_mut();
            state.retry_chain = state.retry_chain.wrapping_add(1);
            state.retry_chain
        };
        let delays = self.inner.retry_delays.borrow().clone();
        self.listen(delays, chain);
    }

    fn listen(&self, mut delays: Vec<Duration>, chain: u64) {
        let begin = self.inner.begin_listening.borrow().clone();
        let started = match begin {
            Some(begin) => begin(),
            None => self.start_listening(),
        };
        match started {
            Ok(()) => (self.inner.on_started)(),
            Err(error) => {
                self.stop_engine();
                if delays.is_empty() {
                    (self.inner.on_failure)(error);
                    return;
                }
                let delay = delays.remove(0);
                let weak = Rc::downgrade(&self.inner);
                let timer = tokio::task::spawn_local(async move {
                    tokio::time::sleep(delay).await;
                    let Some(inner) = weak.upgrade() else { return };
                    let listener = WakeWordListener { inner };
                    {
                        let state = listener.inner.state.borrow();
                        if state.retry_chain != chain || !state.wants_to_listen {
                            return;
                        }
                    }
                    if listener.is_running() {
                        return;
                    }
                    listener.listen(delays, chain);
                });
                let mut state = self.inner.state.borrow_mut();
                state.timers.retain(|timer| !timer.is_finished());
                state.timers.push(timer);
            }
        }
    }

    fn stop_engine(&self) {
        let session = {
            let mut state = self.inner.state.borrow_mut();
            state.active_generation = None;
            state.matcher.reset();
            state.mic.stop();
            state.session.take()
        };
        if let Some(session) = session {
            session.cancel();
        }
    }
}

fn unavailable() -> String {
    "on-device wake-word recognition is unavailable".into()
}
