mod realtime_support;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_voice::realtime::ingress::{RealtimeVoiceAudioIngress, RealtimeVoiceAudioPacket};
use perry_voice::realtime::talk_voice::{RealtimeTalkVoice, RealtimeTalkVoiceOptions, TalkSpeechError, TalkSpeechInput};
use realtime_support::*;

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

#[tokio::test(flavor = "current_thread")]
async fn test_cancel_stops_input_without_restarting_the_audio_tap() {
    local(async {
        let configuration = example_configuration();
        let transport = ResponseStreamFixture::new(
            &configuration,
            &[],
            FixtureOptions { accepts_audio: true, ..FixtureOptions::default() },
        );
        let audio = TestAudio::new();
        let mut options = RealtimeTalkVoiceOptions::new(Rc::new(NoInput));
        let fixture = transport.clone();
        options.make_transport = Some(Rc::new(move || fixture.clone()));
        options.connect_budget = Duration::from_secs(2);
        options.finalize_budget = Duration::from_secs(2);
        let voice = RealtimeTalkVoice::new(&configuration, "fixture", audio.realtime(), options);
        voice.session().begin_empty_input_fixture();
        voice.session().set_audio_start_override_for_testing(Some(Box::new(|| Ok(()))));
        voice.input().start().await.unwrap();
        let ingress = Arc::new(RealtimeVoiceAudioIngress::new(4));
        voice.session().install_audio_ingress_fixture_for_testing(ingress.clone());

        let restarted = Rc::new(Cell::new(false));
        let flag = restarted.clone();
        voice.session().set_audio_start_override_for_testing(Some(Box::new(move || {
            flag.set(true);
            Ok(())
        })));
        voice.input().cancel();
        ingress.yield_packet(RealtimeVoiceAudioPacket { data: vec![1, 0], session_id: 1, utterance_generation: 2 });
        let leaked = transport.wait_until_audio_count(1, Duration::from_millis(200)).await;

        assert!(!restarted.get(), "Cancel restarted the audio tap");
        assert!(!leaked);
        assert!(!voice.input().is_using_realtime());
        assert!(!voice.session().has_pending_input_audio());
        voice.session().stop();
    })
    .await;
}
