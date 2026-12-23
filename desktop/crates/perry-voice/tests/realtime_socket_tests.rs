mod realtime_support;

use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_platform::audio_input::{AudioFormat, AudioFrames, AudioRouteEvent};
use perry_voice::realtime::models::{RealtimeVoiceConfiguration, RealtimeVoiceEvent, RealtimeVoiceSessionState};
use perry_voice::realtime::pipeline::RealtimeVoiceTransport;
use perry_voice::realtime::responses::RealtimeVoiceResponseRequest;
use perry_voice::realtime::session::{RealtimeVoiceSession, pcm16_wire_bytes};
use perry_voice::realtime::talk_voice::{RealtimeTalkVoice, RealtimeTalkVoiceOptions, TalkSpeechError, TalkSpeechInput};
use perry_voice::realtime::transport::OpenAiCompatibleRealtimeVoiceTransport;
use realtime_support::server::{ScriptedServer, ServerOptions};
use realtime_support::*;
use serde_json::{Value, json};

const KEY: &str = "sk-test-0123456789abcdefSECRET";

type State = RealtimeVoiceSessionState;

struct NoInput;

#[async_trait(?Send)]
impl TalkSpeechInput for NoInput {
    async fn start(&self) -> Result<(), TalkSpeechError> {
        Ok(())
    }

    async fn finalize(&self) -> (String, Vec<SpokenWord>) {
        ("fallback".into(), Vec::new())
    }

    fn cancel(&self) {}
}

fn frames(value: f32) -> AudioFrames {
    AudioFrames { samples: vec![value; 480], format: AudioFormat { sample_rate: 24_000, channels: 1 }, timestamp: 0.0 }
}

fn pcm(value: f32) -> Vec<u8> {
    pcm16_wire_bytes(&frames(value))
}

fn transcribing_script() -> ServerOptions {
    ServerOptions {
        script: Rc::new(|message: &Value| match message["type"].as_str() {
            Some("input_audio_buffer.commit") => vec![
                json!({"type": "input_audio_buffer.committed", "item_id": "item_1"}).to_string(),
                json!({
                    "type": "conversation.item.input_audio_transcription.completed",
                    "item_id": "item_1",
                    "transcript": "hello there",
                })
                .to_string(),
            ],
            _ => Vec::new(),
        }),
        ..ServerOptions::default()
    }
}

fn responding_script() -> ServerOptions {
    ServerOptions {
        script: Rc::new(|message: &Value| match message["type"].as_str() {
            Some("response.create") => {
                let metadata = message["response"]["metadata"].clone();
                let audio = base64_pcm(0.25);
                vec![
                    json!({"type": "response.created", "response": {"id": "r1", "metadata": metadata}}).to_string(),
                    json!({"type": "response.output_audio.delta", "response_id": "r1", "delta": audio}).to_string(),
                    json!({"type": "response.output_audio.delta", "response_id": "r1", "delta": audio}).to_string(),
                ]
            }
            _ => Vec::new(),
        }),
        ..ServerOptions::default()
    }
}

fn base64_pcm(value: f32) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(pcm(value))
}

fn session_for(server: &ScriptedServer, audio: &TestAudio, events: &EventLog) -> RealtimeVoiceSession {
    RealtimeVoiceSession::new(
        RealtimeVoiceConfiguration::new(server.url.clone(), "test-model"),
        KEY,
        audio.realtime(),
        None,
        events.handler(),
    )
}

fn talk_voice_for(server: &ScriptedServer, audio: &TestAudio) -> RealtimeTalkVoice {
    let mut options = RealtimeTalkVoiceOptions::new(Rc::new(NoInput));
    options.finalize_budget = Duration::from_secs(2);
    RealtimeTalkVoice::new(&RealtimeVoiceConfiguration::new(server.url.clone(), "test-model"), KEY, audio.realtime(), options)
}

async fn reaches(session: &RealtimeVoiceSession, state: State) -> bool {
    let session = session.clone();
    wait_until(second(), move || session.state() == state).await
}

