mod realtime_support;

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_voice::realtime::ingress::{RealtimeVoiceAudioIngress, RealtimeVoiceAudioPacket};
use perry_voice::realtime::models::{RealtimeVoiceEvent, RealtimeVoiceSessionState};
use perry_voice::realtime::pipeline::RealtimeVoiceTransport;
use perry_voice::realtime::responses::RealtimeVoicePacketTag;
use perry_voice::realtime::talk_voice::{
    RealtimeTalkVoice, RealtimeTalkVoiceOptions, TalkSpeechError, TalkSpeechInput, TalkSpeechOutput,
};
use realtime_support::*;

#[derive(Default)]
struct RecordingTalkInput {
    starts: Cell<usize>,
}

#[async_trait(?Send)]
impl TalkSpeechInput for RecordingTalkInput {
    async fn start(&self) -> Result<(), TalkSpeechError> {
        self.starts.set(self.starts.get() + 1);
        Ok(())
    }

    async fn finalize(&self) -> (String, Vec<SpokenWord>) {
        ("fallback".into(), Vec::new())
    }

    fn cancel(&self) {}
}

struct RecordingTalkOutput;

impl TalkSpeechOutput for RecordingTalkOutput {
    fn is_speaking(&self) -> bool {
        false
    }

    fn speak(&self, _sentence: &str) {}

    fn shut_up(&self) {}
}

fn make_voice(
    transport: Rc<dyn RealtimeVoiceTransport>,
    audio: &TestAudio,
    fallback: Rc<RecordingTalkInput>,
    connect_budget: Duration,
    finalize_budget: Duration,
) -> RealtimeTalkVoice {
    let options = RealtimeTalkVoiceOptions {
        make_transport: Some(Rc::new(move || transport.clone())),
        fallback_input: fallback,
        fallback_output: Some(Rc::new(RecordingTalkOutput)),
        connect_budget,
        finalize_budget,
    };
    RealtimeTalkVoice::new(&example_configuration(), "fixture", audio.realtime(), options)
}

fn fixture_voice(transport: Rc<ResponseStreamFixture>, audio: &TestAudio) -> RealtimeTalkVoice {
    make_voice(transport, audio, Rc::default(), Duration::from_secs(2), Duration::from_secs(2))
}

fn packet(data: &[u8], session: i64, utterance: i64) -> RealtimeVoiceAudioPacket {
    RealtimeVoiceAudioPacket { data: data.to_vec(), session_id: session, utterance_generation: utterance }
}

