//! `App/Voice/RecognitionSession.swift`.

use std::cell::RefCell;
use std::rc::Rc;

use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_platform::audio_input::AudioFrames;
use perry_platform::service::ServiceError;
use perry_platform::speech_to_text::{Recognition, SpeechToText};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::{DictationError, RecognitionRequest};

/// `DictationRecognitionEvent`.
#[derive(Debug, Clone, PartialEq)]
pub enum DictationRecognitionEvent {
    Transcript { text: String, is_final: bool, words: Vec<SpokenWord> },
    Failure(DictationError),
}

/// `DictationRecognitionGate`: each capture has a generation; a callback
/// counts only for the current generation, and only one final is delivered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DictationRecognitionGate {
    generation: i64,
    delivered_generation: Option<i64>,
    input_open: bool,
}

impl DictationRecognitionGate {
    pub fn generation(&self) -> i64 {
        self.generation
    }

    pub fn input_open(&self) -> bool {
        self.input_open
    }

    pub fn advance(&mut self) -> i64 {
        self.generation += 1;
        self.delivered_generation = None;
        self.input_open = true;
        self.generation
    }

    pub fn invalidate(&mut self) {
        self.generation += 1;
        self.delivered_generation = None;
        self.input_open = false;
    }

    pub fn finish_input(&mut self) {
        self.input_open = false;
    }

    pub fn accepts(&self, callback_generation: i64) -> bool {
        self.generation == callback_generation && self.delivered_generation != Some(callback_generation)
    }

    pub fn claim(&mut self, callback_generation: i64) -> bool {
        if !self.accepts(callback_generation) {
            return false;
        }
        self.delivered_generation = Some(callback_generation);
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum InvocationState {
    #[default]
    Idle,
    Recording(Uuid),
    Finalizing(Uuid),
}

/// `VoiceInvocationGate`: one spoken request from key press to transcript.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VoiceInvocationGate {
    state: InvocationState,
}

impl VoiceInvocationGate {
    pub fn id(&self) -> Option<Uuid> {
        match self.state {
            InvocationState::Idle => None,
            InvocationState::Recording(id) | InvocationState::Finalizing(id) => Some(id),
        }
    }

    pub fn input_open(&self) -> bool {
        matches!(self.state, InvocationState::Recording(_))
    }

    pub fn begin(&mut self) {
        self.state = InvocationState::Recording(Uuid::new_v4());
    }

    pub fn finish_input(&mut self) {
        if let InvocationState::Recording(id) = self.state {
            self.state = InvocationState::Finalizing(id);
        }
    }

    pub fn cancel(&mut self) {
        self.state = InvocationState::Idle;
    }

    pub fn claim(&mut self, id: Uuid) -> bool {
        if self.id() != Some(id) {
            return false;
        }
        self.state = InvocationState::Idle;
        true
    }
}

type EventHandler = Rc<dyn Fn(DictationRecognitionEvent)>;

/// One recognition pass. Audio goes in through `append`; events come out on
/// the main actor. Like `AnalyzerRecognitionSession`, every result is
/// reported as a partial of the settled text plus the volatile tail, and the
/// settled text is reported as final once the engine ends the stream.
pub struct RecognitionSession {
    audio: RefCell<Option<UnboundedSender<AudioFrames>>>,
    results: RefCell<Option<JoinHandle<()>>>,
}

impl RecognitionSession {
    /// Starts recognition. Must run on the main actor.
    pub fn start(
        engine: &dyn SpeechToText,
        request: &RecognitionRequest,
        language: Option<&str>,
        on_event: impl Fn(DictationRecognitionEvent) + 'static,
    ) -> Result<Self, DictationError> {
        if request.requires_on_device_recognition && !engine.supports_on_device() {
            return Err(DictationError::OnDeviceUnavailable);
        }
        let (sender, audio) = unbounded_channel();
        let mut results =
            engine.stream_with_context(audio, language, &request.contextual_strings).map_err(engine_error)?;
        let on_event: EventHandler = Rc::new(on_event);
        let ends_at_pause = request.ends_at_pause;
        let task = tokio::task::spawn_local(async move {
            let mut settled = String::new();
            let mut settled_words: Vec<SpokenWord> = Vec::new();
            while let Some(result) = results.recv().await {
                match result {
                    Ok(Recognition::Partial { text, words }) => {
                        let heard = joined(&settled, &text);
                        on_event(DictationRecognitionEvent::Transcript {
                            text: heard.trim().to_owned(),
                            is_final: false,
                            words: settled_words
                                .iter()
                                .cloned()
                                .chain(
                                    words.into_iter().map(|word| SpokenWord::new(word.text, word.start, word.duration)),
                                )
                                .collect(),
                        });
                    }
                    Ok(Recognition::Final { text, words }) => {
                        settled = joined(&settled, &text);
                        settled_words.extend(
                            words.into_iter().map(|word| SpokenWord::new(word.text, word.start, word.duration)),
                        );
                        on_event(DictationRecognitionEvent::Transcript {
                            text: settled.trim().to_owned(),
                            is_final: ends_at_pause,
                            words: settled_words.clone(),
                        });
                        if ends_at_pause {
                            return;
                        }
                    }
                    Err(error) => {
                        on_event(DictationRecognitionEvent::Failure(engine_error(error)));
                        return;
                    }
                }
            }
            on_event(DictationRecognitionEvent::Transcript {
                text: settled.trim().to_owned(),
                is_final: true,
                words: settled_words,
            });
        });
        Ok(Self { audio: RefCell::new(Some(sender)), results: RefCell::new(Some(task)) })
    }

    /// A session with no engine behind it, as the Swift tests' fixture
    /// `SystemRecognitionSession(recognizer: nil, …)`.
    pub fn detached() -> Self {
        Self { audio: RefCell::new(None), results: RefCell::new(None) }
    }

    pub fn append(&self, frames: AudioFrames) {
        if let Some(audio) = self.audio.borrow().as_ref() {
            let _ = audio.send(frames);
        }
    }

    /// Ends the audio; the engine finishes and reports the final.
    pub fn end_audio(&self) {
        self.audio.borrow_mut().take();
    }

    /// Ends the audio and drops every later event.
    pub fn cancel(&self) {
        self.audio.borrow_mut().take();
        if let Some(results) = self.results.borrow_mut().take() {
            results.abort();
        }
    }
}

impl Drop for RecognitionSession {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn joined(settled: &str, text: &str) -> String {
    if settled.is_empty()
        || text.is_empty()
        || settled.ends_with(char::is_whitespace)
        || text.starts_with(char::is_whitespace)
    {
        format!("{settled}{text}")
    } else {
        format!("{settled} {text}")
    }
}

fn engine_error(error: ServiceError) -> DictationError {
    match error {
        ServiceError::Denied(_) => DictationError::PermissionDenied,
        ServiceError::NotAvailable(_) => DictationError::Unavailable,
        ServiceError::Failed(message) => DictationError::Engine(message),
    }
}