async fn microphone_closed(audio: &TestAudio) -> bool {
    let input = audio.input.clone();
    wait_until(second(), move || input.feed(frames(0.0)) == 0).await
}

#[tokio::test(flavor = "current_thread")]
async fn test_connects_with_the_bearer_key_and_sends_the_session_update_first() {
    local(async {
        let server = ScriptedServer::start(ServerOptions::default()).await;
        let audio = TestAudio::new();
        let events = EventLog::default();
        let session = session_for(&server, &audio, &events);

        session.start_without_input();
        assert!(reaches(&session, State::Listening).await);
        assert!(server.wait_for_message(0, "session.update").await);

        let connection = server.connection(0);
        assert_eq!(connection.headers.get("authorization").map(String::as_str), Some(format!("Bearer {KEY}").as_str()));
        assert_eq!(connection.headers.get("openai-beta"), None);
        let update = &connection.received[0];
        assert_eq!(update["type"], "session.update");
        assert!(update["session"].get("turn_detection").is_some_and(Value::is_null));
        assert!(!update.to_string().contains("tools"), "the voice session declares no tools: {update}");
        assert_eq!(events.events(), vec![RealtimeVoiceEvent::SessionReady]);
        session.stop();
        assert!(server.wait_for_closed(0, second()).await);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_the_api_key_never_reaches_debug_output_errors_or_state() {
    local(async {
        let server = ScriptedServer::start(ServerOptions::default()).await;
        let audio = TestAudio::new();
        let events = EventLog::default();
        let session = session_for(&server, &audio, &events);
        session.start_without_input();
        assert!(reaches(&session, State::Listening).await);

        server.send(
            json!({"type": "error", "error": {"message": format!("Incorrect API key provided: {KEY}. Check it.")}})
                .to_string(),
        );
        let log = events.clone();
        assert!(wait_until(second(), move || log.has_error()).await);
        assert_eq!(events.errors(), vec!["Incorrect API key provided: [redacted]. Check it.".to_owned()]);

        let configuration = RealtimeVoiceConfiguration::new(server.url.clone(), "test-model");
        let transport = OpenAiCompatibleRealtimeVoiceTransport::new(configuration.clone(), KEY);
        let request = OpenAiCompatibleRealtimeVoiceTransport::request(&configuration, KEY).unwrap();
        for text in [format!("{session:?}"), format!("{transport:?}"), format!("{configuration:?}"), format!("{request:?}")] {
            assert!(!text.contains(KEY), "the key leaked into {text}");
        }
        session.stop();

        let rejecting = ScriptedServer::start(ServerOptions {
            reject: Some((401, format!("Incorrect API key provided: {KEY}"))),
            ..ServerOptions::default()
        })
        .await;
        let rejected_events = EventLog::default();
        let rejected = session_for(&rejecting, &audio, &rejected_events);
        rejected.start();
        let log = rejected_events.clone();
        assert!(wait_until(second(), move || log.has_error()).await);
        for text in rejected_events.errors().into_iter().chain([format!("{:?}", rejected.state()), format!("{rejected:?}")]) {
            assert!(!text.contains(KEY), "the key leaked into {text}");
        }
        assert!(rejected.is_shut_down());
        assert!(audio.input.started.lock().unwrap().is_empty());
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_the_microphone_opens_only_for_a_user_turn_and_closes_when_the_turn_ends() {
    local(async {
        let server = ScriptedServer::start(transcribing_script()).await;
        let audio = TestAudio::new();
        let voice = talk_voice_for(&server, &audio);

        voice.warm_up();
        assert!(reaches(&voice.session(), State::Listening).await);
        assert!(audio.input.started.lock().unwrap().is_empty(), "warming up opened the microphone");
        assert_eq!(audio.input.feed(frames(0.5)), 0);

        voice.input().start().await.unwrap();
        assert_eq!(audio.input.started.lock().unwrap().len(), 1);
        assert_eq!(audio.input.feed(frames(0.5)), 1);
        let expected = pcm(0.5);
        assert!(server.wait_for(move |connections| connections[0].appended_audio() == expected).await);

        let (transcript, _) = voice.input().finalize().await;
        assert_eq!(transcript, "hello there");
        assert_eq!(audio.input.feed(frames(0.5)), 0, "the microphone stayed open after the turn ended");
        assert!(server.wait_for_message(0, "input_audio_buffer.commit").await);
        let types = server.connection(0).types();
        assert!(!types.contains(&"response.create".to_owned()), "a transcription turn asked for a reply: {types:?}");
        voice.session().stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_stop_mute_and_cancel_close_the_microphone_at_once() {
    local(async {
        let server = ScriptedServer::start(ServerOptions::default()).await;
        let audio = TestAudio::new();
        let voice = talk_voice_for(&server, &audio);
        voice.warm_up();
        assert!(reaches(&voice.session(), State::Listening).await);

        voice.input().start().await.unwrap();
        assert_eq!(audio.input.feed(frames(0.5)), 1);
        voice.input().cancel();
        assert_eq!(audio.input.feed(frames(0.5)), 0, "cancel left the microphone open");

        voice.input().start().await.unwrap();
        assert_eq!(audio.input.feed(frames(0.5)), 1);
        audio.input.send_route(AudioRouteEvent::Muted(true));
        assert!(microphone_closed(&audio).await, "mute left the microphone open");
        let sent = server.connection(0).appended_audio().len();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(server.connection(0).appended_audio().len(), sent, "audio was sent while muted");
        audio.input.send_route(AudioRouteEvent::DevicesChanged);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(audio.input.feed(frames(0.5)), 0, "a route change reopened the microphone while muted");

        audio.input.send_route(AudioRouteEvent::Muted(false));
        let input = audio.input.clone();
        assert!(wait_until(second(), move || input.feed(frames(0.5)) == 1).await, "unmuting did not reopen the turn");

        voice.session().stop();
        assert_eq!(audio.input.feed(frames(0.5)), 0, "stop left the microphone open");
        assert!(server.wait_for_closed(0, second()).await);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_ensure_listening_connects_without_opening_the_microphone() {
    local(async {
        let server = ScriptedServer::start(ServerOptions::default()).await;
        let audio = TestAudio::new();
        let voice = talk_voice_for(&server, &audio);

        assert!(voice.ensure_listening().await);
        assert!(server.wait_for_message(0, "session.update").await);
        assert!(audio.input.started.lock().unwrap().is_empty(), "connecting opened the microphone");
        assert_eq!(audio.input.feed(frames(0.5)), 0);
        voice.session().stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_press_started_session_opens_the_microphone_once_connected() {
    local(async {
        let server = ScriptedServer::start(ServerOptions::default()).await;
        let audio = TestAudio::new();
        let events = EventLog::default();
        let session = session_for(&server, &audio, &events);

        session.start();
        assert!(reaches(&session, State::Listening).await);
        assert_eq!(audio.input.started.lock().unwrap().len(), 1);
        assert_eq!(audio.input.feed(frames(0.5)), 1);
        session.discard_input();
        assert_eq!(audio.input.feed(frames(0.5)), 0, "discarding the turn left the microphone open");
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_provider_tool_calls_are_never_run_by_the_voice_session() {
    local(async {
        let server = ScriptedServer::start(ServerOptions {
            script: Rc::new(|message: &Value| {
                if message["type"] != "session.update" {
                    return Vec::new();
                }
                vec![
                    json!({"type": "response.function_call_arguments.delta", "call_id": "c1", "delta": "{\"x\":"}).to_string(),
                    json!({
                        "type": "response.function_call_arguments.done",
                        "call_id": "c1",
                        "name": "ui.click",
                        "arguments": "{\"x\":1}",
                    })
                    .to_string(),
                    json!({
                        "type": "response.output_item.done",
                        "item": {"type": "function_call", "name": "ui.click", "arguments": "{}"},
                    })
                    .to_string(),
                    json!({"type": "conversation.item.created", "item": {"type": "function_call", "name": "ui.click"}})
                        .to_string(),
                ]
            }),
            ..ServerOptions::default()
        })
        .await;
        let audio = TestAudio::new();
        let events = EventLog::default();
        let session = session_for(&server, &audio, &events);
        session.start_without_input();
        assert!(reaches(&session, State::Listening).await);
        tokio::time::sleep(Duration::from_millis(200)).await;

        assert_eq!(events.events(), vec![RealtimeVoiceEvent::SessionReady]);
        let types = server.connection(0).types();
        assert_eq!(types, vec!["session.update".to_owned()], "the session answered a tool call: {types:?}");
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_barge_in_cancels_the_reply_clears_input_and_stops_playback() {
    local(async {
        let server = ScriptedServer::start(responding_script()).await;
        let audio = TestAudio::new();
        let events = EventLog::default();
        let session = session_for(&server, &audio, &events);
        session.start_without_input();
        assert!(reaches(&session, State::Listening).await);

        assert!(session.speak_text("Reading your note.", true));
        let output = audio.output.clone();
        assert!(wait_until(second(), move || output.scheduled_count() == 2).await);
        assert_eq!(session.state(), State::Responding);
        assert_eq!(audio.output.playing_count(), 2);
        let request = server.connection(0).received.iter().find(|message| message["type"] == "response.create").cloned();
        let nonce = request.unwrap()["response"]["metadata"][RealtimeVoiceResponseRequest::METADATA_KEY].clone();
        assert!(nonce.as_str().is_some_and(|nonce| !nonce.is_empty()));

        session.begin_input();
        assert_eq!(audio.output.playing_count(), 0, "barge-in left the reply playing");
        assert!(events.events().contains(&RealtimeVoiceEvent::ResponseInterrupted(None)));
        assert!(server.wait_for_message(0, "input_audio_buffer.clear").await);
        let types = server.connection(0).types();
        let cancel = types.iter().position(|kind| kind == "response.cancel").expect("no response.cancel sent");
        let clear = types.iter().position(|kind| kind == "input_audio_buffer.clear").unwrap();
        assert!(cancel < clear, "{types:?}");
        assert_eq!(session.state(), State::Listening);
        assert_eq!(audio.input.feed(frames(0.5)), 1);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_audio_captured_while_a_reply_plays_is_not_sent() {
    local(async {
        let server = ScriptedServer::start(responding_script()).await;
        let audio = TestAudio::new();
        let events = EventLog::default();
        let session = session_for(&server, &audio, &events);
        session.start();
        assert!(reaches(&session, State::Listening).await);
        assert!(session.speak_text("Reading your note.", false));
        assert!(reaches(&session, State::Responding).await);

        assert_eq!(audio.input.feed(frames(0.5)), 1);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let types = server.connection(0).types();
        assert!(!types.contains(&"input_audio_buffer.append".to_owned()), "audio was sent during the reply: {types:?}");
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_reconnect_after_a_dropped_connection_sends_no_audio_from_before_the_drop() {
    local(async {
        let server = ScriptedServer::start(transcribing_script()).await;
        let audio = TestAudio::new();
        let voice = talk_voice_for(&server, &audio);
        voice.warm_up();
        assert!(reaches(&voice.session(), State::Listening).await);

        voice.input().start().await.unwrap();
        assert_eq!(audio.input.feed(frames(0.5)), 1);
        let before = pcm(0.5);
        assert!(server.wait_for(move |connections| connections[0].appended_audio() == before).await);

        server.drop_connection();
        let first = voice.session();
        let failed = first.clone();
        assert!(wait_until(second(), move || matches!(failed.state(), State::Failed(_))).await);
        assert_eq!(audio.input.feed(frames(0.5)), 0, "the microphone stayed open after the connection dropped");
        let (transcript, _) = voice.input().finalize().await;
        assert_eq!(transcript, "");

        voice.input().start().await.unwrap();
        assert!(!voice.session().ptr_eq(&first));
        assert!(server.wait_for(|connections| connections.len() == 2).await);
        assert_eq!(audio.input.feed(frames(-0.25)), 1);
        let after = pcm(-0.25);
        assert!(server.wait_for(move |connections| connections[1].appended_audio() == after).await);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let second_connection = server.connection(1);
        assert_eq!(second_connection.appended_audio(), pcm(-0.25), "audio from before the drop was replayed");
        assert_eq!(second_connection.types()[0], "session.update");
        voice.session().stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_failed_tls_handshake_is_reported_not_a_crash() {
    local(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::task::spawn_local(async move {
            while let Ok((stream, _)) = listener.accept().await {
                drop(stream);
            }
        });
        let audio = TestAudio::new();
        let events = EventLog::default();
        let session = RealtimeVoiceSession::new(
            RealtimeVoiceConfiguration::new(format!("wss://{address}/v1/realtime"), "test-model"),
            KEY,
            audio.realtime(),
            None,
            events.handler(),
        );
        session.start();
        let log = events.clone();
        assert!(wait_until(Duration::from_secs(5), move || log.has_error()).await);
        assert!(session.is_shut_down());
        assert!(!events.errors()[0].contains(KEY));
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_closing_the_transport_ends_a_pending_receive() {
    local(async {
        let server = ScriptedServer::start(ServerOptions::default()).await;
        let transport = Rc::new(OpenAiCompatibleRealtimeVoiceTransport::new(
            RealtimeVoiceConfiguration::new(server.url.clone(), "test-model"),
            KEY,
        ));
        transport.connect().await.unwrap();
        let receiving = tokio::task::spawn_local({
            let transport = transport.clone();
            async move { transport.receive().await }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        transport.close().await;
        let received = tokio::time::timeout(second(), receiving).await.expect("receive outlived close").unwrap();
        assert!(received.is_err());
        assert!(server.wait_for_closed(0, second()).await);
    })
    .await;
}

#[test]
fn test_capture_is_mixed_to_mono_and_resampled_to_the_wire_rate() {
    let stereo = AudioFrames {
        samples: [0.5f32, -0.5].repeat(960),
        format: AudioFormat { sample_rate: 48_000, channels: 2 },
        timestamp: 0.0,
    };
    let bytes = pcm16_wire_bytes(&stereo);
    assert_eq!(bytes.len(), 480 * 2);
    assert!(bytes.as_chunks::<2>().0.iter().all(|pair| i16::from_le_bytes(*pair) == 0));

    let loud = AudioFrames { samples: vec![2.0; 240], format: AudioFormat { sample_rate: 24_000, channels: 1 }, timestamp: 0.0 };
    let bytes = pcm16_wire_bytes(&loud);
    assert_eq!(bytes.len(), 480);
    assert_eq!(i16::from_le_bytes([bytes[0], bytes[1]]), i16::MAX);
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_rejected_handshake_shows_the_reason_with_the_key_redacted() {
    local(async {
        let rejecting = ScriptedServer::start(ServerOptions {
            reject: Some((401, format!("Incorrect API key provided: {KEY}"))),
            ..ServerOptions::default()
        })
        .await;
        let audio = TestAudio::new();
        let events = EventLog::default();
        let session = session_for(&rejecting, &audio, &events);
        session.start();
        let log = events.clone();
        assert!(wait_until(second(), move || log.has_error()).await);
        let errors = events.errors();
        assert!(
            errors.iter().any(|error| error.contains("401") && error.contains("Incorrect API key provided: [redacted]")),
            "the handshake error lost its reason: {errors:?}"
        );
        assert!(errors.iter().all(|error| !error.contains(KEY)), "the key leaked into {errors:?}");
    })
    .await;
}
