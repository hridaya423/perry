mod realtime_support;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use perry_core::network_endpoint_policy::NetworkEndpointError;
use perry_voice::realtime::ingress::{RealtimeVoiceAudioIngress, RealtimeVoiceAudioPacket};
use perry_voice::realtime::ledger::{RealtimeTaskLedger, RealtimeTaskSnapshot, RealtimeWorkerRole};
use perry_voice::realtime::models::{
    RealtimeError, RealtimeFirstAudioTimer, RealtimeVoiceConfiguration, RealtimeVoiceError, RealtimeVoiceEvent,
    RealtimeVoiceProtocolMode, RealtimeVoiceSessionState,
};
use perry_voice::realtime::pipeline::{CommitResult, EnqueueResult, RealtimeVoicePipeline, RealtimeVoiceTransport};
use perry_voice::realtime::provider::{RealtimeProvider, RealtimeVoicePreferences};
use perry_voice::realtime::responses::{
    Admission, DispatchResult, RealtimeVoiceCommitBarrier, RealtimeVoiceOutputReservationLedger,
    RealtimeVoicePacketTag, RealtimeVoiceResponseRequest, RealtimeVoiceResponseTracker,
    RealtimeVoiceTranscriptCorrelation, RealtimeVoiceTranscriptSource, RealtimeVoiceTransportCorrelation,
    RealtimeVoiceTransportEvent, TranscriptResult,
};
use perry_voice::realtime::session::RealtimeVoiceSession;
use perry_voice::realtime::transport::OpenAiCompatibleRealtimeVoiceTransport;
use realtime_support::*;
use serde_json::Value;

type Event = RealtimeVoiceEvent;
type State = RealtimeVoiceSessionState;

fn tag(session: i64, utterance: i64) -> RealtimeVoicePacketTag {
    RealtimeVoicePacketTag::new(session, utterance)
}

fn packet(data: &[u8], session: i64, utterance: i64) -> RealtimeVoiceAudioPacket {
    RealtimeVoiceAudioPacket { data: data.to_vec(), session_id: session, utterance_generation: utterance }
}

fn header(request: &tokio_tungstenite::tungstenite::handshake::client::Request, name: &str) -> Option<String> {
    request.headers().get(name).map(|value| value.to_str().unwrap().to_owned())
}

fn example_transport() -> OpenAiCompatibleRealtimeVoiceTransport {
    OpenAiCompatibleRealtimeVoiceTransport::new(example_configuration(), "fixture")
}

fn worker_finished(role: RealtimeWorkerRole) -> (Rc<Cell<bool>>, impl Fn(RealtimeTaskSnapshot) + 'static) {
    let finished = Rc::new(Cell::new(false));
    let saw = Cell::new(false);
    let flag = finished.clone();
    let handler = move |snapshot: RealtimeTaskSnapshot| {
        let role = role.raw_value();
        if snapshot.started_by_role.get(role).copied().unwrap_or(0) > 0 {
            saw.set(true);
        }
        if saw.get() && !snapshot.active_by_role.contains_key(role) {
            flag.set(true);
        }
    };
    (finished, handler)
}

async fn fulfilled(flag: &Rc<Cell<bool>>) -> bool {
    let flag = flag.clone();
    wait_until(second(), move || flag.get()).await
}

async fn error_reported(events: &EventLog) -> bool {
    let events = events.clone();
    wait_until(second(), move || events.has_error()).await
}

#[test]
fn test_openai_connections_use_the_current_interface_unless_beta_is_chosen() {
    let openai = "wss://api.openai.com/v1/realtime";
    let automatic = OpenAiCompatibleRealtimeVoiceTransport::request(
        &RealtimeVoiceConfiguration::new(openai, "gpt-realtime-2.1"),
        "key",
    )
    .unwrap();
    assert_eq!(header(&automatic, "OpenAI-Beta"), None);
    assert_eq!(header(&automatic, "Authorization").as_deref(), Some("Bearer key"));
    let beta = OpenAiCompatibleRealtimeVoiceTransport::request(
        &RealtimeVoiceConfiguration::new(openai, "gpt-realtime-2.1").protocol_mode(RealtimeVoiceProtocolMode::OpenAiBeta),
        "key",
    )
    .unwrap();
    assert_eq!(header(&beta, "OpenAI-Beta").as_deref(), Some("realtime=v1"));
}

#[test]
fn test_transcription_model_comes_from_the_configuration() {
    let transport = OpenAiCompatibleRealtimeVoiceTransport::new(
        RealtimeVoiceConfiguration::new("wss://api.openai.com/v1/realtime", "gpt-realtime-2.1")
            .transcription_model("gpt-transcribe"),
        "key",
    );
    let payload = transport.session_update_payload();
    let input = &payload["session"]["audio"]["input"];
    assert_eq!(input["transcription"]["model"].as_str(), Some("gpt-transcribe"));
    assert!(input.get("turn_detection").is_some_and(Value::is_null));
}

#[test]
fn test_openai_defaults_to_the_supported_realtime_model() {
    let mut preferences = RealtimeVoicePreferences {
        endpoint: Some("wss://api.openai.com/v1/realtime".into()),
        provider: None,
        ..RealtimeVoicePreferences::default()
    };
    for stored in ["", "gpt-realtime"] {
        preferences.model = Some(stored.into());
        let model = RealtimeProvider::current(&preferences)
            .and_then(|provider| provider.configuration(&preferences))
            .map(|configuration| configuration.model);
        assert_eq!(model.as_deref(), Some("gpt-realtime-2.1"), "stored \"{stored}\"");
    }
    preferences.model = Some("gpt-realtime-2.1-mini".into());
    let model = RealtimeProvider::current(&preferences)
        .and_then(|provider| provider.configuration(&preferences))
        .map(|configuration| configuration.model);
    assert_eq!(model.as_deref(), Some("gpt-realtime-2.1-mini"));
}

