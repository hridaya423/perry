use std::fmt;
use std::sync::LazyLock;
use std::time::Instant;

use perry_core::network_endpoint_policy::NetworkEndpointError;

use super::provider::RealtimeProviderID;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RealtimeVoiceProtocolMode {
    Automatic,
    OpenAiGa,
    OpenAiBeta,
    Compatible,
    Grok,
}

impl RealtimeVoiceProtocolMode {
    pub const ALL: [Self; 5] = [Self::Automatic, Self::OpenAiGa, Self::OpenAiBeta, Self::Compatible, Self::Grok];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::OpenAiGa => "openAIGA",
            Self::OpenAiBeta => "openAIBeta",
            Self::Compatible => "compatible",
            Self::Grok => "grok",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.raw_value() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::OpenAiGa => "OpenAI current",
            Self::OpenAiBeta => "OpenAI beta",
            Self::Compatible => "Compatible endpoint",
            Self::Grok => "xAI Grok",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeVoiceSessionState {
    Idle,
    Connecting,
    Listening,
    Responding,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeVoiceEvent {
    SessionReady,
    SpeechStarted,
    SpeechStopped,
    TranscriptDelta(String),
    TranscriptFinal(String),
    AssistantTranscriptDelta(String, Option<String>),
    AssistantTranscriptFinal(String, Option<String>),
    ResponseStarted(Option<String>),
    ResponseFinished(Option<String>),
    ResponseInterrupted(Option<String>),
    Audio(Vec<u8>, Option<String>),
    Ignored,
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct PerformanceSample {
    pub metric_id: String,
    pub collector: String,
    pub unit: String,
    pub value: f64,
    pub scenario: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PerformanceMarker {
    pub name: String,
    pub captured_at: std::time::SystemTime,
}

/// Nanoseconds on a monotonic clock, in place of `DispatchTime.now().uptimeNanoseconds`.
pub fn uptime_nanoseconds() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    u64::try_from(START.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

#[derive(Debug, Clone, Default)]
pub struct RealtimeFirstAudioTimer {
    speech_ended_at: Option<u64>,
}

impl RealtimeFirstAudioTimer {
    pub fn mark_speech_end(&mut self, timestamp: u64) {
        self.speech_ended_at = Some(timestamp);
    }

    pub fn mark_first_audio(&mut self, timestamp: u64) -> Option<PerformanceSample> {
        let speech_ended_at = self.speech_ended_at.filter(|ended| timestamp >= *ended)?;
        self.speech_ended_at = None;
        Some(PerformanceSample {
            metric_id: "voice.realtime_first_audio".into(),
            collector: "perry.app.realtime-first-audio.v1".into(),
            unit: "ms".into(),
            value: (timestamp - speech_ended_at) as f64 / 1_000_000.0,
            scenario: "speech end to first scheduled realtime audio".into(),
        })
    }

    pub fn reset(&mut self) {
        self.speech_ended_at = None;
    }
}

pub const DEFAULT_INSTRUCTIONS: &str = "You are Perry, a concise and helpful desktop voice assistant. Speak naturally and keep replies short unless the user asks for detail.";

#[derive(Debug, Clone, PartialEq)]
pub struct RealtimeVoiceConfiguration {
    pub endpoint: String,
    pub model: String,
    pub voice: String,
    pub response_speed: f64,
    pub instructions: String,
    pub protocol_mode: RealtimeVoiceProtocolMode,
    pub input_language: Option<String>,
    pub transcription_model: String,
    pub provider: RealtimeProviderID,
}

impl RealtimeVoiceConfiguration {
    pub const OPENAI_MODEL: &str = "gpt-realtime-2.1";
    pub const RETIRED_OPENAI_MODELS: [&str; 2] = ["gpt-realtime", "gpt-4o-realtime"];

    /// The Swift initializer with every defaulted argument left at its default.
    pub fn new(endpoint: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            model: model.into(),
            voice: "marin".into(),
            response_speed: 1.0,
            instructions: DEFAULT_INSTRUCTIONS.into(),
            protocol_mode: RealtimeVoiceProtocolMode::Automatic,
            input_language: None,
            transcription_model: "gpt-4o-transcribe".into(),
            provider: RealtimeProviderID::Custom,
        }
    }

    pub fn voice(mut self, voice: &str) -> Self {
        let normalized = voice.trim();
        self.voice = if normalized.is_empty() { "marin".into() } else { normalized.into() };
        self
    }

    pub fn response_speed(mut self, speed: f64) -> Self {
        self.response_speed = speed.clamp(0.25, 1.5);
        self
    }

    pub fn instructions(mut self, instructions: &str) -> Self {
        self.instructions = instructions.trim().into();
        self
    }

    pub fn protocol_mode(mut self, mode: RealtimeVoiceProtocolMode) -> Self {
        self.protocol_mode = mode;
        self
    }

    pub fn input_language(mut self, language: Option<&str>) -> Self {
        self.input_language = language.map(str::trim).filter(|language| !language.is_empty()).map(Into::into);
        self
    }

    pub fn transcription_model(mut self, model: impl Into<String>) -> Self {
        self.transcription_model = model.into();
        self
    }

    pub fn provider(mut self, provider: RealtimeProviderID) -> Self {
        self.provider = provider;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RealtimeVoiceError {
    MissingApiKey,
    EchoCancellationUnavailable,
    AudioUnavailable,
    AudioBufferFull,
    AudioOutputBufferFull,
    ResponseCorrelationUnavailable,
    MalformedProviderMessage,
    EmptyInput,
    InputCorrelationLimitReached,
}

impl fmt::Display for RealtimeVoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingApiKey => "No realtime voice provider key is configured.",
            Self::EchoCancellationUnavailable if cfg!(target_os = "macos") => {
                "macOS could not enable microphone echo cancellation."
            }
            Self::EchoCancellationUnavailable => "The system could not enable microphone echo cancellation.",
            Self::AudioUnavailable if cfg!(target_os = "macos") => "macOS could not start the realtime audio route.",
            Self::AudioUnavailable => "The system could not start the realtime audio route.",
            Self::AudioBufferFull => "Realtime voice input is arriving faster than the connection can send it.",
            Self::AudioOutputBufferFull => {
                "Realtime voice response audio exceeded its playback buffer limit; try again."
            }
            Self::ResponseCorrelationUnavailable => {
                "Realtime voice response correlation metadata was missing or unknown; the response was not admitted."
            }
            Self::MalformedProviderMessage => "The realtime voice provider returned an unreadable event.",
            Self::EmptyInput => "No microphone audio was captured for that turn.",
            Self::InputCorrelationLimitReached => {
                "Realtime voice reached its input correlation limit; start a new session."
            }
        })
    }
}

impl std::error::Error for RealtimeVoiceError {}

/// Every failure a transport, the pipeline or the session reports. `Cancelled`
/// stands in for Swift's `CancellationError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeError {
    Voice(RealtimeVoiceError),
    Endpoint(NetworkEndpointError),
    Transport(String),
    Cancelled,
}

impl fmt::Display for RealtimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Voice(error) => error.fmt(f),
            Self::Endpoint(error) => error.fmt(f),
            Self::Transport(message) => f.write_str(message),
            Self::Cancelled => f.write_str("The operation was cancelled."),
        }
    }
}

impl std::error::Error for RealtimeError {}

impl From<RealtimeVoiceError> for RealtimeError {
    fn from(error: RealtimeVoiceError) -> Self {
        Self::Voice(error)
    }
}

impl From<NetworkEndpointError> for RealtimeError {
    fn from(error: NetworkEndpointError) -> Self {
        Self::Endpoint(error)
    }
}
