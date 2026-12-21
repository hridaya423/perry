mod voice_support;

use std::time::Duration;

use chrono::Local;
use perry_core::dictation_backup::{self, DictationBackupStore};
use perry_engine::preferences;
use perry_platform::clipboard::Clipboard;
use voice_support::{Harness, Options, harness, run_local};

const UNAVAILABLE: &str = "Wake word is unavailable";

fn rough_edges() -> Harness {
    let harness = harness(Options { support: true, ..Options::default() });
    preferences::SPEECH_OUTPUT_ENABLED.set(harness.defaults.as_ref(), true);
    harness.muted();
    harness
}

fn seed_clipboard(harness: &Harness) {
    harness.clipboard.set_text("keep me");
}

fn clipboard(harness: &Harness) -> Option<String> {
    harness.clipboard.get_text()
}

fn dispatched(harness: &Harness) -> Vec<Option<String>> {
    harness.dispatched.borrow().iter().map(|(text, _)| text.clone()).collect()
}

fn failing_wake_start(harness: &Harness) {
    let listener = harness.controller.wake_word_listener();
    listener.set_retry_delays(Vec::new());
    listener.set_begin_listening(|| Err("mic busy".into()));
}

async fn fail_wake_word_start(harness: &Harness) {
    harness.controller.wake_word_listener().start();
    tokio::time::sleep(Duration::from_millis(100)).await;
}

fn unavailable_statuses(harness: &Harness) -> usize {
    harness.statuses().iter().filter(|status| status.starts_with(UNAVAILABLE)).count()
}

#[test]
fn test_muted_ack_leaves_the_clipboard_alone() {
    run_local(async {
        let harness = rough_edges();
        seed_clipboard(&harness);

        harness.controller.deliver_voice_reply("Typed it.");

        assert_eq!(clipboard(&harness).as_deref(), Some("keep me"));
        assert!(harness.statuses().contains(&"Audio output is muted.".to_owned()));
    });
}

#[test]
fn test_muted_answer_is_copied_to_the_clipboard() {
    run_local(async {
        let harness = rough_edges();
        seed_clipboard(&harness);

        harness.controller.deliver_answer("Your meeting is at three.");

        assert_eq!(clipboard(&harness).as_deref(), Some("Your meeting is at three."));
    });
}

#[test]
fn test_failed_insertion_keeps_the_text_on_the_clipboard_and_in_the_backup() {
    run_local(async {
        let harness = rough_edges();
        seed_clipboard(&harness);
        harness.controller.set_dictation_inserts_without_prefix(true);

        harness.controller.handle_transcript("buy oat milk");

        assert_eq!(clipboard(&harness).as_deref(), Some("buy oat milk"));
        assert!(dispatched(&harness).is_empty());
        assert!(
            harness
                .statuses()
                .contains(&"I couldn’t type that, so I copied it. Paste it where you want it.".to_owned())
        );
        let support = harness.support.as_ref().unwrap().path();
        let backup = DictationBackupStore::new(support.join(dictation_backup::DIRECTORY_NAME), Local);
        let texts: Vec<String> = backup.entries().into_iter().map(|entry| entry.text).collect();
        assert_eq!(texts, ["buy oat milk"]);
    });
}

#[test]
fn test_dictate_shortcut_text_without_prefix_is_inserted_not_dispatched() {
    run_local(async {
        let harness = rough_edges();
        harness.controller.set_dictation_inserts_without_prefix(true);

        harness.controller.handle_transcript("remind me about the invoice");

        assert!(dispatched(&harness).is_empty());
        assert_eq!(clipboard(&harness).as_deref(), Some("remind me about the invoice"));
        assert!(!harness.controller.dictation_inserts_without_prefix());
    });
}

#[test]
fn test_dictate_shortcut_text_strips_the_spoken_prefix() {
    run_local(async {
        let harness = rough_edges();
        harness.controller.set_dictation_inserts_without_prefix(true);

        harness.controller.handle_transcript("type remind me about the invoice");

        assert_eq!(clipboard(&harness).as_deref(), Some("remind me about the invoice"));
    });
}

