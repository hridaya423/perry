mod voice_support;

use perry_platform::testing::audio_input::ScriptedAudioInput;
use perry_voice::mic::{MicCapture, rms};
use perry_voice::stt::DictationError;
use voice_support::{frames, run_local};

#[test]
fn test_a_tap_av_audio_engine_refuses_comes_back_as_false_instead_of_an_exception() {
    run_local(async {
        let mut refusing = ScriptedAudioInput::default();
        refusing.denied = true;
        let mut mic = MicCapture::default();
        assert_eq!(mic.start(&refusing, None, |_| {}), Err(DictationError::PermissionDenied));
        assert!(!mic.is_running());

        let working = ScriptedAudioInput::default();
        assert_eq!(mic.start(&working, None, |_| {}), Ok(()));
        assert!(mic.is_running());
        mic.stop();
        assert!(!mic.is_running());
        assert_eq!(working.feed(frames(vec![0.1; 16], 16_000, 0.0)), 0, "a stopped capture takes no audio");
    });
}

#[test]
fn test_level_is_the_root_mean_square_of_the_buffer() {
    let samples: Vec<f32> = (0..1024).map(|index| if index % 2 == 0 { 0.5 } else { -0.5 }).collect();
    assert!((rms(&frames(samples, 48_000, 0.0)) - 0.5).abs() < 1e-6);
    assert_eq!(rms(&frames(Vec::new(), 48_000, 0.0)), 0.0);
}
