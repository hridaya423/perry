use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use perry_contract::state::home::ComposerMode;
use perry_contract::state::onboarding::{Beat, Facts, OnboardingSlice, PermissionSnapshot};
use perry_contract::wire::PermissionState;
use perry_engine::onboarding::coordinator::{OnboardingCoordinator, OnboardingServices};
use perry_engine::onboarding::interview::{InterviewEffects, InterviewModel};
use perry_engine::onboarding::listener::InterviewListener;
use perry_engine::permissions::grant_monitor::GrantStatus;
use perry_engine::voice::dictation::DictationAudio;
use perry_platform::PermissionStatus;
use perry_platform::audio_input::AudioFrames;
use perry_platform::defaults::MemoryDefaults;
use perry_platform::permissions::PlatformPermissions;
use perry_platform::service::{Events, ServiceResult};
use perry_platform::speech_to_text::{Recognition, SpeechToText};
use perry_platform::testing::FixedPermissionProbe;
use perry_platform::testing::audio_input::ScriptedAudioInput;
use perry_platform::testing::language::TableLanguageDetector;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

#[derive(Default)]
struct HeldRecognizer {
    open: Mutex<Vec<UnboundedSender<ServiceResult<Recognition>>>>,
}

impl HeldRecognizer {
    fn say(&self, recognition: Recognition) {
        for sender in self.open.lock().unwrap().iter() {
            let _ = sender.send(Ok(recognition.clone()));
        }
    }

    fn end(&self) {
        self.open.lock().unwrap().clear();
    }
}

impl SpeechToText for HeldRecognizer {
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
        self.open.lock().unwrap().push(sender);
        Ok(receiver)
    }

    fn stream_with_context(
        &self,
        audio: Events<AudioFrames>,
        language: Option<&str>,
        _context: &[String],
    ) -> ServiceResult<Events<ServiceResult<Recognition>>> {
        self.stream(audio, language)
    }
}

struct Rig {
    coordinator: OnboardingCoordinator,
    recognizer: Arc<HeldRecognizer>,
    input: Arc<ScriptedAudioInput>,
    spoken: Rc<RefCell<Vec<String>>>,
    started: Rc<RefCell<Vec<(String, ComposerMode)>>>,
    slice: Rc<RefCell<OnboardingSlice>>,
}

fn partial(text: &str) -> Recognition {
    Recognition::Partial { text: text.to_owned(), words: Vec::new() }
}

fn spoken_final(text: &str) -> Recognition {
    Recognition::Final { text: text.to_owned(), words: Vec::new() }
}

async fn rig(saved_goal: &str) -> Rig {
    let recognizer = Arc::new(HeldRecognizer::default());
    let input = Arc::new(ScriptedAudioInput::default());
    let audio = DictationAudio {
        input: input.clone(),
        engine: recognizer.clone(),
        languages: Arc::new(TableLanguageDetector::default()),
        supported_languages: vec!["en-US".into()],
        preferred_languages: vec!["en-US".into()],
    };
    let permissions = Arc::new(FixedPermissionProbe {
        accessibility: true,
        screen_recording: PermissionStatus::Granted,
        input_monitoring: true,
        microphone: PermissionStatus::Granted,
        microphone_request_result: true,
        platform: PlatformPermissions::default(),
    });
    let spoken = Rc::new(RefCell::new(Vec::new()));
    let started = Rc::new(RefCell::new(Vec::new()));
    let slice = Rc::new(RefCell::new(OnboardingSlice::default()));
    let (say_log, start_log, slice_log, listening_log) =
        (spoken.clone(), started.clone(), slice.clone(), slice.clone());
    let granted = PermissionSnapshot {
        accessibility: true,
        screen_recording: PermissionState::Granted,
        microphone: PermissionState::Granted,
        input_monitoring: true,
    };
    let defaults = Arc::new(MemoryDefaults::default());
    let coordinator = OnboardingCoordinator::new(OnboardingServices {
        defaults: defaults.clone(),
        show_notch: Rc::new(|| {}),
        collapse_notch: Rc::new(|| {}),
        set_home_onboarding: Rc::new(|_| {}),
        permission_probe: Rc::new(move || async move { granted }.boxed_local()),
        microphone_status: Rc::new(|| PermissionStatus::Granted),
        request_microphone: Rc::new(|| true),
        open_privacy: Rc::new(|_| {}),
        guide_permission: Rc::new(|_| async { GrantStatus::Granted }.boxed_local()),
        relaunch: Rc::new(|| {}),
        speak_and_wait: Rc::new(move |line| {
            say_log.borrow_mut().push(line.to_owned());
            async {}.boxed_local()
        }),
        save_profile_field: Rc::new(|_, _| {}),
        profile_field: Rc::new(|_| None),
        set_login_item: Rc::new(|_| {}),
        mark: Rc::new(|_| {}),
        make_interview: Rc::new(|name| InterviewModel::new(name, InterviewEffects::default())),
        installed_apps: Rc::new(Vec::new),
        screen_recording_usable: Rc::new(|| true),
        start_conversation: Rc::new(move |text, mode| start_log.borrow_mut().push((text.to_owned(), mode))),
        listener: InterviewListener::new(
            Some(audio),
            permissions,
            Rc::new(move |listening| listening_log.borrow_mut().listening = listening),
        ),
        changed: Rc::new(move |next| *slice_log.borrow_mut() = next.clone()),
        registers_login_item: false,
    });
    coordinator.run(true);
    let director = coordinator.director().unwrap();
    perry_engine::preferences::ONBOARDING_BEAT.set(defaults.as_ref(), Some("interview".into()));
    director.start(true);
    assert_eq!(director.beat(), Some(Beat::FirstGoal));
    tokio::task::yield_now().await;
    assert!(input.started.lock().unwrap().is_empty());
    assert!(spoken.borrow().is_empty());
    assert!(director.interview().is_none());
    director.go_back();
    assert_eq!(director.beat(), Some(Beat::Access));
    director.start(false);
    let interview = coordinator.interview().unwrap();
    interview.set_facts(Facts { goal: saved_goal.to_owned(), ..interview.facts() });
    for _ in 0..3 {
        director.skip();
    }
    assert_eq!(director.beat(), Some(Beat::FirstGoal));
    Rig { coordinator, recognizer, input, spoken, started, slice }
}

