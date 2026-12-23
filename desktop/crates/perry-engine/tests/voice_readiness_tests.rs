mod voice_support;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use perry_engine::preferences;
use perry_overlay::state::{BuddyState, VoicePhase};
use perry_platform::audio_input::AudioInput;
use perry_platform::audio_output::AudioOutput;
use perry_voice::realtime::ingress::{RealtimeVoiceAudioIngress, RealtimeVoiceAudioPacket};
use perry_voice::realtime::models::{RealtimeError, RealtimeVoiceError, RealtimeVoiceSessionState};
use perry_voice::realtime::pipeline::RealtimeVoiceTransport;
use perry_voice::realtime::responses::{RealtimeVoicePacketTag, RealtimeVoiceTransportEvent};
use perry_voice::realtime::session::{RealtimeAudio, RealtimeVoiceSession};
use perry_voice::stt::DictationError;
use tokio::sync::Notify;
use voice_support::{FixtureTransport, Harness, Operation, Options, PermissionStub, eventually, harness, run_local};

const TWO_SECONDS: Duration = Duration::from_secs(2);
const REALTIME_LISTENING: &str = "Listening through realtime voice. Release the shortcut when you’re done.";

fn readiness() -> Harness {
    let harness = harness(Options::default());
    preferences::SPEECH_OUTPUT_ENABLED.set(harness.defaults.as_ref(), false);
    harness
}

fn voice(harness: &Harness) -> (VoicePhase, BuddyState) {
    let overlay = harness.overlay.borrow();
    (overlay.voice_state, overlay.buddy_state)
}

fn pending_permission(harness: &Harness) -> Rc<PermissionStub> {
    let permission = Rc::new(PermissionStub::default());
    let stub = permission.clone();
    harness.controller.set_request_dictation_permission(move || Box::pin(stub.clone().request()));
    permission
}

fn answer_permission(harness: &Harness, granted: bool) {
    harness.controller.set_request_dictation_permission(move || Box::pin(async move { granted }));
}

fn configure_realtime(
    harness: &Harness,
    transport: Rc<FixtureTransport>,
    prepare: impl Fn(&RealtimeVoiceSession) + 'static,
) {
    preferences::REALTIME_VOICE_ENDPOINT.set(harness.defaults.as_ref(), Some("wss://example.invalid".into()));
    preferences::REALTIME_VOICE_MODEL.set(harness.defaults.as_ref(), Some("fixture-model".into()));
    harness.controller.set_read_realtime_voice_api_key(|| Ok(Some("fixture".into())));
    let audio = RealtimeAudio {
        input: harness.audio_input.clone() as Arc<dyn AudioInput>,
        output: harness.audio_output.clone() as Arc<dyn AudioOutput>,
    };
    harness.controller.set_make_realtime_voice_session(move |configuration, key, on_event| {
        let session = RealtimeVoiceSession::new(
            configuration,
            key,
            audio.clone(),
            Some(transport.clone() as Rc<dyn RealtimeVoiceTransport>),
            on_event,
        );
        prepare(&session);
        session
    });
}

fn made_session(harness: &Harness) -> RealtimeVoiceSession {
    harness.controller.realtime_voice_session().expect("a session")
}

#[test]
fn test_local_dictation_does_not_claim_listening_while_permission_is_pending() {
    run_local(async {
        let harness = readiness();
        let permission = pending_permission(&harness);
        harness.controller.set_start_dictation_capture(|| panic!("Capture started before permission resolved"));
        {
            let mut overlay = harness.overlay.borrow_mut();
            overlay.voice_state = VoicePhase::Listening;
            overlay.buddy_state = BuddyState::Listening;
        }

        harness.controller.begin_dictation(false, false);

        assert!(eventually(TWO_SECONDS, || permission.request_count.get() == 1).await);
        assert_eq!(voice(&harness), (VoicePhase::Idle, BuddyState::Idle));
        assert!(!harness.statuses().iter().any(|status| status.starts_with("Listening")));

        permission.resolve(false);
        assert!(
            eventually(TWO_SECONDS, || harness
                .statuses()
                .contains(&"The microphone is off. Type your message instead.".to_owned()))
            .await
        );
        assert_eq!(voice(&harness).0, VoicePhase::Idle);
    });
}

#[test]
fn test_local_dictation_claims_listening_only_after_capture_starts() {
    run_local(async {
        let harness = readiness();
        answer_permission(&harness, true);
        let capture_calls = Rc::new(Cell::new(0));
        let calls = capture_calls.clone();
        let overlay = harness.overlay.clone();
        harness.controller.set_start_dictation_capture(move || {
            calls.set(calls.get() + 1);
            assert_ne!(overlay.borrow().voice_state, VoicePhase::Listening);
            assert_ne!(overlay.borrow().buddy_state, BuddyState::Listening);
            Ok(())
        });

        harness.controller.begin_dictation(false, false);

        assert!(
            eventually(TWO_SECONDS, || capture_calls.get() == 1 && voice(&harness).0 == VoicePhase::Listening).await
        );
        assert_eq!(voice(&harness).1, BuddyState::Listening);
        assert!(harness.last_status().is_some_and(|status| status.starts_with("Listening on ")));
    });
}

