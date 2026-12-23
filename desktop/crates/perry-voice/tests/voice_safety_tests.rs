mod voice_support;

use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use perry_platform::PermissionStatus;
use perry_platform::permissions::PlatformPermissions;
use perry_platform::speech_to_text::Recognition;
use perry_platform::testing::FixedPermissionProbe;
use perry_platform::testing::audio_input::ScriptedAudioInput;
use perry_platform::testing::audio_output::RecordingAudioOutput;
use perry_platform::testing::speech_to_text::ScriptedSpeechToText;
use perry_platform::testing::text_to_speech::RecordingTextToSpeech;
use perry_voice::mic::meter::{MicrophoneLevelMeter, TIMEOUT};
use perry_voice::stt::session::{DictationRecognitionEvent, RecognitionSession};
use perry_voice::stt::{DictationError, make_on_device_request};
use perry_voice::tts::player::NeuralSpeechPlayer;
use perry_voice::tts::system::SystemVoice;
use voice_support::{frames, run_local};

fn run_paused<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

fn permissions(microphone: PermissionStatus) -> Arc<FixedPermissionProbe> {
    Arc::new(FixedPermissionProbe {
        accessibility: true,
        screen_recording: PermissionStatus::Granted,
        input_monitoring: true,
        microphone,
        microphone_request_result: false,
        platform: PlatformPermissions::default(),
    })
}

fn open_captures(input: &ScriptedAudioInput) -> usize {
    input.feed(frames(vec![0.1; 160], 16_000, 0.0))
}

#[test]
fn test_level_meter_closes_the_microphone_when_its_time_runs_out() {
    run_paused(async {
        let input = Arc::new(ScriptedAudioInput::default());
        let meter = MicrophoneLevelMeter::new(input.clone(), permissions(PermissionStatus::Granted));

        meter.start(None);
        assert!(meter.microphone_open());
        tokio::time::sleep(TIMEOUT - Duration::from_millis(100)).await;
        assert!(meter.microphone_open());
        tokio::time::sleep(Duration::from_millis(200)).await;

        assert!(!meter.microphone_open());
        assert!(!meter.state().is_running);
        assert_eq!(open_captures(&input), 0);
    });
}

#[test]
fn test_level_meter_stop_closes_the_microphone_at_once() {
    run_local(async {
        let input = Arc::new(ScriptedAudioInput::default());
        let meter = MicrophoneLevelMeter::new(input.clone(), permissions(PermissionStatus::Granted));
        meter.start(None);
        assert_eq!(open_captures(&input), 1);

        meter.stop();

        assert!(!meter.microphone_open());
        assert_eq!(open_captures(&input), 0);
    });
}

#[test]
fn test_level_meter_never_opens_the_microphone_without_permission() {
    run_local(async {
        for status in [PermissionStatus::Denied, PermissionStatus::NotDetermined] {
            let input = Arc::new(ScriptedAudioInput::default());
            let meter = MicrophoneLevelMeter::new(input.clone(), permissions(status));

            meter.start(None);

            assert!(!meter.microphone_open());
            assert!(input.started.lock().unwrap().is_empty());
            assert!(meter.state().problem.is_some());
        }
    });
}

#[test]
fn test_cancelled_recognition_reports_nothing_more() {
    run_local(async {
        let engine = ScriptedSpeechToText { on_device: true, ..Default::default() };
        engine.results.lock().unwrap().push(vec![
            Ok(Recognition::Partial { text: "my card number".into(), words: Vec::new() }),
            Ok(Recognition::Final { text: "my card number is".into(), words: Vec::new() }),
        ]);
        let events = Rc::new(RefCell::new(Vec::new()));
        let heard = events.clone();
        let request = make_on_device_request(true, &[]).unwrap();
        let session =
            RecognitionSession::start(&engine, &request, Some("en-US"), move |event| heard.borrow_mut().push(event))
                .unwrap();
        session.append(frames(vec![0.1; 160], 16_000, 0.0));

        session.cancel();
        tokio::time::sleep(Duration::from_millis(100)).await;

        assert!(events.borrow().is_empty());
    });
}

#[test]
fn test_on_device_only_recognition_never_reaches_an_engine_without_it() {
    run_local(async {
        let engine = ScriptedSpeechToText { on_device: false, ..Default::default() };
        let request = make_on_device_request(true, &[]).unwrap();

        let started = RecognitionSession::start(&engine, &request, Some("en-US"), |_: DictationRecognitionEvent| {});

        assert_eq!(started.err(), Some(DictationError::OnDeviceUnavailable));
        assert!(engine.languages.lock().unwrap().is_empty());
    });
}

#[test]
fn test_speech_stop_silences_the_speaker_at_once() {
    run_local(async {
        let output = Arc::new(RecordingAudioOutput::default());
        let player = NeuralSpeechPlayer::new(output.clone());
        let voice =
            SystemVoice { engine: Arc::new(RecordingTextToSpeech::default()), voice: "voice.en".into(), rate: 1.0 };
        player.enqueue("Here is a long answer that keeps going.", &voice);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        while output.playing() == 0 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(output.playing(), 1);
        assert!(player.is_speaking());

        player.stop();

        assert_eq!(output.playing(), 0);
        assert!(!player.is_speaking());
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(output.playing(), 0, "speech came back after Stop");
    });
}

#[test]
fn test_voice_code_never_writes_text_or_audio_to_logs() {
    let sources = [
        include_str!("../src/language.rs"),
        include_str!("../src/mic/mod.rs"),
        include_str!("../src/mic/meter.rs"),
        include_str!("../src/stt/mod.rs"),
        include_str!("../src/stt/session.rs"),
        include_str!("../src/tts/kokoro.rs"),
        include_str!("../src/tts/neural.rs"),
        include_str!("../src/tts/player.rs"),
        include_str!("../src/tts/system.rs"),
    ];
    for source in sources {
        for forbidden in ["println!", "eprintln!", "print!", "eprint!", "dbg!", "log::", "tracing::"] {
            assert!(!source.contains(forbidden), "voice code calls {forbidden}");
        }
    }
}
