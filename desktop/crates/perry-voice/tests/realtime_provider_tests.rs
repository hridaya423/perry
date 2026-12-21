mod realtime_support;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_core::keychain_store::KeychainStore;
use perry_platform::testing::MemorySecretStore;
use perry_platform::audio_input::AudioRouteEvent;
use perry_voice::realtime::models::{
    RealtimeError, RealtimeVoiceConfiguration, RealtimeVoiceProtocolMode, RealtimeVoiceSessionState,
};
use perry_voice::realtime::pipeline::RealtimeVoiceTransport;
use perry_voice::realtime::provider::{RealtimeProvider, RealtimeProviderID, RealtimeVoicePreferences};
use perry_voice::realtime::responses::{
    RealtimeVoicePacketTag, RealtimeVoiceResponseRequest, RealtimeVoiceTranscriptCorrelation,
    RealtimeVoiceTransportEvent,
};
use perry_voice::realtime::session::RealtimeVoiceSession;
use perry_voice::realtime::talk_voice::{
    RealtimeTalkVoice, RealtimeTalkVoiceOptions, TalkSpeechError, TalkSpeechInput,
};
use perry_voice::realtime::transport::OpenAiCompatibleRealtimeVoiceTransport;
use realtime_support::{TestAudio, local};
use serde_json::Value;

#[derive(Default)]
struct CountingTransport {
    connects: Cell<usize>,
}

#[async_trait(?Send)]
impl RealtimeVoiceTransport for CountingTransport {
    async fn connect(&self) -> Result<(), RealtimeError> {
        self.connects.set(self.connects.get() + 1);
        tokio::time::sleep(Duration::from_secs(30)).await;
        Ok(())
    }

    async fn send_audio(&self, _data: &[u8]) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn finish_input(
        &self,
        _tag: RealtimeVoicePacketTag,
        _request: &RealtimeVoiceResponseRequest,
    ) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn commit_input(&self, _tag: RealtimeVoicePacketTag) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn cancel_response(&self) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn send_text(&self, _text: &str, _request: &RealtimeVoiceResponseRequest) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn receive(&self) -> Result<RealtimeVoiceTransportEvent, RealtimeError> {
        tokio::time::sleep(Duration::from_secs(30)).await;
        Ok(RealtimeVoiceTransportEvent::Ignored)
    }

    async fn close(&self) {}
}

struct NoInput;

#[async_trait(?Send)]
impl TalkSpeechInput for NoInput {
    async fn start(&self) -> Result<(), TalkSpeechError> {
        Ok(())
    }

    async fn finalize(&self) -> (String, Vec<SpokenWord>) {
        (String::new(), Vec::new())
    }

    fn cancel(&self) {}
}

fn grok_configuration(preferences: &mut RealtimeVoicePreferences) -> RealtimeVoiceConfiguration {
    preferences.provider = Some(RealtimeProviderID::Grok.raw_value().into());
    RealtimeProvider::current(preferences).and_then(|provider| provider.configuration(preferences)).unwrap()
}

fn talk_voice(
    configuration: &RealtimeVoiceConfiguration,
    transport: Rc<CountingTransport>,
    audio: &TestAudio,
    connect_budget: Duration,
) -> RealtimeTalkVoice {
    let mut options = RealtimeTalkVoiceOptions::new(Rc::new(NoInput));
    options.make_transport = Some(Rc::new(move || transport.clone() as Rc<dyn RealtimeVoiceTransport>));
    options.connect_budget = connect_budget;
    RealtimeTalkVoice::new(configuration, "key", audio.realtime(), options)
}

#[test]
fn test_grok_uses_its_own_endpoint_model_and_voice_whatever_was_stored_for_openai() {
    let mut preferences = RealtimeVoicePreferences {
        endpoint: Some("wss://api.openai.com/v1/realtime".into()),
        model: Some("gpt-realtime-2.1".into()),
        voice: "marin".into(),
        ..RealtimeVoicePreferences::default()
    };
    let configuration = grok_configuration(&mut preferences);
    assert_eq!(configuration.endpoint, "wss://api.x.ai/v1/realtime");
    assert_eq!(configuration.model, "grok-voice-latest");
    assert_eq!(configuration.voice, "eve");
    assert_eq!(configuration.protocol_mode, RealtimeVoiceProtocolMode::Grok);
    assert_eq!(configuration.transcription_model, "grok-transcribe");
    assert_eq!(configuration.provider, RealtimeProviderID::Grok);
}

