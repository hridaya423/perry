use std::sync::Mutex;

use tokio::sync::mpsc::unbounded_channel;

use crate::audio_input::AudioFrames;
use crate::keyword_spotter::{KeywordHit, KeywordSpotter};
use crate::service::{Events, ServiceResult};

/// Reports a hit for every audio buffer whose first sample is at least `threshold`.
#[derive(Debug)]
pub struct ThresholdKeywordSpotter {
    pub threshold: f32,
    pub phrases: Mutex<Vec<String>>,
}

impl Default for ThresholdKeywordSpotter {
    fn default() -> Self {
        Self { threshold: 0.5, phrases: Mutex::default() }
    }
}

impl KeywordSpotter for ThresholdKeywordSpotter {
    fn listen(&self, phrase: &str, mut audio: Events<AudioFrames>) -> ServiceResult<Events<KeywordHit>> {
        self.phrases.lock().unwrap().push(phrase.into());
        let (sender, receiver) = unbounded_channel();
        let threshold = self.threshold;
        let phrase = phrase.to_owned();
        tokio::spawn(async move {
            while let Some(frames) = audio.recv().await {
                if frames.samples.first().is_some_and(|sample| *sample >= threshold)
                    && sender.send(KeywordHit { phrase: phrase.clone(), timestamp: frames.timestamp }).is_err()
                {
                    break;
                }
            }
        });
        Ok(receiver)
    }
}