#[test]
fn test_local_dictation_start_failure_never_claims_listening() {
    run_local(async {
        let harness = readiness();
        answer_permission(&harness, true);
        let overlay = harness.overlay.clone();
        harness.controller.set_start_dictation_capture(move || {
            assert_ne!(overlay.borrow().voice_state, VoicePhase::Listening);
            assert_ne!(overlay.borrow().buddy_state, BuddyState::Listening);
            Err(DictationError::Unavailable)
        });

        harness.controller.begin_dictation(false, false);

        assert!(
            eventually(TWO_SECONDS, || harness.statuses().contains(&DictationError::Unavailable.to_string())).await
        );
        assert_eq!(voice(&harness), (VoicePhase::Idle, BuddyState::Blocked));
    });
}

#[test]
fn test_release_before_permission_result_does_not_claim_listening() {
    run_local(async {
        let harness = readiness();
        let permission = pending_permission(&harness);
        let capture_calls = Rc::new(Cell::new(0));
        let calls = capture_calls.clone();
        harness.controller.set_start_dictation_capture(move || {
            calls.set(calls.get() + 1);
            Ok(())
        });

        harness.controller.begin_dictation(false, false);
        assert!(eventually(TWO_SECONDS, || permission.request_count.get() == 1).await);
        harness.controller.finish_dictation();
        permission.resolve(true);

        assert!(!eventually(Duration::from_millis(500), || capture_calls.get() == 1).await);
        assert_eq!(voice(&harness), (VoicePhase::Idle, BuddyState::Idle));
    });
}

#[test]
fn test_cancel_before_permission_result_does_not_claim_listening() {
    run_local(async {
        let harness = readiness();
        let permission = pending_permission(&harness);
        let capture_calls = Rc::new(Cell::new(0));
        let calls = capture_calls.clone();
        harness.controller.set_start_dictation_capture(move || {
            calls.set(calls.get() + 1);
            Ok(())
        });

        harness.controller.begin_dictation(false, false);
        assert!(eventually(TWO_SECONDS, || permission.request_count.get() == 1).await);
        harness.controller.cancel_input();
        permission.resolve(true);

        assert!(!eventually(Duration::from_millis(500), || capture_calls.get() == 1).await);
        assert_eq!(voice(&harness), (VoicePhase::Idle, BuddyState::Idle));
    });
}

#[test]
fn test_realtime_dictation_commits_for_transcription_so_the_brain_answers() {
    run_local(async {
        let harness = readiness();
        let transport = Rc::new(FixtureTransport { accepts_audio: true, accepts_commit: true, ..Default::default() });
        configure_realtime(&harness, transport.clone(), RealtimeVoiceSession::begin_empty_input_fixture);
        harness.controller.begin_dictation(false, false);
        let session = made_session(&harness);
        let ingress = Arc::new(RealtimeVoiceAudioIngress::new(1));
        session.install_audio_ingress_fixture_for_testing(ingress.clone());
        ingress.yield_packet(RealtimeVoiceAudioPacket { data: vec![1, 0], session_id: 1, utterance_generation: 1 });
        assert!(eventually(Duration::from_secs(1), || transport.audio.borrow().len() == 1).await);

        harness.controller.finish_dictation();

        assert!(eventually(TWO_SECONDS, || transport.operations.borrow().len() == 1).await);
        assert_eq!(
            transport.operations.borrow().as_slice(),
            [Operation::CommitInput(RealtimeVoicePacketTag::new(1, 1))]
        );
        assert!(transport.unexpected.borrow().is_empty(), "{:?}", transport.unexpected.borrow());
    });
}

#[test]
fn test_realtime_session_claims_listening_only_when_ready() {
    run_local(async {
        let harness = readiness();
        let transport = Rc::new(FixtureTransport::with_events(vec![RealtimeVoiceTransportEvent::SessionReady]));
        configure_realtime(&harness, transport.clone(), RealtimeVoiceSession::begin_empty_input_fixture);

        harness.controller.begin_dictation(false, false);

        assert_eq!(harness.last_status().as_deref(), Some("Connecting to realtime voice…"));
        assert_ne!(voice(&harness).0, VoicePhase::Listening);
        assert_ne!(voice(&harness).1, BuddyState::Listening);

        let session = made_session(&harness);
        session.receive_current_fixture_events().await;

        assert_eq!(voice(&harness), (VoicePhase::Listening, BuddyState::Listening));
        assert_eq!(harness.last_status().as_deref(), Some(REALTIME_LISTENING));
        harness.controller.cancel_input();
    });
}

#[test]
fn test_realtime_begin_input_on_listening_session_claims_listening() {
    run_local(async {
        let harness = readiness();
        let transport = Rc::new(FixtureTransport::default());
        let audio_starts = Rc::new(Cell::new(0));
        let starts = audio_starts.clone();
        configure_realtime(&harness, transport, move |session| {
            session.begin_empty_input_fixture();
            let starts = starts.clone();
            session.set_audio_start_override_for_testing(Some(Box::new(move || {
                starts.set(starts.get() + 1);
                Ok(())
            })));
        });

        harness.controller.begin_dictation(false, false);
        harness.controller.begin_dictation(false, false);

        assert_eq!(audio_starts.get(), 1);
        assert_eq!(voice(&harness), (VoicePhase::Listening, BuddyState::Listening));
        assert_eq!(harness.last_status().as_deref(), Some(REALTIME_LISTENING));
        harness.controller.cancel_input();
    });
}