#[test]
fn test_an_xai_endpoint_from_before_providers_is_read_as_grok() {
    let mut preferences = RealtimeVoicePreferences {
        endpoint: Some("wss://api.x.ai/v1/realtime".into()),
        ..RealtimeVoicePreferences::default()
    };
    assert_eq!(RealtimeProvider::current(&preferences).map(|provider| provider.id), Some(RealtimeProviderID::Grok));
    preferences.endpoint = Some("wss://voice.example.com/realtime".into());
    assert_eq!(RealtimeProvider::current(&preferences).map(|provider| provider.id), Some(RealtimeProviderID::Custom));
    preferences.endpoint = None;
    assert_eq!(RealtimeProvider::current(&preferences), None);
}

#[test]
fn test_grok_names_the_model_in_the_url_and_sends_no_openai_header() {
    let configuration = grok_configuration(&mut RealtimeVoicePreferences::default());
    let request = OpenAiCompatibleRealtimeVoiceTransport::request(&configuration, "xai-key").unwrap();
    assert_eq!(request.uri().to_string(), "wss://api.x.ai/v1/realtime?model=grok-voice-latest");
    assert_eq!(request.headers().get("Authorization").and_then(|value| value.to_str().ok()), Some("Bearer xai-key"));
    assert_eq!(request.headers().get("OpenAI-Beta"), None);
}

#[test]
fn test_grok_session_puts_voice_and_turns_at_the_top_and_commits_only_when_perry_says() {
    let transport =
        OpenAiCompatibleRealtimeVoiceTransport::new(grok_configuration(&mut RealtimeVoicePreferences::default()), "key");
    let encoded = serde_json::to_vec(&transport.session_update_payload()).unwrap();
    let decoded: Value = serde_json::from_slice(&encoded).unwrap();
    let session = &decoded["session"];
    assert_eq!(session["voice"].as_str(), Some("eve"));
    assert!(session.get("turn_detection").is_some_and(Value::is_null));
    let input = &session["audio"]["input"];
    assert_eq!(input["format"]["type"].as_str(), Some("audio/pcm"));
    assert_eq!(input["format"]["rate"].as_i64(), Some(24_000));
    assert_eq!(input["transcription"]["model"].as_str(), Some("grok-transcribe"));
}