#[test]
fn test_unconfirmed_insertion_does_not_claim_the_text_was_not_typed() {
    run_local(async {
        let harness = rough_edges();
        seed_clipboard(&harness);

        harness.controller.keep_unsent_dictation("buy oat milk", None, true, None);

        assert_eq!(clipboard(&harness).as_deref(), Some("buy oat milk"));
        assert!(
            harness
                .statuses()
                .contains(&"I couldn’t confirm the text went in, so I copied it. Paste it if it’s missing.".to_owned())
        );
        assert!(!harness.statuses().iter().any(|status| status.contains("couldn’t type that")));
    });
}

#[test]
fn test_wake_word_failure_keeps_the_preference_on_but_reports_not_listening() {
    run_local(async {
        let harness = rough_edges();
        preferences::WAKE_WORD_ENABLED.set(harness.defaults.as_ref(), true);
        failing_wake_start(&harness);

        fail_wake_word_start(&harness).await;

        assert!(preferences::WAKE_WORD_ENABLED.get(harness.defaults.as_ref()));
        assert_eq!(harness.wake_listening.borrow().as_slice(), [false]);
        assert_eq!(
            harness.last_status().as_deref(),
            Some("Wake word is unavailable: mic busy. Use the hotkey instead.")
        );
        harness.controller.wake_word_listener().stop();
    });
}

#[test]
fn test_the_wake_indicator_turns_on_only_once_the_listener_has_started() {
    run_local(async {
        let harness = rough_edges();
        let listener = harness.controller.wake_word_listener().clone();
        failing_wake_start(&harness);
        listener.start();
        assert!(harness.wake_listening.borrow().is_empty());

        listener.set_begin_listening(|| Ok(()));
        listener.start();
        assert_eq!(harness.wake_listening.borrow().as_slice(), [true]);
        listener.stop();
    });
}

#[test]
fn test_wake_word_failure_status_shows_once_per_streak() {
    run_local(async {
        let harness = rough_edges();
        preferences::WAKE_WORD_ENABLED.set(harness.defaults.as_ref(), true);
        failing_wake_start(&harness);

        fail_wake_word_start(&harness).await;
        fail_wake_word_start(&harness).await;
        fail_wake_word_start(&harness).await;

        assert_eq!(unavailable_statuses(&harness), 1);
        assert_eq!(harness.wake_listening.borrow().as_slice(), [false, false, false]);

        harness.controller.wake_word_listener().set_begin_listening(|| Ok(()));
        fail_wake_word_start(&harness).await;
        harness.controller.wake_word_listener().set_begin_listening(|| Err("mic busy".into()));
        fail_wake_word_start(&harness).await;

        assert_eq!(unavailable_statuses(&harness), 2);
        harness.controller.wake_word_listener().stop();
    });
}

#[test]
fn test_toggling_the_wake_word_preference_resets_the_failure_streak() {
    run_local(async {
        let harness = rough_edges();
        preferences::WAKE_WORD_ENABLED.set(harness.defaults.as_ref(), true);
        failing_wake_start(&harness);

        fail_wake_word_start(&harness).await;
        fail_wake_word_start(&harness).await;
        assert_eq!(unavailable_statuses(&harness), 1);

        harness.controller.update_wake_word_enabled(false);
        preferences::WAKE_WORD_ENABLED.set(harness.defaults.as_ref(), true);
        fail_wake_word_start(&harness).await;

        assert_eq!(unavailable_statuses(&harness), 2);
        harness.controller.wake_word_listener().stop();
    });
}

#[test]
fn test_other_paths_still_need_a_prefix_to_insert() {
    run_local(async {
        let harness = rough_edges();

        harness.controller.handle_transcript("remind me about the invoice");

        assert_eq!(dispatched(&harness), [Some("remind me about the invoice".to_owned())]);
    });
}
