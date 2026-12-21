//! Speech recognition, in place of SpeechAnalyzer and SFSpeechRecognizer.

pub mod helper;

use crate::audio_input::AudioFrames;
use crate::service::{Events, ServiceResult};

#[derive(Debug, Clone, PartialEq)]
pub struct RecognizedWord {
    pub text: String,
    pub start: f64,
    pub duration: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Recognition {
    Partial { text: String, words: Vec<RecognizedWord> },
    Final { text: String, words: Vec<RecognizedWord> },
}

pub trait SpeechToText: Send + Sync {
    fn supports_on_device(&self) -> bool;
    /// The BCP 47 tags this engine recognizes, as `SFSpeechRecognizer.supportedLocales()`.
    fn supported_languages(&self) -> Vec<String>;
    /// Recognizes `audio` until its sender closes. `language` is a BCP 47 tag; `None` detects it.
    fn stream(
        &self,
        audio: Events<AudioFrames>,
        language: Option<&str>,
    ) -> ServiceResult<Events<ServiceResult<Recognition>>>;

    /// As [`SpeechToText::stream`], biased toward `context`: the person's custom words, as
    /// `SFSpeechRecognitionRequest.contextualStrings`. An engine without such biasing ignores it.
    fn stream_with_context(
        &self,
        audio: Events<AudioFrames>,
        language: Option<&str>,
        context: &[String],
    ) -> ServiceResult<Events<ServiceResult<Recognition>>> {
        let _ = context;
        self.stream(audio, language)
    }
}

pub use helper::{HelperSpeechToText, SpeechHelper};