#[tokio::test(flavor = "current_thread")]
async fn test_transcribe_only_commit_publishes_transcript_without_response() {
    local(async {
        let first_commit_gate = SendGate::new();
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &[
                r#"{"type":"input_audio_buffer.committed","item_id":"item_a"}"#,
                r#"{"type":"conversation.item.input_audio_transcription.completed","item_id":"item_a","transcript":"click save"}"#,
            ],
            FixtureOptions {
                accepts_finish_input: true,
                accepts_audio: true,
                receive_gates: HashMap::from([(0, first_commit_gate.clone())]),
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
        session.finish_input_transcribing();
        assert!(transport.wait_until_operation_count(1).await);
        first_commit_gate.open();
        receiver.await.unwrap();

        assert_eq!(transport.operation_log(), vec![ResponseOperation::CommitInput(RealtimeVoicePacketTag::new(1, 1))]);
        assert_eq!(events.events(), vec![RealtimeVoiceEvent::TranscriptFinal("click save".into())]);
        assert_eq!(session.state(), RealtimeVoiceSessionState::Listening);
        session.stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_realtime_input_finalizes_transcript_from_committed_audio() {
    let run = async |terminal: &'static str| {
        let commit_gate = SendGate::new();
        let transport = ResponseStreamFixture::new(
            &example_configuration(),
            &[
                r#"{"type":"input_audio_buffer.committed","item_id":"item_b"}"#,
                r#"{"type":"input_audio_transcription.failed","item_id":"other"}"#,
                r#"{"type":"input_audio_transcription.completed","item_id":"item_b"}"#,
                r#"{"type":"input_audio_transcription.delta","item_id":"item_b","delta":"delete"}"#,
                terminal,
                r#"{"type":"input_audio_transcription.delta","item_id":"item_b","delta":"late"}"#,
            ],
            FixtureOptions {
                accepts_finish_input: true,
                accepts_audio: true,
                receive_gates: HashMap::from([(0, commit_gate.clone())]),
                ..FixtureOptions::default()
            },
        );
        let audio = TestAudio::new();
        let voice = fixture_voice(transport.clone(), &audio);
        voice.session().begin_empty_input_fixture();
        voice.session().set_audio_start_override_for_testing(Some(Box::new(|| Ok(()))));

        voice.input().start().await.unwrap();
        assert!(voice.input().is_using_realtime());

        let ingress = Arc::new(RealtimeVoiceAudioIngress::new(1));
        voice.session().install_audio_ingress_fixture_for_testing(ingress.clone());
        ingress.yield_packet(packet(&[1, 0], 1, 2));
        assert!(transport.wait_until_audio_count(1, second()).await);

        let receiver = tokio::task::spawn_local({
            let session = voice.session();
            async move { session.receive_current_fixture_events().await }
        });
        let finalize = tokio::task::spawn_local({
            let input = voice.input();
            async move { input.finalize().await }
        });
        assert!(transport.wait_until_operation_count(1).await);
        commit_gate.open();
        receiver.await.unwrap();
        let (transcript, words) = tokio::time::timeout(second(), finalize).await.unwrap().unwrap();

        assert!(transport.operation_log().contains(&ResponseOperation::CommitInput(RealtimeVoicePacketTag::new(1, 2))));
        voice.session().stop();
        (transcript, words)
    };
    local(async {
        for terminal in [
            r#"{"type":"conversation.item.input_audio_transcription.failed","item_id":"item_b"}"#,
            r#"{"type":"input_audio_transcription.completed","item_id":"item_b","transcript":" "}"#,
        ] {
            assert_eq!(run(terminal).await, (String::new(), vec![]));
        }
        let (transcript, words) = run(
            r#"{"type":"conversation.item.input_audio_transcription.completed","item_id":"item_b","transcript":"click the save button"}"#,
        ).await;
        assert_eq!(transcript, "click the save button");
        assert_eq!(words.iter().map(|word| word.text.as_str()).collect::<Vec<_>>(), ["click", "the", "save", "button"]);
        assert!(words.last().unwrap().start > 0.0);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_realtime_output_sends_text_when_realtime_is_active() {
    local(async {
        let transport = ResponseStreamFixture::new(
            &example_configuration(),
            &[],
            FixtureOptions { accepts_text: true, ..FixtureOptions::default() },
        );
        let audio = TestAudio::new();
        let voice = fixture_voice(transport.clone(), &audio);
        voice.session().begin_empty_input_fixture();
        voice.session().set_audio_start_override_for_testing(Some(Box::new(|| Ok(()))));

        voice.input().start().await.unwrap();
        voice.output().speak("Done.");
        assert!(transport.wait_until_request_count(1).await);
        assert!(transport.operation_log().contains(&ResponseOperation::SendText("Done.".into())));
        voice.session().stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_realtime_output_queues_the_next_sentence_until_the_first_finishes() {
    local(async {
        let finish_gate = SendGate::new();
        let frames = [
            created("first"),
            r#"{"type":"response.done","response":{"id":"first","status":"completed"}}"#.to_owned(),
        ];
        let frames: Vec<&str> = frames.iter().map(String::as_str).collect();
        let transport = ResponseStreamFixture::new(
            &example_configuration(),
            &frames,
            FixtureOptions {
                accepts_text: true,
                receive_gates: HashMap::from([(1, finish_gate.clone())]),
                ..FixtureOptions::default()
            },
        );
        let audio = TestAudio::new();
        let voice = fixture_voice(transport.clone(), &audio);
        voice.session().begin_empty_input_fixture();
        voice.session().set_audio_start_override_for_testing(Some(Box::new(|| Ok(()))));

        voice.input().start().await.unwrap();
        voice.output().speak("First sentence.");
        voice.output().speak("Second sentence.");
        assert!(transport.wait_until_request_count(1).await);

        let receiver = tokio::task::spawn_local({
            let session = voice.session();
            async move { session.receive_current_fixture_events().await }
        });
        assert!(finish_gate.wait_until_blocked().await);
        assert_eq!(transport.operation_log(), vec![ResponseOperation::SendText("First sentence.".into())]);
        assert!(voice.output().is_speaking());

        finish_gate.open();
        receiver.await.unwrap();
        assert!(transport.wait_until_request_count(2).await);
        assert_eq!(
            transport.operation_log(),
            vec![
                ResponseOperation::SendText("First sentence.".into()),
                ResponseOperation::SendText("Second sentence.".into()),
            ]
        );
        voice.session().stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_input_falls_back_when_session_cannot_listen() {
    local(async {
        let gate = SendGate::new();
        let blocked = ConnectionFixture::new(gate.clone());
        let fallback = Rc::new(RecordingTalkInput::default());
        let audio = TestAudio::new();
        let voice = make_voice(blocked, &audio, fallback.clone(), Duration::from_millis(200), Duration::from_millis(500));

        voice.input().start().await.unwrap();
        assert_eq!(fallback.starts.get(), 1);
        assert!(!voice.input().is_using_realtime());
        gate.open();
        voice.session().stop();
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_silent_hold_settles_empty_without_committing() {
    local(async {
        let transport = ResponseStreamFixture::new(
            &example_configuration(),
            &[],
            FixtureOptions { accepts_audio: true, ..FixtureOptions::default() },
        );
        let audio = TestAudio::new();
        let voice = fixture_voice(transport.clone(), &audio);
        voice.session().begin_empty_input_fixture();
        voice.session().set_audio_start_override_for_testing(Some(Box::new(|| Ok(()))));

        voice.input().start().await.unwrap();
        let (transcript, words) = voice.input().finalize().await;
        assert_eq!(transcript, "");
        assert!(words.is_empty());
        assert!(transport.operation_log().is_empty());
        assert_eq!(voice.session().state(), RealtimeVoiceSessionState::Listening);
        voice.session().stop();
    })
    .await;
}