#[test]
fn test_realtime_begin_input_while_connecting_does_not_claim_listening() {
    run_local(async {
        let harness = readiness();
        let gate = Rc::new(Notify::new());
        let transport = Rc::new(FixtureTransport { connect_gate: Some(gate.clone()), ..Default::default() });
        configure_realtime(&harness, transport.clone(), |_| {});
        answer_permission(&harness, false);

        harness.controller.begin_dictation(false, false);
        assert!(eventually(TWO_SECONDS, || transport.connect_calls.get() == 1).await);
        let session = made_session(&harness);
        assert_eq!(session.state(), RealtimeVoiceSessionState::Connecting);
        assert_ne!(voice(&harness).0, VoicePhase::Listening);

        harness.controller.begin_dictation(false, false);

        assert_eq!(session.state(), RealtimeVoiceSessionState::Connecting);
        assert_eq!(harness.last_status().as_deref(), Some("Connecting to realtime voice…"));
        assert_ne!(voice(&harness).0, VoicePhase::Listening);
        assert_ne!(voice(&harness).1, BuddyState::Listening);

        harness.controller.cancel_input();
        gate.notify_waiters();
        tokio::task::yield_now().await;
        assert_eq!(voice(&harness).0, VoicePhase::Idle);
    });
}

#[test]
fn test_realtime_begin_input_failure_is_not_overwritten_with_listening() {
    run_local(async {
        let harness = readiness();
        let transport = Rc::new(FixtureTransport::default());
        configure_realtime(&harness, transport, |session| {
            session.begin_empty_input_fixture();
            session.set_audio_start_override_for_testing(Some(Box::new(|| {
                Err(RealtimeError::Voice(RealtimeVoiceError::AudioUnavailable))
            })));
        });
        let permission = pending_permission(&harness);
        let capture_calls = Rc::new(Cell::new(0));
        let calls = capture_calls.clone();
        harness.controller.set_start_dictation_capture(move || {
            calls.set(calls.get() + 1);
            Ok(())
        });

        harness.controller.begin_dictation(false, false);
        harness.controller.begin_dictation(false, false);

        assert!(
            eventually(TWO_SECONDS, || harness
                .statuses()
                .contains(&"Realtime voice failed; continuing with on-device dictation.".to_owned()))
            .await
        );
        assert_ne!(voice(&harness).0, VoicePhase::Listening);
        assert_ne!(voice(&harness).1, BuddyState::Listening);

        permission.resolve(true);
        assert!(
            eventually(TWO_SECONDS, || capture_calls.get() == 1 && voice(&harness).0 == VoicePhase::Listening).await
        );
        assert_eq!(voice(&harness).1, BuddyState::Listening);
    });
}

#[test]
fn test_session_ready_after_cancel_does_not_reactivate_listening() {
    run_local(async {
        let harness = readiness();
        let transport = Rc::new(FixtureTransport::with_events(vec![RealtimeVoiceTransportEvent::SessionReady]));
        configure_realtime(&harness, transport.clone(), RealtimeVoiceSession::begin_empty_input_fixture);

        harness.controller.begin_dictation(false, false);
        let session = made_session(&harness);
        session.receive_current_fixture_events().await;
        assert_eq!(voice(&harness).0, VoicePhase::Listening);

        harness.controller.cancel_input();
        assert_eq!(voice(&harness).0, VoicePhase::Idle);

        transport.push(RealtimeVoiceTransportEvent::SessionReady);
        session.receive_current_fixture_events().await;

        assert_eq!(voice(&harness), (VoicePhase::Idle, BuddyState::Idle));
    });
}

#[test]
fn test_session_ready_after_release_does_not_reactivate_listening() {
    run_local(async {
        let harness = readiness();
        let transport = Rc::new(FixtureTransport::with_events(vec![RealtimeVoiceTransportEvent::SessionReady]));
        configure_realtime(&harness, transport.clone(), RealtimeVoiceSession::begin_empty_input_fixture);

        harness.controller.begin_dictation(false, false);
        let session = made_session(&harness);
        session.receive_current_fixture_events().await;
        assert_eq!(voice(&harness).0, VoicePhase::Listening);

        harness.controller.finish_dictation();
        transport.push(RealtimeVoiceTransportEvent::SessionReady);
        session.receive_current_fixture_events().await;

        assert_ne!(voice(&harness).0, VoicePhase::Listening);
        assert_ne!(voice(&harness).1, BuddyState::Listening);
        let _ = eventually(TWO_SECONDS, || voice(&harness).0 == VoicePhase::Idle).await;
        assert_ne!(voice(&harness).0, VoicePhase::Listening);
        assert_ne!(voice(&harness).1, BuddyState::Listening);
        harness.controller.cancel_input();
    });
}