async fn eventually(mut condition: impl FnMut() -> bool) -> bool {
    for _ in 0..200 {
        if condition() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

#[tokio::test(flavor = "current_thread")]
async fn test_first_goal_beat_speaks_its_title_then_shows_partials_and_a_yes_begins_the_saved_goal() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let rig = rig("spreadsheets").await;
            assert!(eventually(|| rig.slice.borrow().listening).await, "the beat never started listening");
            assert_eq!(rig.spoken.borrow().as_slice(), ["Shall we start with spreadsheets?"]);
            assert_eq!(rig.input.started.lock().unwrap().len(), 1);
            assert_eq!(rig.slice.borrow().heard, "");

            rig.recognizer.say(partial("yes"));
            assert!(eventually(|| rig.slice.borrow().heard == "yes").await, "the partial never reached `heard`");
            assert!(rig.slice.borrow().listening);
            assert!(rig.started.borrow().is_empty());

            rig.recognizer.say(spoken_final("yes"));
            rig.recognizer.end();
            assert!(eventually(|| !rig.started.borrow().is_empty()).await, "a yes did not begin the saved goal");
            assert_eq!(
                rig.started.borrow().as_slice(),
                [("I want to learn spreadsheets.".to_owned(), ComposerMode::Ask)]
            );
            assert!(eventually(|| rig.slice.borrow().beat.is_none()).await);
            assert_eq!(rig.slice.borrow().heard, "");
            assert!(!rig.slice.borrow().listening);
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_short_no_clears_the_saved_goal_and_asks_again() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let rig = rig("spreadsheets").await;
            assert!(eventually(|| rig.slice.borrow().listening).await);
            rig.recognizer.say(spoken_final("no"));
            rig.recognizer.end();
            assert!(
                eventually(|| rig.spoken.borrow().len() == 2).await,
                "the beat did not ask again: {:?}",
                rig.spoken.borrow()
            );
            assert_eq!(rig.spoken.borrow()[1], "What do you want to learn first?");
            assert!(rig.started.borrow().is_empty());
            assert_eq!(rig.slice.borrow().interview.as_ref().unwrap().facts.goal, "");
            assert!(eventually(|| rig.slice.borrow().listening).await, "the beat did not listen again");
            assert_eq!(rig.slice.borrow().heard, "");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_typing_stops_the_listener_and_clears_what_was_heard() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let rig = rig("").await;
            assert!(eventually(|| rig.slice.borrow().listening).await);
            assert_eq!(rig.spoken.borrow().as_slice(), ["What do you want to learn first?"]);
            rig.recognizer.say(partial("learn sq"));
            assert!(eventually(|| rig.slice.borrow().heard == "learn sq").await);

            rig.coordinator.begin_first_task(Some(""), "");
            assert!(!rig.slice.borrow().listening);
            assert_eq!(rig.slice.borrow().heard, "");
            assert_eq!(rig.slice.borrow().beat, Some(Beat::FirstGoal));
            assert!(rig.started.borrow().is_empty());

            rig.coordinator.interview().unwrap().set_draft("anything");
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(!rig.slice.borrow().listening, "the beat listened again after Type");
            assert_eq!(rig.spoken.borrow().len(), 1);
        })
        .await;
}
