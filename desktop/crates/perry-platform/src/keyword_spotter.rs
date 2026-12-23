//! Wake phrase detection.

use crate::audio_input::AudioFrames;
use crate::service::{Events, ServiceResult};

pub use crate::speech_to_text::helper::HelperKeywordSpotter;

#[derive(Debug, Clone, PartialEq)]
pub struct KeywordHit {
    pub phrase: String,
    pub timestamp: f64,
}

pub trait KeywordSpotter: Send + Sync {
    fn listen(&self, phrase: &str, audio: Events<AudioFrames>) -> ServiceResult<Events<KeywordHit>>;
}
