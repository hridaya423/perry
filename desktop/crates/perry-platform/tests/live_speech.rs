//! The speech helper with the real pinned model. Ignored by default; run with
//! `PERRY_LIVE_SPEECH_MODELS=<models root> PERRY_LIVE_SPEECH_CLIP=<spoken PCM WAV>`.

use std::path::PathBuf;
use std::sync::Arc;

use perry_platform::audio_input::{AudioFormat, AudioFrames};
use perry_platform::audio_output::decode_wav;
use perry_platform::child_process::SystemProcessLauncher;
use perry_platform::speech_to_text::helper::minimal_environment;
use perry_platform::speech_to_text::{HelperSpeechToText, Recognition, SpeechHelper, SpeechToText};

fn engine() -> HelperSpeechToText {
    let models = PathBuf::from(std::env::var_os("PERRY_LIVE_SPEECH_MODELS").expect("PERRY_LIVE_SPEECH_MODELS"));
    let executable = PathBuf::from(env!("CARGO_BIN_EXE_perry-speech"));
    let helper = SpeechHelper::new(Arc::new(SystemProcessLauncher), executable, models, minimal_environment());
    let engine = HelperSpeechToText { helper };
    assert!(engine.supports_on_device(), "the model is not installed under PERRY_LIVE_SPEECH_MODELS");
    engine
}

fn heard(engine: &HelperSpeechToText, samples: Vec<f32>, rate: u32) -> Vec<String> {
    let (sender, audio) = tokio::sync::mpsc::unbounded_channel();
    let mut recognitions = engine.stream(audio, Some("en-US")).expect("stream");
    let format = AudioFormat { sample_rate: rate, channels: 1 };
    for (index, piece) in samples.chunks(rate as usize / 50).enumerate() {
        let timestamp = index as f64 / 50.0;
        sender.send(AudioFrames { samples: piece.to_vec(), format, timestamp }).expect("audio");
    }
    drop(sender);
    let mut texts = Vec::new();
    while let Some(result) = recognitions.blocking_recv() {
        match result.expect("recognition") {
            Recognition::Partial { text, .. } | Recognition::Final { text, .. } if !text.trim().is_empty() => {
                texts.push(text)
            }
            _ => {}
        }
    }
    texts
}

#[test]
#[ignore = "needs the pinned speech model"]
fn live_digital_silence_is_heard_as_nothing_and_speech_still_is() {
    let engine = engine();
    assert_eq!(heard(&engine, vec![0.0; 16_000 * 12], 16_000), Vec::<String>::new());
    let clip =
        std::fs::read(std::env::var_os("PERRY_LIVE_SPEECH_CLIP").expect("PERRY_LIVE_SPEECH_CLIP")).expect("clip");
    let (samples, rate) = decode_wav(&clip).expect("PCM WAV clip");
    let speech = heard(&engine, samples, rate);
    assert!(!speech.is_empty(), "the spoken clip was heard as nothing");
}
