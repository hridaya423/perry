use std::sync::Mutex;

use tokio::sync::mpsc::unbounded_channel;

use crate::audio_input::AudioFrames;
use crate::service::{Events, ServiceResult};
use crate::speech_to_text::{Recognition, SpeechToText};

/// Replies to each stream with the scripted results, after its audio ends.
#[derive(Debug, Default)]
pub struct ScriptedSpeechToText {
    pub on_device: bool,
    pub results: Mutex<Vec<Vec<ServiceResult<Recognition>>>>,
    pub languages: Mutex<Vec<Option<String>>>,
    pub contexts: Mutex<Vec<Vec<String>>>,
}

impl SpeechToText for ScriptedSpeechToText {
    fn supports_on_device(&self) -> bool {
        self.on_device
    }

    fn supported_languages(&self) -> Vec<String> {
        vec!["en-US".to_owned()]
    }

    fn stream(
        &self,
        mut audio: Events<AudioFrames>,
        language: Option<&str>,
    ) -> ServiceResult<Events<ServiceResult<Recognition>>> {
        self.languages.lock().unwrap().push(language.map(str::to_owned));
        let script = {
            let mut results = self.results.lock().unwrap();
            if results.is_empty() { Vec::new() } else { results.remove(0) }
        };
        let (sender, receiver) = unbounded_channel();
        tokio::spawn(async move {
            while audio.recv().await.is_some() {}
            for result in script {
                if sender.send(result).is_err() {
                    break;
                }
            }
        });
        Ok(receiver)
    }

    fn stream_with_context(
        &self,
        audio: Events<AudioFrames>,
        language: Option<&str>,
        context: &[String],
    ) -> ServiceResult<Events<ServiceResult<Recognition>>> {
        self.contexts.lock().unwrap().push(context.to_vec());
        self.stream(audio, language)
    }
}
