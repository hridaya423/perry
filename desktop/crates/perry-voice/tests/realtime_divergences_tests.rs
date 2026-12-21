/// Each deliberate difference from the Swift, with the Swift `path:line` it departs from.
pub const DIVERGENCES: &[(&str, &str)] = &[
    (
        "App/Talk/RealtimeTalkVoice.swift:81",
        "warm_up and ensure_listening open the socket with start_without_input; Swift's start() also opened the microphone and streamed audio before the user began a turn. The mic opens only while a turn is open (begin_input, or start for a press): a route change or unmute after warm-up or a discarded turn leaves it closed.",
    ),
    (
        "App/Realtime/RealtimeVoiceSession.swift:167",
        "start() still opens the microphone once connected, as Swift does; start_without_input is new and is the only entry Talk uses.",
    ),
    (
        "App/Realtime/RealtimeVoiceSession.swift:810",
        "A receive error stops microphone capture before the failure is reported; Swift left the input tap running after the socket dropped.",
    ),
    (
        "App/Realtime/OpenAICompatibleRealtimeVoiceTransport.swift:185",
        "A provider error message has the API key replaced with [redacted], as do socket and handshake errors. A refused handshake shows the server's reply body after the HTTP status, redacted the same way.",
    ),
    (
        "App/Realtime/RealtimeVoiceSession.swift:121",
        "Route changes come from perry-platform AudioRouteEvent instead of AVAudioEngineConfigurationChange; Muted(true) stops capture and keeps it stopped until Muted(false).",
    ),
    (
        "App/Realtime/RealtimeVoiceSession.swift:537",
        "No echo-cancellation request: the perry-platform AudioInput trait has none, so echoCancellationUnavailable is never raised.",
    ),
    (
        "App/Realtime/RealtimeVoiceSession.swift:991",
        "Capture is mixed to mono and linearly resampled to 24 kHz PCM16 instead of going through AVAudioConverter.",
    ),
    (
        "App/Realtime/RealtimeVoiceSession.swift:863",
        "An output reservation completes when its PlaybackHandle stops playing or on flush, swept on each reserve and snapshot, instead of the dataConsumed callback.",
    ),
    (
        "App/Realtime/RealtimeVoiceSession.swift:528",
        "flush stops every playback handle even before the audio graph is installed; Swift returned early.",
    ),
    (
        "App/Realtime/RealtimeProvider.swift:64",
        "Provider, endpoint, model, voice, speed, instructions and protocol arrive as RealtimeVoicePreferences that the engine reads and persists, instead of PerryPreferences statics.",
    ),
    (
        "App/Realtime/RealtimeProvider.swift:107",
        "api_key reads through perry_core::keychain_store::KeychainStore over the platform SecretStore and returns the migrated provider in the preferences it is given.",
    ),
    (
        "App/Talk/RealtimeTalkVoice.swift:27",
        "fallback_input is required; Swift defaulted to SFSpeechInput, which perry-voice cannot name.",
    ),
    (
        "App/Talk/TalkSpeech.swift:8",
        "TalkSpeechInput and TalkSpeechOutput are defined in perry-voice so RealtimeTalkVoice can implement them; Talk (E15) reuses them.",
    ),
    (
        "App/Realtime/RealtimeVoiceSession.swift:386",
        "Task slots are cleared by serial number when the task exits, so a finished commit task cannot clear the slot of a newer one.",
    ),
    (
        "App/Realtime/RealtimeVoiceSession.swift:186",
        "The receive task holds the session weakly between events, so dropping the last handle ends the session.",
    ),
    (
        "App/Realtime/RealtimeVoiceModels.swift:75",
        "The endpoint is a String; host checks use scheme_and_host and an invalid URL is reported when connecting.",
    ),
    (
        "App/Realtime/RealtimeVoiceModels.swift:126",
        "The macOS wording of audio errors is kept unchanged on Windows and Linux pending a copy decision.",
    ),
    (
        "App/Realtime/RealtimeVoiceModels.swift:54",
        "PerformanceSample, PerformanceMarker and RealtimeTaskSnapshot are defined in perry-voice for the engine's performance log to reuse.",
    ),
];

#[test]
fn every_realtime_divergence_cites_a_swift_line() {
    for (citation, why) in DIVERGENCES {
        let (path, line) = citation.rsplit_once(':').expect("path:line");
        assert!(path.ends_with(".swift") && path.starts_with("App/"), "{citation}");
        assert!(line.parse::<usize>().is_ok_and(|line| line > 0), "{citation}");
        assert!(!why.is_empty());
    }
}
