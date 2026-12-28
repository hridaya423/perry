use std::sync::Mutex;

use tokio::sync::mpsc::unbounded_channel;

use crate::service::{Events, ServiceResult};
use crate::text_to_speech::{SpeechPcm, TextToSpeech, Voice};

/// Speaks one 10 ms buffer of silence per word and records each request.
#[derive(Debug, Default)]
pub struct RecordingTextToSpeech {
    pub voices: Vec<Voice>,
    pub spoken: Mutex<Vec<(String, Option<String>, f64)>>,
    pub warmed: std::sync::atomic::AtomicUsize,
}

impl TextToSpeech for RecordingTextToSpeech {
    fn warm(&self) {
        self.warmed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    fn voices(&self) -> Vec<Voice> {
        self.voices.clone()
    }

    fn speak(&self, text: &str, voice: Option<&str>, rate: f64) -> ServiceResult<Events<ServiceResult<SpeechPcm>>> {
        self.spoken.lock().unwrap().push((text.into(), voice.map(str::to_owned), rate));
        let (sender, receiver) = unbounded_channel();
        for _ in text.split_whitespace() {
            let _ = sender.send(Ok(SpeechPcm { samples: vec![0.0; 240], sample_rate: 24_000 }));
        }
        Ok(receiver)
    }
}
