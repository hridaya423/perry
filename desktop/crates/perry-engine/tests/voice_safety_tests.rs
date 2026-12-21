mod voice_support;

use std::sync::Arc;
use std::time::Duration;

use perry_engine::preferences;
use perry_engine::voice::insertion::SECURE_FIELD_REFUSAL;
use perry_platform::PermissionStatus;
use perry_platform::accessibility::FocusedElement;
use perry_platform::audio_input::{AudioFormat, AudioFrames};
use perry_platform::clipboard::Clipboard;
use perry_platform::geometry::Rect;
use perry_platform::service::{Events, ServiceError, ServiceResult};
use perry_platform::speech_to_text::{Recognition, SpeechToText};
use perry_platform::testing::accessibility::MemoryAccessibility;
use perry_platform::text_to_speech::Voice;
use perry_platform::workspace::{AppRef, Window};
use tokio::sync::mpsc::unbounded_channel;
use voice_support::{Harness, Options, eventually, harness, run_local};

const SECOND: Duration = Duration::from_secs(1);

const PASSWORD_MANAGER: &str = if cfg!(windows) {
    "C:\\Program Files\\Bitwarden\\Bitwarden.exe"
} else if cfg!(target_os = "linux") {
    "bitwarden.desktop"
} else {
    "com.bitwarden.desktop"
};

fn editor() -> AppRef {
    AppRef { id: "dev.perry.editor".into(), name: "Editor".into(), process_id: 77 }
}

fn frames() -> AudioFrames {
    AudioFrames { samples: vec![0.1; 160], format: AudioFormat { sample_rate: 16_000, channels: 1 }, timestamp: 0.0 }
}

fn open_captures(harness: &Harness) -> usize {
    harness.audio_input.feed(frames())
}

fn focused(app: &AppRef, role: &str, is_secure: bool) -> MemoryAccessibility {
    let accessibility = MemoryAccessibility::default();
    *accessibility.focused.lock().unwrap() = Some(FocusedElement {
        app: app.clone(),
        role: role.into(),
        label: None,
        frame: None,
        is_editable: true,
        is_secure,
    });
    accessibility
}

fn dictating_into(app: AppRef, accessibility: MemoryAccessibility) -> Harness {
    let harness = harness(Options { support: true, accessibility, ..Options::default() });
    *harness.workspace.front.lock().unwrap() = Some(app);
    harness.controller.set_start_dictation_capture(|| Ok(()));
    harness
}

async fn dictate(harness: &Harness, text: &str) {
    harness.controller.begin_dictation(false, true);
    assert!(eventually(SECOND, || harness.statuses().iter().any(|status| status.starts_with("Listening"))).await);
    harness.controller.handle_transcript(text);
    tokio::time::sleep(Duration::from_millis(50)).await;
    harness.controller.join_input_work().await;
}

fn assert_refused(harness: &Harness) {
    assert!(harness.insertion.inserted.lock().unwrap().is_empty(), "typed into a protected place");
    assert_eq!(harness.clipboard.get_text(), None, "the text reached the clipboard");
    assert!(harness.statuses().contains(&SECURE_FIELD_REFUSAL.to_owned()));
    let backup = harness.support.as_ref().unwrap().path().join(perry_core::dictation_backup::DIRECTORY_NAME);
    assert!(!backup.exists() || std::fs::read_dir(&backup).unwrap().next().is_none(), "the text reached the backup");
}

struct FailingSpeechToText;

impl SpeechToText for FailingSpeechToText {
    fn supports_on_device(&self) -> bool {
        true
    }

    fn supported_languages(&self) -> Vec<String> {
        vec!["en-US".to_owned()]
    }

    fn stream(
        &self,
        _audio: Events<AudioFrames>,
        _language: Option<&str>,
    ) -> ServiceResult<Events<ServiceResult<Recognition>>> {
        let (sender, receiver) = unbounded_channel();
        sender.send(Err(ServiceError::Failed("recognizer crashed".into()))).unwrap();
        Ok(receiver)
    }
}

