mod voice_support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use perry_voice::tts::kokoro::{DEFAULT_VOICE, HelperPipes, KokoroHelper, KokoroVoice};
use perry_voice::tts::neural::{NeuralAudio, NeuralSpeechError, NeuralVoice};
use perry_voice::tts::player::NeuralSpeechPlayer;
use tokio::sync::mpsc::unbounded_channel;
use voice_support::{SharedTimedOutput, TimedAudioOutput, run_local};

struct ToneVoice;

impl NeuralVoice for ToneVoice {
    fn spells_numbers(&self) -> bool {
        false
    }

    fn audio(&self, _text: &str, _previous: Option<&str>) -> NeuralAudio {
        let (sender, receiver) = unbounded_channel();
        let _ = sender.send(Ok(vec![0; 24_000 * 2 / 5]));
        receiver
    }
}

struct CrashingVoice;

impl NeuralVoice for CrashingVoice {
    fn spells_numbers(&self) -> bool {
        false
    }

    fn audio(&self, _text: &str, _previous: Option<&str>) -> NeuralAudio {
        let (sender, receiver) = unbounded_channel();
        let _ = sender.send(Err(NeuralSpeechError::new("The local voice stopped unexpectedly.")));
        receiver
    }
}

fn player() -> (NeuralSpeechPlayer, Arc<TimedAudioOutput>) {
    let output = Arc::new(TimedAudioOutput::default());
    (NeuralSpeechPlayer::new(Arc::new(SharedTimedOutput(output.clone()))), output)
}

#[test]
fn test_a_failed_sentence_is_handed_back_to_be_spoken_another_way() {
    run_local(async {
        let (player, _) = player();
        let handed = Rc::new(RefCell::new(Vec::new()));
        let record = handed.clone();
        player.set_on_failure(move |text| record.borrow_mut().push(text));
        player.enqueue("Did I say your name right?", &CrashingVoice);
        tokio::time::timeout(Duration::from_secs(5), async {
            while handed.borrow().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("handed back");
        assert_eq!(handed.borrow().as_slice(), ["Did I say your name right?"]);
    });
}

#[test]
fn test_queued_sentences_play_then_report_idle() {
    run_local(async {
        let (player, output) = player();
        let idle = Rc::new(Cell::new(0));
        let count = idle.clone();
        player.set_on_idle(move || count.set(count.get() + 1));
        player.set_on_error(|message| panic!("{message}"));
        let helper = KokoroHelper::new(|| {
            let mut reply = b"{\"ready\":true}\n{\"bytes\":9600}\n".to_vec();
            reply.extend([0; 9_600]);
            Ok(HelperPipes { input: Box::new(std::io::sink()), output: Box::new(std::io::Cursor::new(reply)) })
        });
        player.enqueue("One.", &KokoroVoice { voice: DEFAULT_VOICE.into(), speed: 1.0, helper });
        player.enqueue("Two.", &ToneVoice);
        assert!(player.is_speaking());
        tokio::time::timeout(Duration::from_secs(5), async {
            while idle.get() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("idle");
        assert!(!player.is_speaking());
        assert_eq!(output.played.lock().unwrap().as_slice(), [4_800, 4_800]);
    });
}

#[test]
fn test_stop_silences_without_idle_callback() {
    run_local(async {
        let (player, output) = player();
        let idle = Rc::new(Cell::new(false));
        let flag = idle.clone();
        player.set_on_idle(move || flag.set(true));
        player.enqueue("One.", &ToneVoice);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(output.played.lock().unwrap().len(), 1);
        player.stop();
        assert!(!player.is_speaking());
        assert_eq!(output.stopped.load(Ordering::SeqCst), 1);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!idle.get(), "stop must not report a finished reply");
    });
}
