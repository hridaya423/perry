//! On-device speech recognition for dictation: the request rules, the
//! callback gates and the session that feeds microphone audio to a
//! `SpeechToText` engine.

pub mod session;

use std::fmt;

/// `DictationController.DictationError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictationError {
    Unavailable,
    PermissionDenied,
    DeviceUnavailable,
    OnDeviceUnavailable,
    /// An engine or device error, shown as its own message.
    Engine(String),
}

impl fmt::Display for DictationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::PermissionDenied => "I need microphone and speech recognition access to hear you.",
            Self::Unavailable => "Speech recognition isn’t available. Type your message instead.",
            Self::DeviceUnavailable => "That microphone isn’t available. Choose another one in Settings.",
            Self::OnDeviceUnavailable => {
                return write!(
                    f,
                    "Speech recognition on this {} doesn’t support this language. Choose another language or type your message.",
                    perry_core::machine::COMPUTER
                );
            }
            Self::Engine(message) => message,
        })
    }
}

impl std::error::Error for DictationError {}

/// What `SFSpeechAudioBufferRecognitionRequest` carried: dictation is
/// recognized on the device only, with partial results and punctuation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecognitionRequest {
    pub requires_on_device_recognition: bool,
    pub should_report_partial_results: bool,
    pub adds_punctuation: bool,
    pub contextual_strings: Vec<String>,
    /// The first finished utterance is final and ends the pass, as an `SFSpeechRecognitionTask`
    /// ends at a pause; otherwise utterances accumulate until the audio ends, as `SpeechAnalyzer`.
    pub ends_at_pause: bool,
}

/// `DictationController.makeOnDeviceRequest(supported:customWords:)`: no
/// request exists for an engine that cannot recognize on the device.
pub fn make_on_device_request(supported: bool, custom_words: &[String]) -> Result<RecognitionRequest, DictationError> {
    if !supported {
        return Err(DictationError::OnDeviceUnavailable);
    }
    Ok(RecognitionRequest {
        requires_on_device_recognition: true,
        should_report_partial_results: true,
        adds_punctuation: true,
        contextual_strings: custom_words.to_vec(),
        ends_at_pause: false,
    })
}

/// Deliberate differences from the Swift app in E8's perry-voice modules
/// (`stt`, `mic`, `tts`, `language`): the Swift `path:line`, then what differs here.
pub const DIVERGENCES: [(&str, &str); 10] = [
    (
        "App/Voice/RecognitionSession.swift:159",
        "Recognition runs through perry-platform SpeechToText instead of SpeechAnalyzer and SFSpeechRecognizer; results are partials and finals with word timings.",
    ),
    (
        "App/Voice/RecognitionSession.swift:184",
        "Custom words reach the engine through SpeechToText::stream_with_context; perry-speech passes them to sherpa-onnx as hotwords (modified beam search, score 1.5) and shows each in its own spelling.",
    ),
    (
        "App/SpeechLanguageDetector.swift:9",
        "Language detection goes through perry-platform LanguageDetector instead of NLLanguageRecognizer.",
    ),
    (
        "App/Voice/MicrophoneDevices.swift:27",
        "Input devices come from perry-platform AudioInput; a device's number is the FNV-1a hash of its platform id.",
    ),
    (
        "App/Voice/MicrophoneDevices.swift:45",
        "Built-in microphone names are per system: Windows adds \"microphone array\", Linux keeps \"built-in\" and \"internal\", the Mac keeps \"macbook\" too.",
    ),
    (
        "App/Voice/SpeechOutput.swift:49",
        "Platform voices report only premium or not, so a voice is Premium or Default; there is no Enhanced.",
    ),
    (
        "App/Voice/SpeechOutput.swift:294",
        "SystemVoice passes the rate multiplier, clamped to 0.5 to 1.5, to the platform voice instead of an AVSpeechUtterance rate, and resamples to 24 kHz PCM16 for the player.",
    ),
    (
        "App/Voice/NeuralSpeech.swift:112",
        "The player has no 3 s audio-engine shutdown: each buffer is a platform playback handle, polled every 10 ms after its length has played.",
    ),
    (
        "App/Voice/KokoroVoice.swift:185",
        "perry-platform ProcessLauncher closes stdin, so KokoroHelper takes a spawn function that returns the helper's pipes; linked_spawn starts perry-voice-helper through the launcher and carries the same protocol over a loopback link the helper dials back with a one-time token.",
    ),
    (
        "App/Voice/KokoroVoice.swift:32",
        "The installed marker is always .installed: there is no --legacy (Apple Neural Engine) route off the Mac.",
    ),
];