#[test]
fn test_grok_event_fixtures_map_to_transport_events() {
    let transport =
        OpenAiCompatibleRealtimeVoiceTransport::new(grok_configuration(&mut RealtimeVoicePreferences::default()), "key");
    let request = RealtimeVoiceResponseRequest::new(RealtimeVoicePacketTag::new(1, 1));
    transport.prepare_response_fixture(&request);
    let uncorrelated = || RealtimeVoiceTranscriptCorrelation::Uncorrelated(Some("i1".into()));
    use RealtimeVoiceTransportEvent as Event;
    let fixtures = [
        (r#"{"type":"session.updated","session":{}}"#, Event::SessionReady),
        (
            r#"{"type":"conversation.item.input_audio_transcription.updated","item_id":"i1","transcript":"open the"}"#,
            Event::TranscriptDelta("open the".into(), uncorrelated()),
        ),
        (
            r#"{"type":"conversation.item.input_audio_transcription.updated","item_id":"i1","transcript":"open the notes"}"#,
            Event::TranscriptDelta("open the notes".into(), uncorrelated()),
        ),
        (
            r#"{"type":"conversation.item.input_audio_transcription.completed","item_id":"i1","transcript":"Open the notes."}"#,
            Event::TranscriptFinal("Open the notes.".into(), uncorrelated()),
        ),
        (
            r#"{"type":"response.created","response":{"id":"r1","status":"in_progress"}}"#,
            Event::ResponseStarted(Some("r1".into()), Some(request.metadata())),
        ),
        (r#"{"type":"response.created","response":{"id":"r2"}}"#, Event::ResponseStarted(Some("r2".into()), None)),
        (
            r#"{"type":"response.output_audio.delta","response_id":"r1","delta":"AQI="}"#,
            Event::Audio(vec![1, 2], Some("r1".into())),
        ),
        (
            r#"{"type":"response.output_audio_transcript.delta","response_id":"r1","delta":"Opening"}"#,
            Event::AssistantTranscriptDelta("Opening".into(), Some("r1".into())),
        ),
        (r#"{"type":"response.done","response":{"id":"r1"}}"#, Event::ResponseFinished(Some("r1".into()))),
    ];
    for (json, expected) in fixtures {
        assert_eq!(transport.decode_event(json.as_bytes()).unwrap(), expected, "{json}");
    }
}

#[test]
fn test_a_key_from_before_providers_moves_to_the_provider_it_was_for() {
    let keychain = KeychainStore::new("dev.perry.keys.tests", Arc::new(MemorySecretStore::default()));
    keychain.save("sk-openai", RealtimeProvider::LEGACY_KEYCHAIN_ACCOUNT).unwrap();
    let mut preferences = RealtimeVoicePreferences {
        provider: Some(RealtimeProviderID::Grok.raw_value().into()),
        ..RealtimeVoicePreferences::default()
    };
    assert_eq!(RealtimeProvider::new(RealtimeProviderID::Grok).api_key(&keychain, &mut preferences).unwrap(), None);

    preferences.provider = None;
    preferences.endpoint = Some("wss://api.openai.com/v1/realtime".into());
    let provider = RealtimeProvider::current(&preferences).unwrap();
    assert_eq!(provider.api_key(&keychain, &mut preferences).unwrap().as_deref(), Some("sk-openai"));
    assert_eq!(keychain.read_checked("realtime.voice.openAI").unwrap().as_deref(), Some("sk-openai"));
    assert_eq!(keychain.read_checked(RealtimeProvider::LEGACY_KEYCHAIN_ACCOUNT).unwrap(), None);
    assert_eq!(preferences.provider.as_deref(), Some("openAI"));
}

#[tokio::test(flavor = "current_thread")]
async fn test_per_minute_providers_never_connect_at_launch() {
    local(async {
        let audio = TestAudio::new();
        let grok = Rc::new(CountingTransport::default());
        let grok_voice = talk_voice(
            &grok_configuration(&mut RealtimeVoicePreferences::default()),
            grok.clone(),
            &audio,
            Duration::from_secs(2),
        );
        grok_voice.warm_up();
        let openai_transport = Rc::new(CountingTransport::default());
        let openai = RealtimeVoiceConfiguration::new("wss://api.openai.com/v1/realtime", "gpt-realtime-2.1")
            .provider(RealtimeProviderID::OpenAi);
        let openai_voice = talk_voice(&openai, openai_transport.clone(), &audio, Duration::from_secs(2));
        openai_voice.warm_up();
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(grok.connects.get(), 0);
        assert_eq!(openai_transport.connects.get(), 1);
        assert!(audio.input.started.lock().unwrap().is_empty());
        grok_voice.session().stop();
        openai_voice.session().stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_per_minute_sessions_hang_up_when_idle_and_the_next_turn_redials() {
    local(async {
        let audio = TestAudio::new();
        let transport = Rc::new(CountingTransport::default());
        let voice = talk_voice(
            &grok_configuration(&mut RealtimeVoicePreferences::default()),
            transport.clone(),
            &audio,
            Duration::from_millis(50),
        );
        voice.session().set_metered_idle_timeout(Duration::from_millis(100));
        let first = voice.session();
        voice.ensure_listening().await;
        assert!(!first.is_shut_down());
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(first.is_shut_down());
        voice.ensure_listening().await;
        assert!(!voice.session().ptr_eq(&first));
        assert_eq!(transport.connects.get(), 2);

        let token_transport = Rc::new(CountingTransport::default());
        let token_session = RealtimeVoiceSession::new(
            RealtimeVoiceConfiguration::new("wss://api.openai.com/v1/realtime", "gpt-realtime-2.1")
                .provider(RealtimeProviderID::OpenAi),
            "key",
            audio.realtime(),
            Some(token_transport),
            |_| {},
        );
        token_session.set_metered_idle_timeout(Duration::from_millis(100));
        token_session.start();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!token_session.is_shut_down());
        token_session.stop();
        voice.session().stop();
    })
    .await;
}

struct ReadyTransport;

#[async_trait(?Send)]
impl RealtimeVoiceTransport for ReadyTransport {
    async fn connect(&self) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn send_audio(&self, _data: &[u8]) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn finish_input(
        &self,
        _tag: RealtimeVoicePacketTag,
        _request: &RealtimeVoiceResponseRequest,
    ) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn commit_input(&self, _tag: RealtimeVoicePacketTag) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn cancel_response(&self) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn send_text(&self, _text: &str, _request: &RealtimeVoiceResponseRequest) -> Result<(), RealtimeError> {
        Ok(())
    }

    async fn receive(&self) -> Result<RealtimeVoiceTransportEvent, RealtimeError> {
        tokio::time::sleep(Duration::from_secs(30)).await;
        Ok(RealtimeVoiceTransportEvent::Ignored)
    }

    async fn close(&self) {}
}

fn warmed_voice(audio: &TestAudio) -> RealtimeTalkVoice {
    let openai = RealtimeVoiceConfiguration::new("wss://api.openai.com/v1/realtime", "gpt-realtime-2.1")
        .provider(RealtimeProviderID::OpenAi);
    let mut options = RealtimeTalkVoiceOptions::new(Rc::new(NoInput));
    options.make_transport = Some(Rc::new(|| Rc::new(ReadyTransport) as Rc<dyn RealtimeVoiceTransport>));
    options.connect_budget = Duration::from_secs(2);
    RealtimeTalkVoice::new(&openai, "key", audio.realtime(), options)
}

const ROUTE_EVENTS: [AudioRouteEvent; 3] =
    [AudioRouteEvent::DevicesChanged, AudioRouteEvent::DefaultInputChanged(None), AudioRouteEvent::Muted(false)];

async fn send_routes(audio: &TestAudio) -> usize {
    for event in ROUTE_EVENTS {
        audio.input.send_route(event);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    audio.input.started.lock().unwrap().len()
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_route_change_never_opens_the_microphone_before_a_turn() {
    local(async {
        let audio = TestAudio::new();
        let voice = warmed_voice(&audio);
        voice.warm_up();
        let session = voice.session();
        assert!(
            realtime_support::wait_until(Duration::from_secs(2), move || session.state() == RealtimeVoiceSessionState::Listening)
                .await
        );
        assert!(audio.input.started.lock().unwrap().is_empty(), "warm-up opened the microphone");
        let opened = send_routes(&audio).await;
        voice.session().stop();
        assert_eq!(opened, 0, "a route change opened the microphone with no turn");
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_route_change_never_reopens_the_microphone_after_a_discarded_turn() {
    local(async {
        let audio = TestAudio::new();
        let voice = warmed_voice(&audio);
        voice.warm_up();
        let session = voice.session();
        assert!(
            realtime_support::wait_until(Duration::from_secs(2), move || session.state() == RealtimeVoiceSessionState::Listening)
                .await
        );
        voice.session().begin_input();
        assert_eq!(audio.input.started.lock().unwrap().len(), 1);
        assert_eq!(audio.input.feed(perry_platform::audio_input::AudioFrames {
            samples: vec![0.5; 160],
            format: perry_platform::audio_input::AudioFormat { sample_rate: 16_000, channels: 1 },
            timestamp: 0.0,
        }), 1);
        voice.session().discard_input();
        let opened = send_routes(&audio).await;
        voice.session().stop();
        assert_eq!(opened, 1, "a route change reopened the microphone after the turn was discarded");
    })
    .await;
}
