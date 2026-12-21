mod voice_support;

use std::rc::Rc;
use std::time::Duration;

use perry_core::keychain_store::KeychainStore;
use perry_engine::preferences;
use perry_engine::talk::speech::ScriptedSpeechInput;
use perry_voice::realtime::pipeline::RealtimeVoiceTransport;
use perry_voice::realtime::provider::RealtimeProvider;
use perry_voice::realtime::talk_voice::{RealtimeTalkVoiceOptions, TalkSpeechInput};
use tokio::sync::Notify;
use voice_support::{FixtureTransport, Harness, Options, harness, run_local};

fn options(transport: Rc<FixtureTransport>) -> RealtimeTalkVoiceOptions {
    let mut options = RealtimeTalkVoiceOptions::new(Rc::new(ScriptedSpeechInput::new("open the report")));
    options.make_transport = Some(Rc::new(move || transport.clone() as Rc<dyn RealtimeVoiceTransport>));
    options.connect_budget = Duration::from_millis(60);
    options
}

fn configured(harness: &Harness) {
    preferences::REALTIME_VOICE_ENDPOINT.set(harness.defaults.as_ref(), Some("wss://example.invalid".into()));
    preferences::REALTIME_VOICE_MODEL.set(harness.defaults.as_ref(), Some("fixture-model".into()));
    KeychainStore::new("dev.perry.keys", harness.keys.clone())
        .save("fixture-key", RealtimeProvider::LEGACY_KEYCHAIN_ACCOUNT)
        .unwrap();
}

#[test]
fn test_talk_has_no_realtime_voice_without_a_provider_key() {
    run_local(async {
        let harness = harness(Options::default());
        preferences::REALTIME_VOICE_ENDPOINT.set(harness.defaults.as_ref(), Some("wss://example.invalid".into()));
        preferences::REALTIME_VOICE_MODEL.set(harness.defaults.as_ref(), Some("fixture-model".into()));

        let voice = harness.controller.realtime_talk_voice(options(Rc::new(FixtureTransport::default())));

        assert!(voice.is_none());
    });
}

#[test]
fn test_talks_realtime_voice_repeats_perry_and_keeps_the_migrated_provider() {
    run_local(async {
        let harness = harness(Options::default());
        configured(&harness);

        let voice = harness
            .controller
            .realtime_talk_voice(options(Rc::new(FixtureTransport::default())))
            .expect("a realtime talk voice");

        assert!(voice.session().configuration().instructions.contains("You are Perry's voice"));
        assert!(preferences::REALTIME_VOICE_PROVIDER.get(harness.defaults.as_ref()).is_some());
        assert!(!voice.input().is_using_realtime());
    });
}

#[test]
fn test_a_talk_turn_falls_back_to_dictation_when_realtime_cannot_listen_in_time() {
    run_local(async {
        let harness = harness(Options::default());
        configured(&harness);
        let transport = Rc::new(FixtureTransport { connect_gate: Some(Rc::new(Notify::new())), ..Default::default() });
        let voice = harness.controller.realtime_talk_voice(options(transport.clone())).expect("a realtime talk voice");
        let input = voice.input();

        input.start().await.unwrap();
        let (transcript, _) = input.finalize().await;

        assert_eq!(transport.connect_calls.get(), 1);
        assert!(!input.is_using_realtime());
        assert_eq!(transcript, "open the report");
        assert!(harness.audio_input.started.lock().unwrap().is_empty());
    });
}
