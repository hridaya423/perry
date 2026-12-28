mod talk_support;
mod voice_support;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use perry_contract::event::ShellEvent;
use perry_engine::preferences;
use perry_engine::talk::speech::SharedTalkOutput;
use perry_engine::voice::controller::KokoroSetup;
use perry_platform::FileSystem;
use perry_platform::testing::MemoryFileSystem;
use perry_platform::testing::machine_probe::FixedMachineProbe;
use perry_platform::text_to_speech::Voice;
use perry_voice::tts::kokoro::{KokoroHelper, MARKER};
use talk_support::{Input, OutputStub, overlay, services_with, session_controller, talk_session};
use voice_support::{Harness, Options, eventually, harness, run_local};

const GIB: u64 = 1 << 30;

async fn listening(harness: &Harness) {
    assert!(
        eventually(Duration::from_secs(1), || harness.last_status().is_some_and(|line| line.starts_with("Listening")))
            .await,
        "{:?}",
        harness.statuses()
    );
}

/// Both ways a spoken reply is expected: dictating to Perry, and holding the talk key.
async fn expect_replies(harness: &Harness) {
    harness.controller.begin_dictation(false, false);
    listening(harness).await;
    let talk = talk_session(
        &session_controller(),
        &overlay(),
        Rc::new(OutputStub::default()),
        services_with(
            || Input::new("what is this"),
            Rc::new(SharedTalkOutput::new(harness.controller.clone())),
            talk_support::editor_observation,
            |_| talk_support::scripted_run(uuid::Uuid::new_v4(), Vec::new()),
        ),
    );
    talk.handle(&ShellEvent::TalkKeyDown);
    talk.handle(&ShellEvent::TalkHoldCommitted);
    talk.handle(&ShellEvent::TalkHoldCommitted);
}

#[test]
fn the_voice_is_loaded_once_per_expected_reply_and_never_with_speech_off() {
    for (speech_on, expected) in [(true, 2), (false, 0)] {
        run_local(async {
            let voice = Voice { id: "voice.en".into(), name: "Ava".into(), language: "en-US".into(), is_premium: true };
            let harness = harness(Options { voices: vec![voice], ..Options::default() });
            preferences::SPEECH_OUTPUT_ENABLED.set(harness.defaults.as_ref(), speech_on);
            harness.controller.begin_dictation(false, true);
            listening(&harness).await;
            assert_eq!(harness.voices.warmed.load(Ordering::SeqCst), 0, "typing into an app has no reply");
            harness.controller.cancel_input();
            harness.statuses.borrow_mut().clear();
            expect_replies(&harness).await;
            assert_eq!(harness.voices.warmed.load(Ordering::SeqCst), expected, "speech on: {speech_on}");
        });
    }
}

#[test]
fn the_local_voice_is_not_loaded_ahead_on_a_machine_short_of_memory() {
    for (total, free, loads) in [(16, 8, true), (6, 4, false), (16, 1, false)] {
        run_local(async {
            let spawned = Arc::new(AtomicUsize::new(0));
            let counter = spawned.clone();
            let files = Arc::new(MemoryFileSystem::default());
            files.create_dir_all("/models".as_ref()).unwrap();
            files.write_atomic(&std::path::Path::new("/models").join(MARKER), b"").unwrap();
            let harness = harness(Options {
                kokoro: Some(KokoroSetup {
                    helper: KokoroHelper::new(move || {
                        counter.fetch_add(1, Ordering::SeqCst);
                        Err(std::io::Error::other("no helper in tests"))
                    }),
                    models: "/models".into(),
                    file_system: files,
                    downloading: Rc::new(Cell::new(false)),
                    machine: Arc::new(FixedMachineProbe {
                        total_memory: total * GIB,
                        available_memory: Some(free * GIB),
                        ..FixedMachineProbe::default()
                    }),
                }),
                ..Options::default()
            });
            preferences::SPEECH_ENGINE.set(harness.defaults.as_ref(), "kokoro".into());
            harness.controller.begin_dictation(false, false);
            listening(&harness).await;
            let loaded = eventually(Duration::from_millis(200), || spawned.load(Ordering::SeqCst) > 0).await;
            assert_eq!(loaded, loads, "{total} GiB with {free} GiB free");
        });
    }
}
