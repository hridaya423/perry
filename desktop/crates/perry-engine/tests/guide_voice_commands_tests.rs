use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use perry_engine::guide::voice_commands::{Command, GuideVoiceCommands};
use perry_engine::voice::dictation::DictationAudio;
use perry_platform::audio_input::AudioFrames;
use perry_platform::service::{Events, ServiceResult};
use perry_platform::speech_to_text::{Recognition, SpeechToText};
use perry_platform::testing::audio_input::ScriptedAudioInput;
use perry_platform::testing::language::TableLanguageDetector;
use tokio::sync::mpsc::unbounded_channel;

#[derive(Default)]
struct OneUtterancePerPass {
    utterances: Mutex<Vec<&'static str>>,
    open: Mutex<Vec<tokio::sync::mpsc::UnboundedSender<ServiceResult<Recognition>>>>,
}

impl SpeechToText for OneUtterancePerPass {
    fn supports_on_device(&self) -> bool {
        true
    }

    fn supported_languages(&self) -> Vec<String> {
        vec!["en-US".to_owned()]
    }

    fn stream(
        &self,
        _audio: Events<AudioFrames>,
        _language: Option<&str>,
    ) -> ServiceResult<Events<ServiceResult<Recognition>>> {
        let (sender, receiver) = unbounded_channel();
        let mut utterances = self.utterances.lock().unwrap();
        if !utterances.is_empty() {
            let text = utterances.remove(0);
            let _ = sender.send(Ok(Recognition::Final { text: text.into(), words: Vec::new() }));
        }
        self.open.lock().unwrap().push(sender);
        Ok(receiver)
    }

    fn stream_with_context(
        &self,
        audio: Events<AudioFrames>,
        language: Option<&str>,
        _context: &[String],
    ) -> ServiceResult<Events<ServiceResult<Recognition>>> {
        self.stream(audio, language)
    }
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_second_command_is_heard_after_the_first_one_ends_its_pass() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let engine = Arc::new(OneUtterancePerPass::default());
            engine.utterances.lock().unwrap().extend(["Next.", "Stop."]);
            let input = Arc::new(ScriptedAudioInput::default());
            let audio = DictationAudio {
                input: input.clone(),
                engine: engine.clone(),
                languages: Arc::new(TableLanguageDetector::default()),
                supported_languages: vec!["en-US".into()],
                preferred_languages: vec!["en-US".into()],
            };
            let heard = Rc::new(RefCell::new(Vec::new()));
            let record = heard.clone();
            let commands = GuideVoiceCommands::new(
                Some(audio),
                Rc::new(|| true),
                Rc::new(move |command| record.borrow_mut().push(command)),
                Rc::new(|| false),
            );
            commands.start_if_permitted();
            for _ in 0..50 {
                if heard.borrow().len() >= 2 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }

            assert_eq!(*heard.borrow(), [Command::Next, Command::Stop]);
            assert!(commands.listening());
            assert_eq!(input.started.lock().unwrap().len(), 3);
            commands.stop();
        })
        .await;
}