#[test]
fn test_microphone_is_closed_until_the_key_is_held() {
    run_local(async {
        let harness = harness(Options::default());
        assert_eq!(open_captures(&harness), 0);
        assert!(!harness.controller.microphone_open());

        harness.controller.begin_dictation(false, false);

        assert!(eventually(SECOND, || harness.controller.microphone_open()).await);
        assert_eq!(open_captures(&harness), 1);
        harness.controller.cancel_input();
    });
}

#[test]
fn test_release_closes_the_microphone_at_once() {
    run_local(async {
        let harness = harness(Options::default());
        harness.controller.begin_dictation(false, false);
        assert!(eventually(SECOND, || harness.controller.microphone_open()).await);

        harness.controller.finish_dictation();

        assert!(!harness.controller.microphone_open());
        assert_eq!(open_captures(&harness), 0);
    });
}

#[test]
fn test_stop_closes_the_microphone_at_once() {
    run_local(async {
        let harness = harness(Options::default());
        harness.controller.begin_dictation(false, false);
        assert!(eventually(SECOND, || harness.controller.microphone_open()).await);

        harness.controller.cancel_input();

        assert!(!harness.controller.microphone_open());
        assert_eq!(open_captures(&harness), 0);
    });
}

#[test]
fn test_microphone_never_opens_without_permission() {
    run_local(async {
        for status in [PermissionStatus::Denied, PermissionStatus::NotDetermined] {
            let harness = harness(Options { microphone: status, ..Options::default() });

            harness.controller.begin_dictation(false, false);

            assert!(
                eventually(SECOND, || harness
                    .statuses()
                    .contains(&"The microphone is off. Type your message instead.".to_owned()))
                .await
            );
            assert!(harness.audio_input.started.lock().unwrap().is_empty());
            assert!(!harness.controller.microphone_open());
        }
    });
}