#[test]
fn test_provider_json_keeps_late_transcripts_bound_to_their_original_utterance() {
    let transport = example_transport();
    let old_tag = tag(1, 1);
    let new_tag = tag(1, 2);
    transport.prepare_commit_fixture(old_tag).unwrap();
    transport.prepare_commit_fixture(new_tag).unwrap();
    for json in [
        r#"{"type":"input_audio_buffer.committed","item_id":"old"}"#,
        r#"{"type":"input_audio_buffer.committed","item_id":"old"}"#,
        r#"{"type":"input_audio_buffer.committed","item_id":"new"}"#,
    ] {
        assert_eq!(transport.decode_event(json.as_bytes()).unwrap(), RealtimeVoiceTransportEvent::Ignored);
    }
    let old_final = transport
        .decode_event(
            br#"{"type":"conversation.item.input_audio_transcription.completed","item_id":"old","transcript":"old command"}"#,
        )
        .unwrap();
    let new_delta = transport
        .decode_event(br#"{"type":"conversation.item.input_audio_transcription.delta","item_id":"new","delta":"new"}"#)
        .unwrap();
    let new_final = transport
        .decode_event(
            br#"{"type":"conversation.item.input_audio_transcription.completed","item_id":"new","transcript":"new command"}"#,
        )
        .unwrap();

    assert_eq!(
        old_final,
        RealtimeVoiceTransportEvent::TranscriptFinal("old command".into(), RealtimeVoiceTranscriptCorrelation::Matched(old_tag))
    );
    assert_eq!(
        new_delta,
        RealtimeVoiceTransportEvent::TranscriptDelta("new".into(), RealtimeVoiceTranscriptCorrelation::Matched(new_tag))
    );
    assert_eq!(
        new_final,
        RealtimeVoiceTransportEvent::TranscriptFinal("new command".into(), RealtimeVoiceTranscriptCorrelation::Matched(new_tag))
    );
    let mut barrier = RealtimeVoiceCommitBarrier::default();
    barrier.advance(new_tag);
    for event in [&old_final, &new_final, &new_final] {
        let RealtimeVoiceTransportEvent::TranscriptFinal(text, RealtimeVoiceTranscriptCorrelation::Matched(tag)) = event
        else {
            panic!("Expected correlated final");
        };
        let result = barrier.offer_transcript(text, RealtimeVoiceTranscriptSource::Realtime, *tag);
        assert!(!matches!(result, TranscriptResult::Committed(_)), "Dispatched before local input commit");
    }
    let commit = barrier.mark_input_committed(new_tag).unwrap();
    assert_eq!(commit.text, "new command");
    assert_eq!(barrier.dispatch(&commit), DispatchResult::Dispatched);
    assert_eq!(barrier.mark_input_committed(new_tag), None);
}

#[test]
fn test_provider_json_cannot_assign_missing_or_unknown_item_ids_to_pending_input() {
    let transport = example_transport();
    transport.prepare_commit_fixture(tag(1, 1)).unwrap();
    let missing_id = transport
        .decode_event(br#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"unidentified"}"#)
        .unwrap();
    let unknown_id = transport
        .decode_event(
            br#"{"type":"conversation.item.input_audio_transcription.completed","item_id":"unknown","transcript":"unidentified"}"#,
        )
        .unwrap();
    assert_eq!(
        missing_id,
        RealtimeVoiceTransportEvent::TranscriptFinal("unidentified".into(), RealtimeVoiceTranscriptCorrelation::Uncorrelated(None))
    );
    assert_eq!(
        unknown_id,
        RealtimeVoiceTransportEvent::TranscriptFinal(
            "unidentified".into(),
            RealtimeVoiceTranscriptCorrelation::Uncorrelated(Some("unknown".into()))
        )
    );
    for json in ["{", "[]", "null"] {
        assert!(transport.decode_event(json.as_bytes()).is_err(), "Malformed provider JSON was accepted");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn test_receiver_retains_final_transcript_after_audio_ends_and_rejects_stale_text() {
    local(async {
        let second_response_gate = SendGate::new();
        let configuration = example_configuration();
        let frames = [
            created("first"),
            r#"{"type":"response.output_audio.done","response_id":"first"}"#.into(),
            r#"{"type":"response.output_audio_transcript.done","response_id":"first","transcript":"First answer"}"#.into(),
            r#"{"type":"response.done","response":{"id":"first","status":"completed"}}"#.into(),
            created("second"),
            r#"{"type":"response.output_audio_transcript.delta","response_id":"first","delta":"Stale delta"}"#.into(),
            r#"{"type":"response.output_audio_transcript.done","response_id":"first","transcript":"Stale final"}"#.into(),
            r#"{"type":"response.output_audio_transcript.delta","delta":"Missing identity"}"#.into(),
            r#"{"type":"response.output_audio_transcript.delta","response_id":"second","delta":"Second"}"#.into(),
            r#"{"type":"response.output_audio_transcript.done","response_id":"second","transcript":"Second answer"}"#.into(),
            r#"{"type":"response.done","response":{"id":"second","status":"completed"}}"#.into(),
        ];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions {
                accepts_text: true,
                receive_gates: HashMap::from([(4, second_response_gate.clone())]),
                ..FixtureOptions::default()
            },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        let first_request_ready = begin_fixture_text_request(&session, &transport, "first request").await;
        assert!(first_request_ready);

        let receiver = tokio::task::spawn_local({
            let session = session.clone();
            async move { session.receive_current_fixture_events().await }
        });
        assert!(second_response_gate.wait_until_blocked().await);
        session.speak_text("second request", true);
        assert!(transport.wait_until_request_count(2).await);
        second_response_gate.open();
        receiver.await.unwrap();

        assert_eq!(
            events.events(),
            vec![
                Event::ResponseStarted(Some("first".into())),
                Event::AssistantTranscriptFinal("First answer".into(), Some("first".into())),
                Event::ResponseFinished(Some("first".into())),
                Event::ResponseStarted(Some("second".into())),
                Event::AssistantTranscriptDelta("Second".into(), Some("second".into())),
                Event::AssistantTranscriptFinal("Second answer".into(), Some("second".into())),
                Event::ResponseFinished(Some("second".into())),
            ]
        );
        assert_eq!(session.state(), State::Listening);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_actual_receiver_drops_late_assistant_transcript_after_cancellation() {
    local(async {
        let gate = SendGate::new();
        let cancel_gate = SendGate::new();
        let configuration = example_configuration();
        let frames = [
            created("first"),
            r#"{"type":"response.output_audio_transcript.done","response_id":"first","transcript":"Late answer"}"#.into(),
            r#"{"type":"response.done","response":{"id":"first","status":"completed"}}"#.into(),
        ];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions {
                receive_gate: Some(gate.clone()),
                cancel_response_gate: Some(cancel_gate.clone()),
                accepts_text: true,
                ..FixtureOptions::default()
            },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        assert!(begin_fixture_text_request(&session, &transport, "first request").await);
        let receiver = tokio::task::spawn_local({
            let session = session.clone();
            async move { session.receive_current_fixture_events().await }
        });
        assert!(gate.wait_until_blocked().await);
        session.cancel_current_response();
        assert!(cancel_gate.wait_until_open().await);
        gate.open();
        receiver.await.unwrap();

        assert_eq!(events.events(), vec![Event::ResponseStarted(Some("first".into())), Event::ResponseInterrupted(None)]);
        assert_eq!(
            transport.operation_log(),
            vec![ResponseOperation::SendText("first request".into()), ResponseOperation::CancelResponse]
        );
        assert_eq!(session.state(), State::Listening);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_begin_input_without_audio_graph_reports_audio_start_failure() {
    local(async {
        let cancel_gate = SendGate::new();
        let configuration = example_configuration();
        let frames = [created("first")];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions { cancel_response_gate: Some(cancel_gate.clone()), accepts_text: true, ..FixtureOptions::default() },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());
        let audio_start_calls = Rc::new(Cell::new(0));
        let calls = audio_start_calls.clone();
        session.set_audio_start_override_for_testing(Some(Box::new(move || {
            calls.set(calls.get() + 1);
            Err(RealtimeVoiceError::AudioUnavailable.into())
        })));

        assert!(begin_fixture_text_request(&session, &transport, "first request").await);
        session.receive_current_fixture_events().await;
        assert_eq!(events.events(), vec![Event::ResponseStarted(Some("first".into()))]);

        session.begin_input();
        let cancel_sent = cancel_gate.wait_until_open().await;

        assert!(cancel_sent);
        assert_eq!(audio_start_calls.get(), 1);
        assert_eq!(session.state(), State::Failed(RealtimeVoiceError::AudioUnavailable.to_string()));
        assert_eq!(
            events.events(),
            vec![
                Event::ResponseStarted(Some("first".into())),
                Event::ResponseInterrupted(None),
                Event::Error(RealtimeVoiceError::AudioUnavailable.to_string()),
            ]
        );
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_begin_input_cancels_pending_text_response_before_provider_starts_it() {
    local(async {
        let cancel_gate = SendGate::new();
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &[],
            FixtureOptions { cancel_response_gate: Some(cancel_gate.clone()), accepts_text: true, ..FixtureOptions::default() },
        );
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, |_| {});
        session.set_audio_start_override_for_testing(Some(Box::new(|| Ok(()))));

        assert!(begin_fixture_text_request(&session, &transport, "pending answer").await);
        assert_eq!(session.state(), State::Listening);

        session.begin_input();

        assert!(cancel_gate.wait_until_open().await);
        assert_eq!(
            transport.operation_log(),
            vec![ResponseOperation::SendText("pending answer".into()), ResponseOperation::CancelResponse]
        );
        assert_eq!(session.state(), State::Listening);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_failed_text_send_terminates_session_and_clears_pending_state() {
    local(async {
        let configuration = example_configuration();
        let frames = [created("failed-text")];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions {
                accepts_text: true,
                send_text_error: Some(FixtureTransportError::TextSend),
                ..FixtureOptions::default()
            },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());
        let (ingress_finished, handler) = worker_finished(RealtimeWorkerRole::AudioIngress);
        session.set_task_snapshot_handler(handler);

        session.begin_empty_input_fixture();
        let ingress = Arc::new(RealtimeVoiceAudioIngress::new(1));
        session.install_audio_ingress_fixture_for_testing(ingress);
        session.submit_transcript("partial", RealtimeVoiceTranscriptSource::Realtime);
        session.speak_text("failed text", true);

        assert!(transport.wait_until_request_count(1).await);
        assert!(error_reported(&events).await);
        assert!(fulfilled(&ingress_finished).await);
        assert!(transport.wait_until_close_count(1).await);
        assert_eq!(transport.close_call_count(), 1);

        session.submit_transcript("late", RealtimeVoiceTranscriptSource::Realtime);
        session.receive_current_fixture_events().await;

        assert_eq!(session.state(), State::Failed(FixtureTransportError::TextSend.message()));
        assert_eq!(events.events(), vec![Event::Error(FixtureTransportError::TextSend.message())]);
        assert_eq!(transport.operation_log(), vec![ResponseOperation::SendText("failed text".into())]);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_pipeline_failure_and_callback_stop_close_transport_once() {
    local(async {
        let close_gate = SendGate::new();
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &[],
            FixtureOptions {
                accepts_text: true,
                send_text_error: Some(FixtureTransportError::TextSend),
                close_gate: Some(close_gate.clone()),
                ..FixtureOptions::default()
            },
        );
        let failed = Rc::new(Cell::new(false));
        let slot: Rc<RefCell<Option<RealtimeVoiceSession>>> = Rc::default();
        let audio = TestAudio::new();
        let session = {
            let slot = slot.clone();
            let failed = failed.clone();
            fixture_session(&configuration, transport.clone(), &audio, move |event| {
                if matches!(event, Event::Error(_)) {
                    let session = slot.borrow().clone();
                    if let Some(session) = session {
                        session.stop();
                    }
                    failed.set(true);
                }
            })
        };
        *slot.borrow_mut() = Some(session.clone());

        session.begin_empty_input_fixture();
        session.speak_text("failed text", true);

        assert!(transport.wait_until_request_count(1).await);
        assert!(fulfilled(&failed).await);
        assert!(transport.wait_until_close_count(1).await);
        assert_eq!(transport.close_call_count(), 1);

        close_gate.open();
        yield_now().await;
        assert_eq!(transport.close_call_count(), 1);
        session.stop();
        slot.borrow_mut().take();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_stopped_pipeline_failure_does_not_report_late_error_or_close_again() {
    local(async {
        let send_error_gate = SendGate::new();
        let close_gate = SendGate::new();
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &[],
            FixtureOptions {
                accepts_text: true,
                send_text_error: Some(FixtureTransportError::TextSend),
                send_text_error_gate: Some(send_error_gate.clone()),
                close_gate: Some(close_gate.clone()),
                ..FixtureOptions::default()
            },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        session.begin_empty_input_fixture();
        session.speak_text("delayed failure", true);
        assert!(transport.wait_until_request_count(1).await);
        assert!(send_error_gate.wait_until_blocked().await);

        session.stop();
        assert!(transport.wait_until_close_count(1).await);
        send_error_gate.open();
        assert!(transport.wait_until_failed_text_send_count(1).await);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!events.has_error());
        assert!(events.events().is_empty());

        close_gate.open();
        yield_now().await;
        assert_eq!(transport.close_call_count(), 1);
        assert_eq!(session.state(), State::Idle);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_failed_response_cancellation_terminates_session_and_rejects_late_response() {
    local(async {
        let configuration = example_configuration();
        let frames = [created("late-cancel")];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions {
                accepts_text: true,
                cancel_response_error: Some(FixtureTransportError::ResponseCancellation),
                ..FixtureOptions::default()
            },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        assert!(begin_fixture_text_request(&session, &transport, "cancel me").await);

        session.cancel_current_response();
        assert!(error_reported(&events).await);
        assert!(transport.wait_until_close_count(1).await);
        assert_eq!(transport.close_call_count(), 1);
        session.receive_current_fixture_events().await;

        assert_eq!(session.state(), State::Failed(FixtureTransportError::ResponseCancellation.message()));
        assert_eq!(
            events.events(),
            vec![Event::ResponseInterrupted(None), Event::Error(FixtureTransportError::ResponseCancellation.message())]
        );
        assert_eq!(
            transport.operation_log(),
            vec![ResponseOperation::SendText("cancel me".into()), ResponseOperation::CancelResponse]
        );
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_failed_audio_send_stops_ingress_and_fails_transcript_barrier() {
    local(async {
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &[],
            FixtureOptions {
                accepts_audio: true,
                audio_error: Some(FixtureTransportError::AudioSend),
                ..FixtureOptions::default()
            },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());
        let (ingress_finished, handler) = worker_finished(RealtimeWorkerRole::AudioIngress);
        session.set_task_snapshot_handler(handler);

        session.begin_empty_input_fixture();
        let ingress = Arc::new(RealtimeVoiceAudioIngress::new(2));
        session.install_audio_ingress_fixture_for_testing(ingress.clone());
        session.submit_transcript("partial", RealtimeVoiceTranscriptSource::Realtime);
        ingress.yield_packet(packet(&[1, 0], 1, 1));

        assert!(transport.wait_until_audio_count(1, second()).await);
        assert!(error_reported(&events).await);
        assert!(fulfilled(&ingress_finished).await);
        assert!(transport.wait_until_close_count(1).await);
        assert_eq!(transport.close_call_count(), 1);
        ingress.yield_packet(packet(&[2, 0], 1, 1));
        yield_now().await;
        session.submit_transcript("late", RealtimeVoiceTranscriptSource::Realtime);

        assert_eq!(session.state(), State::Failed(FixtureTransportError::AudioSend.message()));
        assert_eq!(events.events(), vec![Event::Error(FixtureTransportError::AudioSend.message())]);
        assert_eq!(transport.audio_payloads(), vec![vec![1, 0]]);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_speak_text_while_listening_without_audio_graph_sends_text() {
    local(async {
        let text_gate = SendGate::new();
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &[],
            FixtureOptions { send_text_gate: Some(text_gate.clone()), accepts_text: true, ..FixtureOptions::default() },
        );
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, |_| {});

        session.begin_empty_input_fixture();
        session.speak_text("read this", true);
        let text_sent = text_gate.wait_until_open().await;

        assert!(text_sent);
        assert_eq!(transport.operation_log(), vec![ResponseOperation::SendText("read this".into())]);
        let requests = transport.response_request_log();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].tag, tag(1, 1));
        assert!(!requests[0].nonce.is_empty());
        assert_eq!(requests[0].metadata().get(METADATA_KEY), Some(&requests[0].nonce));
        assert_eq!(session.state(), State::Listening);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_begin_input_preserves_cancellation_queued_behind_audio() {
    local(async {
        let audio_gate = SendGate::new();
        let cancel_gate = SendGate::new();
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &[],
            FixtureOptions {
                cancel_response_gate: Some(cancel_gate.clone()),
                accepts_text: true,
                audio_gate: Some(audio_gate.clone()),
                accepts_audio: true,
                ..FixtureOptions::default()
            },
        );
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, |_| {});
        session.set_audio_start_override_for_testing(Some(Box::new(|| Ok(()))));
        assert!(begin_fixture_text_request(&session, &transport, "pending").await);
        let ingress = Arc::new(RealtimeVoiceAudioIngress::new(2));
        session.install_audio_ingress_fixture_for_testing(ingress.clone());
        ingress.yield_packet(packet(&[0, 0], 1, 1));
        assert!(audio_gate.wait_until_blocked().await);

        session.cancel_current_response();
        session.begin_input();
        audio_gate.open();

        assert!(cancel_gate.wait_until_open().await);
        assert_eq!(
            transport.operation_log(),
            vec![ResponseOperation::SendText("pending".into()), ResponseOperation::CancelResponse]
        );
        assert_eq!(session.state(), State::Listening);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_each_pending_text_replacement_cancels_its_predecessor() {
    local(async {
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &[],
            FixtureOptions { cancel_response_gate: Some(SendGate::new()), accepts_text: true, ..FixtureOptions::default() },
        );
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, |_| {});

        assert!(begin_fixture_text_request(&session, &transport, "first").await);
        session.speak_text("second", true);
        assert!(transport.wait_until_request_count(2).await);
        session.speak_text("third", true);
        assert!(transport.wait_until_request_count(3).await);

        assert_eq!(
            transport.operation_log(),
            vec![
                ResponseOperation::SendText("first".into()),
                ResponseOperation::CancelResponse,
                ResponseOperation::SendText("second".into()),
                ResponseOperation::CancelResponse,
                ResponseOperation::SendText("third".into()),
            ]
        );
        let nonces: HashSet<String> = transport.response_request_log().into_iter().map(|request| request.nonce).collect();
        assert_eq!(nonces.len(), 3);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_speak_text_while_responding_without_audio_graph_preserves_response_cancellation() {
    local(async {
        let gate = SendGate::new();
        let cancel_gate = SendGate::new();
        let text_gate = SendGate::new();
        let configuration = example_configuration();
        let frames = [
            created("first"),
            r#"{"type":"response.output_audio_transcript.done","response_id":"first","transcript":"Canceled answer"}"#.into(),
        ];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions {
                receive_gate: Some(gate.clone()),
                cancel_response_gate: Some(cancel_gate.clone()),
                send_text_gate: Some(text_gate.clone()),
                accepts_text: true,
                ..FixtureOptions::default()
            },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        assert!(begin_fixture_text_request(&session, &transport, "first request").await);
        let receiver = tokio::task::spawn_local({
            let session = session.clone();
            async move { session.receive_current_fixture_events().await }
        });
        assert!(gate.wait_until_blocked().await);

        session.speak_text("read this", true);
        let cancel_sent = cancel_gate.wait_until_open().await;
        let text_sent = transport.wait_until_request_count(2).await;

        assert!(cancel_sent);
        assert!(text_sent);
        assert_eq!(
            transport.operation_log(),
            vec![
                ResponseOperation::SendText("first request".into()),
                ResponseOperation::CancelResponse,
                ResponseOperation::SendText("read this".into()),
            ]
        );
        assert_eq!(events.events(), vec![Event::ResponseStarted(Some("first".into())), Event::ResponseInterrupted(None)]);
        assert_eq!(session.state(), State::Listening);
        gate.open();
        receiver.await.unwrap();
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_speech_started_without_audio_graph_preserves_listening_state() {
    local(async {
        let gate = SendGate::new();
        let configuration = example_configuration();
        let frames = [created("first"), r#"{"type":"input_audio_buffer.speech_started"}"#.into()];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions { receive_gate: Some(gate.clone()), accepts_text: true, ..FixtureOptions::default() },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        assert!(begin_fixture_text_request(&session, &transport, "first request").await);
        let receiver = tokio::task::spawn_local({
            let session = session.clone();
            async move { session.receive_current_fixture_events().await }
        });
        assert!(gate.wait_until_blocked().await);
        gate.open();
        receiver.await.unwrap();

        assert_eq!(events.events(), vec![Event::ResponseStarted(Some("first".into())), Event::SpeechStarted]);
        assert_eq!(session.state(), State::Listening);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_response_interrupted_without_audio_graph_preserves_listening_state() {
    local(async {
        let configuration = example_configuration();
        let frames = [created("first"), r#"{"type":"response.cancelled","response_id":"first"}"#.into()];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions { accepts_text: true, ..FixtureOptions::default() },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        assert!(begin_fixture_text_request(&session, &transport, "first request").await);
        session.receive_current_fixture_events().await;

        assert_eq!(
            events.events(),
            vec![Event::ResponseStarted(Some("first".into())), Event::ResponseInterrupted(Some("first".into()))]
        );
        assert_eq!(session.state(), State::Listening);
        session.stop();
    })
    .await;
}

#[test]
fn test_provider_json_rejects_canceled_response_transcript_after_new_response() {
    let transport = example_transport();
    let mut tracker = RealtimeVoiceResponseTracker::default();
    let old_request = RealtimeVoiceResponseRequest::with_nonce(tag(1, 1), "old-request");
    assert!(tracker.authorize(&old_request));
    assert_eq!(tracker.admit(Some("response-old"), Some(&old_request.metadata())), Admission::Accepted(old_request));
    tracker.cancel();
    let new_request = RealtimeVoiceResponseRequest::with_nonce(tag(1, 2), "new-request");
    assert!(tracker.authorize(&new_request));
    assert_eq!(tracker.admit(Some("response-new"), Some(&new_request.metadata())), Admission::Accepted(new_request));

    let event = transport
        .decode_event(br#"{"type":"response.output_audio_transcript.done","response_id":"response-old","transcript":"old reply"}"#)
        .unwrap();
    let RealtimeVoiceTransportEvent::AssistantTranscriptFinal(text, response_id) = event else {
        panic!("Expected assistant transcript final");
    };
    assert_eq!(text, "old reply");
    assert_eq!(response_id.as_deref(), Some("response-old"));
    assert!(!tracker.accepts(response_id.as_deref()));
    assert!(tracker.accepts(Some("response-new")));
}

#[test]
fn test_provider_json_rejects_completed_response_transcript_after_new_response() {
    let transport = example_transport();
    let mut tracker = RealtimeVoiceResponseTracker::default();
    let old_request = RealtimeVoiceResponseRequest::with_nonce(tag(1, 1), "old-request");
    assert!(tracker.authorize(&old_request));
    assert_eq!(tracker.admit(Some("response-old"), Some(&old_request.metadata())), Admission::Accepted(old_request));
    assert!(tracker.finish(Some("response-old")));
    let new_request = RealtimeVoiceResponseRequest::with_nonce(tag(1, 2), "new-request");
    assert!(tracker.authorize(&new_request));
    assert_eq!(tracker.admit(Some("response-new"), Some(&new_request.metadata())), Admission::Accepted(new_request));

    let event = transport
        .decode_event(br#"{"type":"response.output_audio_transcript.delta","response_id":"response-old","delta":"old"}"#)
        .unwrap();
    let RealtimeVoiceTransportEvent::AssistantTranscriptDelta(text, response_id) = event else {
        panic!("Expected assistant transcript delta");
    };
    assert_eq!(text, "old");
    assert_eq!(response_id.as_deref(), Some("response-old"));
    assert!(!tracker.accepts(response_id.as_deref()));
    assert!(tracker.accepts(Some("response-new")));
}

#[test]
fn test_provider_json_requires_response_id_for_assistant_transcript_delivery() {
    let transport = example_transport();
    let mut tracker = RealtimeVoiceResponseTracker::default();
    let request = RealtimeVoiceResponseRequest::with_nonce(tag(1, 1), "current-request");
    assert!(tracker.authorize(&request));
    assert_eq!(tracker.admit(Some("response-current"), Some(&request.metadata())), Admission::Accepted(request));

    let event = transport.decode_event(br#"{"type":"response.output_audio_transcript.delta","delta":"unidentified"}"#).unwrap();
    let RealtimeVoiceTransportEvent::AssistantTranscriptDelta(text, response_id) = event else {
        panic!("Expected assistant transcript delta");
    };
    assert_eq!(text, "unidentified");
    assert_eq!(response_id, None);
    assert!(!tracker.accepts(response_id.as_deref()));
    assert!(!tracker.accepts(None));
    assert_eq!(tracker.authorized_request_count(), 1);
}

#[test]
fn test_response_tracker_bounds_pending_requests_and_cancels_exact_request() {
    let mut tracker = RealtimeVoiceResponseTracker::default();
    let first = RealtimeVoiceResponseRequest::with_nonce(tag(1, 1), "first-request");
    let second = RealtimeVoiceResponseRequest::with_nonce(tag(1, 1), "second-request");

    assert!(tracker.authorize(&first));
    assert!(!tracker.authorize(&second));
    assert_eq!(tracker.authorized_request_count(), 1);
    tracker.cancel_request(&first);
    assert_eq!(tracker.authorized_request_count(), 0);
    assert!(tracker.authorize(&second));
    tracker.cancel_tag(second.tag);
    assert_eq!(tracker.authorized_request_count(), 0);
}

#[test]
fn test_response_tracker_keeps_active_response_across_duplicate_and_mismatched_created_events() {
    let mut tracker = RealtimeVoiceResponseTracker::default();
    let request = RealtimeVoiceResponseRequest::with_nonce(tag(1, 1), "active-request");

    assert!(tracker.authorize(&request));
    assert_eq!(tracker.admit(Some("active"), Some(&request.metadata())), Admission::Accepted(request.clone()));
    assert_eq!(tracker.admit(Some("active"), Some(&request.metadata())), Admission::DuplicateActive);
    let other = BTreeMap::from([(METADATA_KEY.to_owned(), "other-request".to_owned())]);
    assert_eq!(tracker.admit(Some("other"), Some(&other)), Admission::ActiveResponse);
    assert!(tracker.accepts_for_tag(Some("active"), request.tag));
    assert!(!tracker.accepts_for_tag(Some("other"), request.tag));
}

#[tokio::test(flavor = "current_thread")]
async fn test_late_canceled_response_created_does_not_error_or_stop_replacement_response() {
    local(async {
        let response_gate = SendGate::new();
        let cancel_gate = SendGate::new();
        let configuration = example_configuration();
        let frames =
            [response_created_frame("old", Some(FIRST_RESPONSE_REQUEST_TOKEN_PLACEHOLDER)), created("new")];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions {
                cancel_response_gate: Some(cancel_gate.clone()),
                accepts_text: true,
                receive_gates: HashMap::from([(0, response_gate.clone())]),
                ..FixtureOptions::default()
            },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        assert!(begin_fixture_text_request(&session, &transport, "old request").await);
        let receiver = tokio::task::spawn_local({
            let session = session.clone();
            async move { session.receive_current_fixture_events().await }
        });
        assert!(response_gate.wait_until_blocked().await);

        session.cancel_current_response();
        assert!(cancel_gate.wait_until_open().await);
        session.speak_text("new request", true);
        assert!(transport.wait_until_request_count(2).await);
        let requests = transport.response_request_log();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].tag, requests[1].tag);
        assert_ne!(requests[0].nonce, requests[1].nonce);
        response_gate.open();
        receiver.await.unwrap();

        assert_eq!(events.events(), vec![Event::ResponseInterrupted(None), Event::ResponseStarted(Some("new".into()))]);
        assert!(!events.has_error());
        assert_eq!(session.state(), State::Responding);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_missing_response_metadata_for_pending_request_reports_correlation_failure() {
    local(async {
        let configuration = example_configuration();
        let frames = [response_created_frame("missing", None)];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions { accepts_text: true, ..FixtureOptions::default() },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        assert!(begin_fixture_text_request(&session, &transport, "fixture request").await);
        session.receive_current_fixture_events().await;

        assert_eq!(events.events(), vec![Event::Error(RealtimeVoiceError::ResponseCorrelationUnavailable.to_string())]);
        assert_eq!(session.state(), State::Listening);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_finish_input_sends_correlated_response_request_while_receive_is_pending() {
    local(async {
        let response_gate = SendGate::new();
        let configuration = example_configuration();
        let frames = [created("finish")];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions {
                accepts_finish_input: true,
                accepts_audio: true,
                receive_gates: HashMap::from([(0, response_gate.clone())]),
                ..FixtureOptions::default()
            },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        session.begin_empty_input_fixture();
        let ingress = Arc::new(RealtimeVoiceAudioIngress::new(1));
        session.install_audio_ingress_fixture_for_testing(ingress.clone());
        ingress.yield_packet(packet(&[1, 0], 1, 1));
        assert!(transport.wait_until_audio_count(1, second()).await);

        let receiver = tokio::task::spawn_local({
            let session = session.clone();
            async move { session.receive_current_fixture_events().await }
        });
        assert!(response_gate.wait_until_blocked().await);
        session.finish_input();
        assert!(transport.wait_until_request_count(1).await);
        let requests = transport.response_request_log();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].tag, tag(1, 1));
        assert!(!requests[0].nonce.is_empty());
        assert_eq!(requests[0].metadata().get(METADATA_KEY), Some(&requests[0].nonce));
        response_gate.open();
        receiver.await.unwrap();

        assert_eq!(transport.operation_log(), vec![ResponseOperation::FinishInput(tag(1, 1))]);
        assert_eq!(events.events(), vec![Event::ResponseStarted(Some("finish".into()))]);
        session.stop();
    })
    .await;
}

#[test]
fn test_push_to_talk_disables_automatic_audio_commits_in_every_protocol() {
    for mode in [
        RealtimeVoiceProtocolMode::OpenAiGa,
        RealtimeVoiceProtocolMode::OpenAiBeta,
        RealtimeVoiceProtocolMode::Compatible,
        RealtimeVoiceProtocolMode::Automatic,
    ] {
        let configuration =
            RealtimeVoiceConfiguration::new("wss://api.openai.com/v1/realtime", "test").protocol_mode(mode);
        let transport = OpenAiCompatibleRealtimeVoiceTransport::new(configuration, "fixture");
        let encoded = serde_json::to_vec(&transport.session_update_payload()).unwrap();
        let decoded: Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded["type"].as_str(), Some("session.update"));
        let session = decoded["session"].as_object().unwrap();
        if mode == RealtimeVoiceProtocolMode::OpenAiGa || mode == RealtimeVoiceProtocolMode::Automatic {
            let input = session["audio"]["input"].as_object().unwrap();
            assert!(input.get("turn_detection").is_some_and(Value::is_null), "{mode:?} must commit only on release");
            assert!(input.get("transcription").is_some());
        } else {
            assert!(session.get("turn_detection").is_some_and(Value::is_null), "{mode:?} must commit only on release");
            assert!(session.get("input_audio_transcription").is_some());
        }
    }
}

#[test]
fn test_transport_correlation_binds_committed_item_ids_to_queued_tags_and_deduplicates_acknowledgements() {
    let mut correlation = RealtimeVoiceTransportCorrelation::default();
    let first = tag(2, 11);
    let second = tag(2, 12);

    assert!(correlation.enqueue_commit(first));
    assert!(correlation.enqueue_commit(second));
    assert_eq!(correlation.acknowledge(Some("item-1")), Some(first));
    assert_eq!(correlation.acknowledge(Some("item-2")), Some(second));
    assert_eq!(correlation.acknowledge(Some("item-1")), Some(first));
    assert_eq!(correlation.transcript_correlation(Some("item-1")), RealtimeVoiceTranscriptCorrelation::Matched(first));
    assert_eq!(correlation.transcript_correlation(Some("item-2")), RealtimeVoiceTranscriptCorrelation::Matched(second));
    assert_eq!(correlation.pending_commit_count(), 0);
}

#[test]
fn test_transport_correlation_fails_closed_for_unknown_ids_and_bounds_both_queues() {
    let mut correlation = RealtimeVoiceTransportCorrelation::default();
    let base = tag(3, 1);

    assert_eq!(correlation.transcript_correlation(None), RealtimeVoiceTranscriptCorrelation::Uncorrelated(None));
    assert_eq!(
        correlation.transcript_correlation(Some("unknown")),
        RealtimeVoiceTranscriptCorrelation::Uncorrelated(Some("unknown".into()))
    );

    let limit = RealtimeVoiceTransportCorrelation::LIMIT;
    for generation in 0..limit {
        assert!(correlation.enqueue_commit(tag(base.session_id, generation as i64)));
    }
    assert!(!correlation.enqueue_commit(base));
    assert_eq!(correlation.pending_commit_count(), limit);

    for generation in 0..limit {
        assert!(correlation.acknowledge(Some(&format!("item-{generation}"))).is_some());
    }
    assert_eq!(correlation.correlated_item_count(), limit);
}

#[test]
fn test_transport_correlation_does_not_reuse_an_old_item_id_at_capacity() {
    let mut correlation = RealtimeVoiceTransportCorrelation::default();
    let first = tag(6, 0);

    for generation in 0..(RealtimeVoiceTransportCorrelation::LIMIT - 1) {
        let generation_tag = tag(first.session_id, generation as i64);
        assert!(correlation.enqueue_commit(generation_tag));
        assert_eq!(correlation.acknowledge(Some(&format!("item-{generation}"))), Some(generation_tag));
    }

    let pending_first = tag(first.session_id, 128);
    let pending_second = tag(first.session_id, 129);
    assert!(correlation.enqueue_commit(pending_first));
    assert!(correlation.enqueue_commit(pending_second));
    assert_eq!(correlation.acknowledge(Some("item-127")), Some(pending_first));
    assert!(correlation.is_at_capacity());

    assert_eq!(correlation.acknowledge(Some("item-0")), Some(first));
    assert!(!correlation.enqueue_commit(tag(first.session_id, 130)));
    assert_eq!(correlation.acknowledge(Some("item-new")), None);
    assert_eq!(correlation.pending_commit_count(), 1);
    assert_eq!(correlation.transcript_correlation(Some("item-0")), RealtimeVoiceTranscriptCorrelation::Matched(first));
}

#[test]
fn test_commit_barrier_does_not_dispatch_duplicate_acknowledgement_or_final_transcript() {
    let mut barrier = RealtimeVoiceCommitBarrier::default();
    let barrier_tag = tag(4, 9);
    barrier.advance(barrier_tag);

    assert_eq!(barrier.offer_transcript("first", RealtimeVoiceTranscriptSource::Realtime, barrier_tag), TranscriptResult::Pending);
    let commit = barrier.mark_input_committed(barrier_tag).unwrap();
    assert_eq!(barrier.dispatch(&commit), DispatchResult::Dispatched);
    assert_eq!(barrier.mark_input_committed(barrier_tag), None);
    assert_eq!(
        barrier.offer_transcript("duplicate", RealtimeVoiceTranscriptSource::Realtime, barrier_tag),
        TranscriptResult::Duplicate
    );
    assert_eq!(barrier.dispatch(&commit), DispatchResult::Duplicate);
}

#[tokio::test(flavor = "current_thread")]
async fn test_empty_input_ends_without_restarting_recording() {
    local(async {
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session =
            RealtimeVoiceSession::new(example_configuration(), "fixture", audio.realtime(), None, events.handler());
        session.begin_empty_input_fixture();
        session.finish_input();
        session.refresh_audio_route();
        assert!(error_reported(&events).await);

        assert_eq!(events.errors(), vec![RealtimeVoiceError::EmptyInput.to_string()]);
        assert_eq!(session.state(), State::Failed(RealtimeVoiceError::EmptyInput.to_string()));
        session.refresh_audio_route();
        session.finish_input();
        assert_eq!(events.errors().len(), 1);
        assert!(audio.input.started.lock().unwrap().is_empty());
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_release_before_connection_completes_does_not_start_recording() {
    local(async {
        let gate = SendGate::new();
        let transport = ConnectionFixture::new(gate.clone());
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&example_configuration(), transport.clone(), &audio, events.handler());
        session.start();
        session.finish_input();
        gate.open();
        assert!(error_reported(&events).await);

        assert_eq!(events.errors(), vec![RealtimeVoiceError::EmptyInput.to_string()]);
        assert!(!events.events().contains(&Event::SessionReady), "Released input became ready");
        assert_eq!(session.state(), State::Idle);
        assert_eq!(transport.receive_count(), 0);
        assert!(audio.input.started.lock().unwrap().is_empty());
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_stopped_session_does_not_reconnect_or_reach_listening() {
    local(async {
        let connection_gate = SendGate::new();
        let transport = ConnectionFixture::new(connection_gate.clone());
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&example_configuration(), transport.clone(), &audio, events.handler());
        let (shutdown_finished, handler) = worker_finished(RealtimeWorkerRole::Shutdown);
        session.set_task_snapshot_handler(handler);

        session.start();
        assert!(connection_gate.wait_until_blocked().await);

        session.stop();
        connection_gate.open();
        assert!(fulfilled(&shutdown_finished).await);

        session.start();
        let reconnected = transport.wait_until_connect_count(2, Duration::from_millis(100)).await;
        assert!(!reconnected);
        assert_eq!(transport.connect_count(), 1);
        assert_eq!(session.state(), State::Idle);
        assert!(!events.events().contains(&Event::SessionReady), "Stopped session became ready");
        session.stop();
    })
    .await;
}

#[test]
fn test_task_ledger_balances_workers_and_ignores_duplicate_finish() {
    let mut ledger = RealtimeTaskLedger::default();

    let (connection, first) = ledger.start(RealtimeWorkerRole::Connection, 4, 1);
    let (receiver, second) = ledger.start(RealtimeWorkerRole::Receiver, 4, 1);
    let third = ledger.finish(connection);
    let duplicate = ledger.finish(connection);
    let fourth = ledger.finish(receiver).unwrap();
    let third = third.unwrap();

    assert_eq!(first.sequence, 1);
    assert_eq!(first.active, 1);
    assert_eq!(second.sequence, 2);
    assert_eq!(second.active, 2);
    assert_eq!(second.started, 2);
    assert_eq!(third.active, 1);
    assert_eq!(third.finished, 1);
    assert_eq!(duplicate, None);
    assert_eq!(fourth.sequence, 4);
    assert_eq!(fourth.active, 0);
    assert_eq!(fourth.started, 2);
    assert_eq!(fourth.finished, 2);
    let counts = BTreeMap::from([("connection".to_owned(), 1), ("receiver".to_owned(), 1)]);
    assert_eq!(fourth.started_by_role, counts);
    assert_eq!(fourth.finished_by_role, counts);
}

#[tokio::test(flavor = "current_thread")]
async fn test_pipeline_reports_balanced_worker_lifecycle() {
    local(async {
        let pipeline = RealtimeVoicePipeline::new(32, |_| async { Ok(()) });
        let lifecycle: Rc<RefCell<Vec<(RealtimeWorkerRole, bool, RealtimeVoicePacketTag)>>> = Rc::default();
        let record = lifecycle.clone();
        pipeline.set_on_worker(move |role, started, tag| record.borrow_mut().push((role, started, tag)));
        pipeline.advance(3, 8);

        let commit = tokio::task::spawn_local({
            let pipeline = pipeline.clone();
            async move { pipeline.commit(3, 8, None).await }
        });
        assert_eq!(commit.await.unwrap(), Ok(CommitResult::Committed));
        pipeline.stop().await;

        let lifecycle = lifecycle.borrow();
        assert_eq!(lifecycle.len(), 2);
        assert_eq!(lifecycle.iter().map(|entry| entry.0).collect::<Vec<_>>(), vec![RealtimeWorkerRole::Pipeline; 2]);
        assert_eq!(lifecycle.iter().map(|entry| entry.1).collect::<Vec<_>>(), vec![true, false]);
        assert_eq!(lifecycle.iter().map(|entry| entry.2).collect::<Vec<_>>(), vec![tag(3, 8), tag(3, 8)]);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_commit_operation_carries_its_packet_tag_to_the_transport_boundary() {
    local(async {
        let recorder = OperationRecorder::default();
        let sink = recorder.clone();
        let pipeline = RealtimeVoicePipeline::new(32, move |operation| {
            sink.append(operation);
            async { Ok(()) }
        });
        let commit_tag = tag(5, 6);
        pipeline.advance(commit_tag.session_id, commit_tag.utterance_generation);

        let result = pipeline.commit(commit_tag.session_id, commit_tag.utterance_generation, None).await;
        assert_eq!(result, Ok(CommitResult::Committed));
        assert_eq!(recorder.finish_tags(), vec![commit_tag]);
        pipeline.stop().await;
    })
    .await;
}

#[test]
fn test_first_audio_timer_emits_one_sample_per_speech_end() {
    let mut timer = RealtimeFirstAudioTimer::default();
    timer.mark_speech_end(1_000_000_000);

    let sample = timer.mark_first_audio(1_240_000_000).unwrap();

    assert_eq!(sample.metric_id, "voice.realtime_first_audio");
    assert_eq!(sample.collector, "perry.app.realtime-first-audio.v1");
    assert_eq!(sample.unit, "ms");
    assert_eq!(sample.value, 240.0);
    assert_eq!(timer.mark_first_audio(1_260_000_000), None);
}

#[test]
fn test_first_audio_timer_rejects_invalid_and_reset_intervals() {
    let mut timer = RealtimeFirstAudioTimer::default();
    timer.mark_speech_end(2_000);
    assert_eq!(timer.mark_first_audio(1_999), None);
    timer.reset();
    assert_eq!(timer.mark_first_audio(3_000), None);
}

#[test]
fn test_interrupted_response_rejects_late_audio_from_its_response_id() {
    let mut tracker = RealtimeVoiceResponseTracker::default();
    let first_request = RealtimeVoiceResponseRequest::with_nonce(tag(1, 1), "request-1");
    assert!(tracker.authorize(&first_request));
    assert_eq!(tracker.admit(Some("response-1"), Some(&first_request.metadata())), Admission::Accepted(first_request));

    assert!(tracker.accepts(Some("response-1")));
    tracker.cancel();
    assert!(!tracker.accepts(Some("response-1")));
    assert!(!tracker.interrupt(Some("response-1")));
    let second_request = RealtimeVoiceResponseRequest::with_nonce(tag(1, 2), "request-2");
    assert!(tracker.authorize(&second_request));
    assert_eq!(tracker.admit(Some("response-2"), Some(&second_request.metadata())), Admission::Accepted(second_request));

    assert!(tracker.accepts(Some("response-2")));
    assert!(!tracker.accepts(Some("response-1")));
}

#[test]
fn test_response_tombstones_stay_bounded_during_long_sessions() {
    let mut tracker = RealtimeVoiceResponseTracker::default();

    for index in 0..10_000 {
        let response_id = format!("response-{index}");
        let request = RealtimeVoiceResponseRequest::with_nonce(tag(1, index), format!("request-{index}"));
        assert!(tracker.authorize(&request));
        assert_eq!(tracker.admit(Some(&response_id), Some(&request.metadata())), Admission::Accepted(request));
        assert!(tracker.finish(Some(&response_id)));
    }

    assert_eq!(tracker.ignored_response_count(), 128);
    assert!(!tracker.accepts(Some("response-0")));
    let current_request = RealtimeVoiceResponseRequest::with_nonce(tag(1, 10_000), "request-current");
    assert!(tracker.authorize(&current_request));
    assert_eq!(
        tracker.admit(Some("response-current"), Some(&current_request.metadata())),
        Admission::Accepted(current_request)
    );
    assert!(tracker.accepts(Some("response-current")));
    assert!(tracker.finish(Some("response-current")));
    assert!(!tracker.accepts(Some("response-9999")));
}

#[tokio::test(flavor = "current_thread")]
async fn test_plaintext_remote_voice_endpoint_is_rejected_before_connecting() {
    let configuration = RealtimeVoiceConfiguration::new("ws://api.example.com/realtime", "test");
    let transport = OpenAiCompatibleRealtimeVoiceTransport::new(configuration, "secret");

    match transport.connect().await {
        Err(RealtimeError::Endpoint(error)) => assert_eq!(error, NetworkEndpointError::InsecureRemoteEndpoint),
        other => panic!("expected unsafe endpoint to fail, got {other:?}"),
    }
}

fn gated_pipeline(gate: &SendGate, recorder: &OperationRecorder) -> RealtimeVoicePipeline {
    let gate = gate.clone();
    let recorder = recorder.clone();
    RealtimeVoicePipeline::new(2, move |operation| {
        recorder.append(operation);
        let gate = gate.clone();
        async move {
            gate.wait().await;
            Ok(())
        }
    })
}

fn spawn_commit(
    pipeline: &RealtimeVoicePipeline,
    generation: i64,
) -> tokio::task::JoinHandle<Result<CommitResult, RealtimeError>> {
    let pipeline = pipeline.clone();
    tokio::task::spawn_local(async move { pipeline.commit(0, generation, None).await })
}

#[tokio::test(flavor = "current_thread")]
async fn test_commit_waits_for_all_queued_audio_in_its_generation() {
    local(async {
        let gate = SendGate::new();
        let recorder = OperationRecorder::default();
        let pipeline = gated_pipeline(&gate, &recorder);
        pipeline.advance(0, 1);

        assert_eq!(pipeline.enqueue_audio(vec![1], 0, 1), EnqueueResult::Accepted);
        assert_eq!(pipeline.enqueue_audio(vec![2], 0, 1), EnqueueResult::Accepted);
        assert!(gate.wait_until_blocked().await);

        let commit = spawn_commit(&pipeline, 1);
        yield_now().await;
        assert_eq!(recorder.audio_payloads(), vec![vec![1]]);

        gate.open();
        assert_eq!(commit.await.unwrap(), Ok(CommitResult::Committed));
        assert_eq!(recorder.audio_payloads(), vec![vec![1], vec![2]]);
        pipeline.stop().await;
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_generation_advance_drops_queued_audio_from_the_previous_utterance() {
    local(async {
        let gate = SendGate::new();
        let recorder = OperationRecorder::default();
        let pipeline = gated_pipeline(&gate, &recorder);
        pipeline.advance(0, 1);

        assert_eq!(pipeline.enqueue_audio(vec![10], 0, 1), EnqueueResult::Accepted);
        assert_eq!(pipeline.enqueue_audio(vec![11], 0, 1), EnqueueResult::Accepted);
        assert!(gate.wait_until_blocked().await);

        pipeline.advance(0, 2);
        assert_eq!(pipeline.enqueue_audio(vec![20], 0, 2), EnqueueResult::Accepted);
        let commit = spawn_commit(&pipeline, 2);

        gate.open();
        assert_eq!(commit.await.unwrap(), Ok(CommitResult::Committed));
        assert_eq!(recorder.audio_payloads(), vec![vec![10], vec![20]]);
        pipeline.stop().await;
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_generation_advance_supersedes_pending_commit() {
    local(async {
        let gate = SendGate::new();
        let recorder = OperationRecorder::default();
        let pipeline = gated_pipeline(&gate, &recorder);
        pipeline.advance(0, 1);

        assert_eq!(pipeline.enqueue_audio(vec![30], 0, 1), EnqueueResult::Accepted);
        assert!(gate.wait_until_blocked().await);

        let commit = spawn_commit(&pipeline, 1);
        yield_now().await;
        pipeline.advance(0, 2);

        assert_eq!(commit.await.unwrap(), Ok(CommitResult::Superseded));
        gate.open();
        pipeline.stop().await;
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_audio_queue_has_a_bounded_capacity() {
    local(async {
        let gate = SendGate::new();
        let pipeline = gated_pipeline(&gate, &OperationRecorder::default());
        pipeline.advance(0, 1);

        assert_eq!(pipeline.enqueue_audio(vec![1], 0, 1), EnqueueResult::Accepted);
        assert!(gate.wait_until_blocked().await);
        assert_eq!(pipeline.enqueue_audio(vec![2], 0, 1), EnqueueResult::Accepted);
        assert_eq!(pipeline.enqueue_audio(vec![3], 0, 1), EnqueueResult::Accepted);
        assert_eq!(pipeline.enqueue_audio(vec![4], 0, 1), EnqueueResult::Full);

        gate.open();
        pipeline.stop().await;
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_commit_queues_behind_a_saturated_audio_buffer_without_dropping_audio() {
    local(async {
        let gate = SendGate::new();
        let recorder = OperationRecorder::default();
        let pipeline = gated_pipeline(&gate, &recorder);
        pipeline.advance(0, 1);

        assert_eq!(pipeline.enqueue_audio(vec![1], 0, 1), EnqueueResult::Accepted);
        assert!(gate.wait_until_blocked().await);
        assert_eq!(pipeline.enqueue_audio(vec![2], 0, 1), EnqueueResult::Accepted);
        assert_eq!(pipeline.enqueue_audio(vec![3], 0, 1), EnqueueResult::Accepted);
        assert_eq!(pipeline.pending_count(), 2);

        let commit = spawn_commit(&pipeline, 1);
        yield_now().await;
        assert_eq!(pipeline.pending_count(), 3);

        gate.open();
        let result = commit.await.unwrap();
        assert_eq!(result, Ok(CommitResult::Committed));
        assert_eq!(recorder.audio_payloads(), vec![vec![1], vec![2], vec![3]]);
        assert_eq!(recorder.finish_count(), 1);
        pipeline.stop().await;
    })
    .await;
}

#[test]
fn test_fallback_and_late_realtime_transcripts_dispatch_once_across_ten_thousand_utterances() {
    let mut barrier = RealtimeVoiceCommitBarrier::default();

    for generation in 1..=10_000 {
        let generation_tag = tag(1, generation);
        barrier.advance(generation_tag);

        assert_eq!(
            barrier.offer_transcript(&format!("realtime {generation}"), RealtimeVoiceTranscriptSource::Realtime, generation_tag),
            TranscriptResult::Pending
        );
        let fallback =
            barrier.offer_transcript(&format!("fallback {generation}"), RealtimeVoiceTranscriptSource::Fallback, generation_tag);
        let TranscriptResult::Committed(commit) = fallback else {
            panic!("fallback did not commit for generation {generation}");
        };
        assert_eq!(barrier.dispatch(&commit), DispatchResult::Dispatched);
        assert_eq!(barrier.dispatch(&commit), DispatchResult::Duplicate);
        assert_eq!(
            barrier.offer_transcript(&format!("late {generation}"), RealtimeVoiceTranscriptSource::Realtime, generation_tag),
            TranscriptResult::Duplicate
        );
        assert_eq!(barrier.mark_input_committed(generation_tag), None);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn test_audio_ingress_keeps_only_the_newest_packets_within_capacity() {
    let ingress = RealtimeVoiceAudioIngress::new(2);
    ingress.yield_packet(packet(&[1], 1, 1));
    ingress.yield_packet(packet(&[2], 1, 1));
    ingress.yield_packet(packet(&[3], 1, 1));

    assert!(ingress.consume_overflow());
    let first = ingress.next().await;
    let second = ingress.next().await;
    ingress.finish();

    assert_eq!(first.map(|packet| packet.data), Some(vec![2]));
    assert_eq!(second.map(|packet| packet.data), Some(vec![3]));
}

#[tokio::test(flavor = "current_thread")]
async fn test_finishing_ingress_drains_buffered_audio_before_consumer_completes() {
    local(async {
        let ingress = Arc::new(RealtimeVoiceAudioIngress::new(2));
        let consumer = tokio::task::spawn_local({
            let ingress = ingress.clone();
            async move {
                let mut packets = Vec::new();
                while let Some(packet) = ingress.next().await {
                    packets.push(packet);
                }
                packets
            }
        });

        ingress.yield_packet(packet(&[1], 1, 1));
        ingress.yield_packet(packet(&[2], 1, 1));
        ingress.finish();

        let packets = consumer.await.unwrap();
        assert_eq!(packets.into_iter().map(|packet| packet.data).collect::<Vec<_>>(), vec![vec![1], vec![2]]);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_session_stops_ingress_when_pipeline_audio_queue_fills_and_allows_recovery() {
    local(async {
        let send_gate = SendGate::new();
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &[],
            FixtureOptions { audio_gate: Some(send_gate.clone()), accepts_audio: true, ..FixtureOptions::default() },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());
        let (ingress_finished, ingress_handler) = worker_finished(RealtimeWorkerRole::AudioIngress);
        let (pipeline_finished, pipeline_handler) = worker_finished(RealtimeWorkerRole::Pipeline);
        session.set_task_snapshot_handler(move |snapshot| {
            ingress_handler(snapshot.clone());
            pipeline_handler(snapshot);
        });

        session.begin_empty_input_fixture();
        let ingress = Arc::new(RealtimeVoiceAudioIngress::new(64));
        session.install_audio_ingress_fixture_for_testing(ingress.clone());
        ingress.yield_packet(packet(&[1], 1, 1));
        assert!(send_gate.wait_until_blocked().await);

        for value in 2..=34u8 {
            ingress.yield_packet(packet(&[value], 1, 1));
        }
        assert!(fulfilled(&ingress_finished).await);

        let sends_before_recovery = transport.audio_payloads();
        assert_eq!(sends_before_recovery, vec![vec![1]]);
        ingress.yield_packet(packet(&[255], 1, 1));
        yield_now().await;
        assert_eq!(transport.audio_payloads(), sends_before_recovery);

        session.submit_transcript("partial input", RealtimeVoiceTranscriptSource::Realtime);
        assert_eq!(events.events(), vec![Event::Error(RealtimeVoiceError::AudioBufferFull.to_string())]);

        send_gate.open();
        assert!(fulfilled(&pipeline_finished).await);
        let sends_before_new_input = transport.audio_payloads();
        assert_eq!(sends_before_new_input.len(), 33);
        assert!(!sends_before_new_input.contains(&vec![255]));

        session.set_audio_start_override_for_testing(Some(Box::new(|| Ok(()))));
        session.begin_input();
        let recovered_ingress = Arc::new(RealtimeVoiceAudioIngress::new(1));
        session.install_audio_ingress_fixture_for_testing(recovered_ingress.clone());
        recovered_ingress.yield_packet(packet(&[99], 1, 2));
        assert!(transport.wait_until_audio_count(sends_before_new_input.len() + 1, second()).await);
        assert_eq!(transport.audio_payloads().last(), Some(&vec![99]));
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_session_stops_ingress_when_shared_ingress_drops_a_packet() {
    local(async {
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(&configuration, &[], FixtureOptions::default());
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());
        let (ingress_finished, handler) = worker_finished(RealtimeWorkerRole::AudioIngress);
        session.set_task_snapshot_handler(handler);

        session.begin_empty_input_fixture();
        let ingress = Arc::new(RealtimeVoiceAudioIngress::new(1));
        session.install_audio_ingress_fixture_for_testing(ingress.clone());
        ingress.yield_packet(packet(&[1], 1, 1));
        ingress.yield_packet(packet(&[2], 1, 1));

        assert!(fulfilled(&ingress_finished).await);
        assert_eq!(transport.audio_payloads(), Vec::<Vec<u8>>::new());
        session.submit_transcript("partial input", RealtimeVoiceTranscriptSource::Realtime);
        assert_eq!(events.events(), vec![Event::Error(RealtimeVoiceError::AudioBufferFull.to_string())]);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_output_completion_releases_exact_reservation_and_ignores_stale_completion() {
    local(async {
        let cancel_gate = SendGate::new();
        let new_response_gate = SendGate::new();
        let old_audio = [1u8, 0, 2, 0];
        let new_audio = [3u8, 0, 4, 0];
        let configuration = example_configuration();
        let frames = [
            created("old"),
            created("old"),
            audio_frame(&old_audio, "old"),
            created("new"),
            audio_frame(&new_audio, "new"),
        ];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions {
                cancel_response_gate: Some(cancel_gate.clone()),
                accepts_text: true,
                receive_gates: HashMap::from([(3, new_response_gate.clone())]),
                ..FixtureOptions::default()
            },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());
        session.set_audio_start_override_for_testing(Some(Box::new(|| Ok(()))));

        assert!(begin_fixture_text_request(&session, &transport, "old request").await);
        let receiver = tokio::task::spawn_local({
            let session = session.clone();
            async move { session.receive_current_fixture_events().await }
        });
        let output = audio.output.clone();
        assert!(wait_until(second(), move || output.scheduled_count() >= 1).await);
        let old_reservation = session.output_reservations_for_testing().first().cloned().unwrap();

        assert_eq!(session.output_reservation_snapshot_for_testing(), (old_audio.len() / 2, 1));
        assert!(new_response_gate.wait_until_blocked().await);
        session.begin_input();
        assert!(cancel_gate.wait_until_open().await);
        assert_eq!(session.output_reservation_snapshot_for_testing(), (0, 0));
        audio.output.complete(0);
        assert_eq!(session.output_reservation_snapshot_for_testing(), (0, 0));

        session.speak_text("new request", true);
        assert!(transport.wait_until_request_count(2).await);
        new_response_gate.open();

        let output = audio.output.clone();
        assert!(wait_until(second(), move || output.scheduled_count() >= 2).await);
        let new_reservation = session.output_reservations_for_testing().first().cloned().unwrap();

        assert_eq!(audio.output.scheduled_frames(), vec![old_audio.len() / 2, new_audio.len() / 2]);
        assert_eq!(new_reservation.tag.utterance_generation, old_reservation.tag.utterance_generation + 1);
        assert_eq!(new_reservation.response_id, "new");
        assert_ne!(new_reservation.token, old_reservation.token);
        assert_eq!(session.output_reservation_snapshot_for_testing(), (new_audio.len() / 2, 1));

        audio.output.complete(0);
        assert_eq!(session.output_reservation_snapshot_for_testing(), (new_audio.len() / 2, 1));
        audio.output.complete(1);
        assert_eq!(session.output_reservation_snapshot_for_testing(), (0, 0));

        receiver.await.unwrap();
        assert_eq!(
            events.events(),
            vec![
                Event::ResponseStarted(Some("old".into())),
                Event::ResponseInterrupted(None),
                Event::ResponseStarted(Some("new".into())),
            ]
        );
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_output_frame_overflow_fails_before_scheduling_pcm() {
    local(async {
        let cancel_gate = SendGate::new();
        let configuration = example_configuration();
        let oversized_audio = vec![0u8; (RealtimeVoiceOutputReservationLedger::MAXIMUM_FRAMES + 1) * 2];
        let frames = [created("response"), audio_frame(&oversized_audio, "response")];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions { cancel_response_gate: Some(cancel_gate.clone()), accepts_text: true, ..FixtureOptions::default() },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        assert!(begin_fixture_text_request(&session, &transport, "response request").await);
        session.receive_current_fixture_events().await;

        assert!(cancel_gate.wait_until_open().await);
        assert_eq!(audio.output.scheduled_count(), 0);
        assert_eq!(session.output_reservation_snapshot_for_testing(), (0, 0));
        assert_eq!(session.state(), State::Listening);
        assert_eq!(
            events.events(),
            vec![
                Event::ResponseStarted(Some("response".into())),
                Event::ResponseInterrupted(None),
                Event::Error(RealtimeVoiceError::AudioOutputBufferFull.to_string()),
            ]
        );
        assert_eq!(
            transport.operation_log(),
            vec![ResponseOperation::SendText("response request".into()), ResponseOperation::CancelResponse]
        );
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_output_buffer_overflow_cancels_after_the_explicit_buffer_limit() {
    local(async {
        let cancel_gate = SendGate::new();
        let tiny_audio = [0u8, 0];
        let configuration = example_configuration();
        let mut frames = vec![created("response")];
        frames.extend(
            (0..=RealtimeVoiceOutputReservationLedger::MAXIMUM_BUFFERS).map(|_| audio_frame(&tiny_audio, "response")),
        );
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &frames,
            FixtureOptions { cancel_response_gate: Some(cancel_gate.clone()), accepts_text: true, ..FixtureOptions::default() },
        );
        let events = EventLog::default();
        let audio = TestAudio::new();
        let session = fixture_session(&configuration, transport.clone(), &audio, events.handler());

        assert!(begin_fixture_text_request(&session, &transport, "response request").await);
        session.receive_current_fixture_events().await;

        assert!(cancel_gate.wait_until_open().await);
        assert_eq!(audio.output.scheduled_count(), RealtimeVoiceOutputReservationLedger::MAXIMUM_BUFFERS);
        assert_eq!(session.output_reservation_snapshot_for_testing(), (0, 0));
        audio.output.complete(0);
        assert_eq!(session.output_reservation_snapshot_for_testing().0, 0);
        assert_eq!(
            transport.operation_log(),
            vec![ResponseOperation::SendText("response request".into()), ResponseOperation::CancelResponse]
        );
        assert_eq!(
            events.events(),
            vec![
                Event::ResponseStarted(Some("response".into())),
                Event::ResponseInterrupted(None),
                Event::Error(RealtimeVoiceError::AudioOutputBufferFull.to_string()),
            ]
        );
        session.stop();
    })
    .await;
}