#[test]
fn test_without_a_voice_the_microphone_refusal_stays_on_screen() {
    run_local(async {
        let harness =
            harness(Options { microphone: PermissionStatus::Denied, voices: Vec::new(), ..Options::default() });

        harness.controller.begin_dictation(false, false);

        assert!(
            eventually(SECOND, || harness
                .statuses()
                .contains(&"The microphone is off. Type your message instead.".to_owned()))
            .await
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(harness.last_status().as_deref(), Some("The microphone is off. Type your message instead."));
    });
}

#[test]
fn test_on_linux_without_a_sound_server_dictation_names_the_sound_server_not_a_permission() {
    use perry_platform::permissions::{Desktop, LinuxPermissions, PlatformPermissions, PortalSupport, SessionType};
    run_local(async {
        let linux = LinuxPermissions {
            session_type: SessionType::X11,
            desktop: Desktop::Other,
            accessibility_bus_running: true,
            accessibility_enabled: true,
            portal: PortalSupport::default(),
            pipewire_running: false,
            pulse_audio_running: false,
        };
        let harness = harness(Options {
            microphone: linux.microphone(),
            platform: PlatformPermissions::Linux(linux),
            ..Options::default()
        });

        harness.controller.begin_dictation(false, false);

        let message = perry_engine::voice::controller::NO_SOUND_SERVER;
        assert!(eventually(SECOND, || harness.statuses().contains(&message.to_owned())).await);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(harness.last_status().as_deref(), Some(message));
        assert!(!harness.statuses().iter().any(|status| status.contains("microphone access")));
    });
}

#[test]
fn test_recognition_error_closes_the_microphone() {
    run_local(async {
        let harness = harness(Options { engine: Some(Arc::new(FailingSpeechToText)), ..Options::default() });

        harness.controller.begin_dictation(false, false);

        assert!(eventually(SECOND, || !harness.audio_input.started.lock().unwrap().is_empty()).await);
        assert!(eventually(SECOND, || !harness.controller.microphone_open() && open_captures(&harness) == 0).await);
        assert!(!harness.controller.microphone_open());
    });
}

#[test]
fn test_nothing_is_recognized_or_kept_after_stop() {
    run_local(async {
        let harness = harness(Options { support: true, ..Options::default() });
        harness
            .speech
            .results
            .lock()
            .unwrap()
            .push(vec![Ok(Recognition::Final { text: "my bank pin is four four".into(), words: Vec::new() })]);
        harness.controller.begin_dictation(false, true);
        assert!(eventually(SECOND, || harness.controller.microphone_open()).await);

        harness.controller.cancel_input();
        assert_eq!(open_captures(&harness), 0);
        tokio::time::sleep(Duration::from_millis(200)).await;

        assert!(harness.dispatched.borrow().is_empty());
        assert!(harness.insertion.inserted.lock().unwrap().is_empty());
        assert_eq!(harness.clipboard.get_text(), None);
        assert!(harness.previews.borrow().iter().all(String::is_empty));
        let backup = harness.support.as_ref().unwrap().path().join(perry_core::dictation_backup::DIRECTORY_NAME);
        assert!(!backup.exists());
    });
}

#[test]
fn test_dictation_never_types_into_a_secure_field() {
    run_local(async {
        let harness = dictating_into(editor(), focused(&editor(), "text", true));

        dictate(&harness, "correct horse battery staple").await;

        assert_refused(&harness);
    });
}

#[test]
fn test_dictation_never_types_into_a_password_role() {
    run_local(async {
        let harness = dictating_into(editor(), focused(&editor(), "password text", false));

        dictate(&harness, "correct horse battery staple").await;

        assert_refused(&harness);
    });
}

#[test]
fn test_dictation_never_types_into_a_protected_app() {
    run_local(async {
        let manager = AppRef { id: PASSWORD_MANAGER.into(), name: "Bitwarden".into(), process_id: 88 };
        let harness = dictating_into(manager.clone(), focused(&manager, "text", false));

        dictate(&harness, "correct horse battery staple").await;

        assert_refused(&harness);
    });
}

#[test]
fn test_dictation_never_types_into_a_protected_window() {
    run_local(async {
        let Some(title) = perry_core::protected_apps::current_protected_titles().first() else { return };
        let harness = dictating_into(editor(), focused(&editor(), "text", false));
        harness.workspace.windows.lock().unwrap().push(Window {
            id: 1,
            app: editor(),
            title: format!("{} — Perry", title.to_uppercase()),
            frame: Rect::default(),
            z: 0,
            is_on_screen: true,
        });

        dictate(&harness, "correct horse battery staple").await;

        assert_refused(&harness);
    });
}

#[test]
fn test_focus_moving_to_a_secure_field_before_typing_is_refused() {
    run_local(async {
        let harness = dictating_into(editor(), focused(&editor(), "text", false));
        harness.controller.begin_dictation(false, true);
        assert!(eventually(SECOND, || harness.statuses().iter().any(|status| status.starts_with("Listening"))).await);

        harness.controller.handle_transcript("correct horse battery staple");
        harness.accessibility.focused.lock().unwrap().as_mut().unwrap().is_secure = true;
        tokio::time::sleep(Duration::from_millis(50)).await;
        harness.controller.join_input_work().await;

        assert_refused(&harness);
    });
}

#[test]
fn test_ordinary_field_still_receives_dictation() {
    run_local(async {
        let harness = dictating_into(editor(), focused(&editor(), "text", false));

        dictate(&harness, "see you at noon").await;

        assert_eq!(harness.insertion.inserted.lock().unwrap().len(), 1);
        assert!(!harness.statuses().contains(&SECURE_FIELD_REFUSAL.to_owned()));
    });
}

#[test]
fn test_the_systems_refusal_reaches_the_status_and_the_spoken_reply() {
    run_local(async {
        let harness = dictating_into(editor(), focused(&editor(), "text", false));
        *harness.insertion.refusal.lock().unwrap() =
            Some(ServiceError::Denied(perry_platform::text_insertion::ELEVATED_TARGET.into()));

        dictate(&harness, "see you at noon").await;

        let expected = format!(
            "I couldn’t type that, so I copied it. Paste it where you want it. {}",
            perry_platform::text_insertion::ELEVATED_TARGET
        );
        assert!(harness.statuses().contains(&expected), "{:?}", harness.statuses());
        assert_eq!(harness.clipboard.get_text().as_deref(), Some("see you at noon"));
        assert!(harness.insertion.inserted.lock().unwrap().is_empty());

        *harness.insertion.refusal.lock().unwrap() = Some(ServiceError::Failed("a modifier key is still held".into()));
        dictate(&harness, "see you at one").await;
        assert!(
            harness.statuses().contains(
                &"I couldn’t confirm the text went in, so I copied it. Paste it if it’s missing. A modifier key is still held."
                    .to_owned()
            ),
            "{:?}",
            harness.statuses()
        );
    });
}

fn speaking() -> Harness {
    let voice = Voice { id: "voice.en".into(), name: "Ava".into(), language: "en-US".into(), is_premium: true };
    let harness = harness(Options { voices: vec![voice], ..Options::default() });
    preferences::SPEECH_OUTPUT_ENABLED.set(harness.defaults.as_ref(), true);
    preferences::SPEECH_ENGINE.set(harness.defaults.as_ref(), "system".into());
    harness
}

async fn start_speaking(harness: &Harness) {
    harness.controller.speak("Here is a long answer that keeps going for a while.", false);
    assert!(eventually(SECOND, || harness.audio_output.playing() == 1).await);
    assert!(harness.controller.is_speaking());
}

#[test]
fn test_stop_silences_speech_at_once() {
    run_local(async {
        let harness = speaking();
        start_speaking(&harness).await;

        harness.controller.shut_up();

        assert_eq!(harness.audio_output.playing(), 0);
        assert!(!harness.controller.is_speaking());
    });
}

#[test]
fn test_talking_silences_speech_at_once() {
    run_local(async {
        let harness = speaking();
        start_speaking(&harness).await;

        harness.controller.begin_dictation(false, false);

        assert!(eventually(SECOND, || harness.audio_output.playing() == 0).await);
        assert!(!harness.controller.is_speaking());
        harness.controller.cancel_input();
    });
}

#[test]
fn test_wake_word_stop_closes_the_microphone_at_once() {
    run_local(async {
        let harness = harness(Options::default());
        let listener = harness.controller.wake_word_listener();

        listener.start();
        assert!(eventually(SECOND, || listener.microphone_open()).await);
        assert_eq!(open_captures(&harness), 1);

        listener.stop();

        assert!(!listener.microphone_open());
        assert!(!harness.controller.microphone_open());
        assert_eq!(open_captures(&harness), 0);
    });
}

#[test]
fn test_dictation_closes_the_wake_word_microphone() {
    run_local(async {
        let harness = harness(Options::default());
        harness.controller.set_start_dictation_capture(|| Ok(()));
        harness.controller.wake_word_listener().start();
        assert!(eventually(SECOND, || harness.controller.wake_word_listener().microphone_open()).await);

        harness.controller.begin_dictation(false, false);

        assert!(eventually(SECOND, || !harness.controller.wake_word_listener().microphone_open()).await);
        assert_eq!(open_captures(&harness), 0);
        harness.controller.cancel_input();
    });
}

#[test]
fn test_voice_code_never_writes_text_or_audio_to_logs() {
    let sources = [
        include_str!("../src/voice/controller.rs"),
        include_str!("../src/voice/dictation.rs"),
        include_str!("../src/voice/insertion.rs"),
        include_str!("../src/voice/push_to_talk.rs"),
        include_str!("../src/voice/speech_output.rs"),
        include_str!("../src/voice/wake_word.rs"),
        include_str!("../src/talk/speech.rs"),
    ];
    for source in sources {
        for forbidden in
            ["println!", "eprintln!", "print!", "eprint!", "dbg!", "log::", "tracing::", "PerfMark", "perf_mark"]
        {
            assert!(!source.contains(forbidden), "voice code calls {forbidden}");
        }
    }
}
