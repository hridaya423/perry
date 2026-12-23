mod talk_support;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::{FutureExt, StreamExt};
use perry_brain::error::BrainError;
use perry_brain::geometry::CgRect;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelEvent, ModelProvider, ModelRequest, ModelStopReason, ModelTier, ProviderId,
};
use perry_brain::privacy::personal_details::PersonalDetails;
use perry_brain::privacy::redacting_provider::{RedactingProvider, RedactionVaults};
use perry_brain::talk::deixis_resolver::SpokenWord;
use perry_brain::talk::inline_markup_parser::{DrawCommand, DrawVerb};
use perry_brain::thread_store::ThreadStore;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::PerryToolHost;
use perry_drivers::models::screen::ScreenTargetHint;
use perry_drivers::testing::FakeScreenWorker;
use perry_engine::agent::coordinator::{AgentCoordinator, ProviderSource, RunKind};
use perry_engine::agent::worker_lease::testing::FakeScreenWorkers;
use perry_engine::session::controller::SessionState;
use perry_engine::talk::capture::TalkObservationCapture;
use perry_engine::talk::observer::LocalTalkObserver;
use perry_engine::talk::session::{AcceptedInput, FailureRecovery, Phase, PrivacyPane, TalkRun, TalkServices};
use perry_guide::ax_models::{AXSensitivity, AXSnapshot, Role};
use perry_guide::guide_plan::{GuideError, GuideObservation, GuidePlannerError};
use perry_overlay::state::BuddyState;
use perry_platform::accessibility::NearbyElement;
use perry_platform::geometry::{Point, Rect};
use perry_platform::image_codec::RustImageCodec;
use perry_platform::testing::accessibility::MemoryAccessibility;
use perry_platform::testing::window_capture::FixedWindowCapture;
use perry_platform::testing::workspace::MemoryWorkspace;
use perry_platform::window_capture::CapturedImage;
use perry_platform::workspace::{AppRef, Window};
use perry_voice::realtime::talk_voice::{TalkSpeechError, TalkSpeechInput, TalkSpeechOutput};
use talk_support::{
    Barrier, Input, OutputStub, SilentOutput, editor_observation, element, frame, main_actor, one_password_id,
    open_run, overlay, session_controller, sleep_ms, talk_session, wait_until, yield_now,
};
use tokio::sync::mpsc;
use uuid::Uuid;

struct Probe {
    captures: Cell<usize>,
    capture_dropped: Cell<usize>,
    warms: Cell<usize>,
    inputs: Cell<usize>,
    input_cancels: Rc<Cell<usize>>,
    runs: RefCell<Vec<String>>,
    circled: RefCell<Vec<Option<CgRect>>>,
}

impl Probe {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            captures: Cell::new(0),
            capture_dropped: Cell::new(0),
            warms: Cell::new(0),
            inputs: Cell::new(0),
            input_cancels: Rc::new(Cell::new(0)),
            runs: RefCell::new(Vec::new()),
            circled: RefCell::new(Vec::new()),
        })
    }
}

struct CountingInput {
    text: String,
    cancels: Rc<Cell<usize>>,
}

#[async_trait(?Send)]
impl TalkSpeechInput for CountingInput {
    async fn start(&self) -> Result<(), TalkSpeechError> {
        Ok(())
    }
    async fn finalize(&self) -> (String, Vec<SpokenWord>) {
        (self.text.clone(), Vec::new())
    }
    fn cancel(&self) {
        self.cancels.set(self.cancels.get() + 1);
    }
}

struct DropFlag(Rc<Probe>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.capture_dropped.set(self.0.capture_dropped.get() + 1);
    }
}

fn probe_services(
    probe: &Rc<Probe>,
    text: &str,
    capture: impl Fn() -> talk_support::Observed + 'static,
    output: Rc<dyn TalkSpeechOutput>,
    run: impl Fn(AcceptedInput) -> TalkRun + 'static,
) -> TalkServices {
    let (inputs, warms, captures, runs) = (probe.clone(), probe.clone(), probe.clone(), probe.clone());
    let text = text.to_owned();
    let mut services = TalkServices::new(
        Rc::new(move || -> Rc<dyn TalkSpeechInput> {
            inputs.inputs.set(inputs.inputs.get() + 1);
            Rc::new(CountingInput { text: text.clone(), cancels: inputs.input_cancels.clone() })
        }),
        output,
        Rc::new(move || {
            captures.captures.set(captures.captures.get() + 1);
            capture()
        }),
        Rc::new(|text, thread_id, _| AcceptedInput::saved(thread_id.unwrap_or_else(Uuid::new_v4), text)),
        Rc::new(move |input: AcceptedInput, spatial| {
            runs.runs.borrow_mut().push(input.request.text.clone());
            runs.circled.borrow_mut().push(spatial.and_then(|spatial| spatial.circled_area));
            run(input)
        }),
    );
    services.warm = Rc::new(move || {
        warms.warms.set(warms.warms.get() + 1);
        async {}.boxed_local()
    });
    services
}

fn never_ends(probe: &Rc<Probe>) -> impl Fn() -> talk_support::Observed + 'static {
    let probe = probe.clone();
    move || {
        let flag = DropFlag(probe.clone());
        async move {
            let _flag = flag;
            futures::future::pending::<()>().await;
            Ok(editor_observation())
        }
        .boxed_local()
    }
}

fn answers(text: &'static str) -> impl Fn(AcceptedInput) -> TalkRun {
    move |input| {
        talk_support::scripted_run(
            input.thread_id,
            vec![AgentLoopEvent::TextDelta(text.into()), AgentLoopEvent::Finished(AgentFinish::Completed)],
        )
    }
}

#[test]
fn readme_promises_reading_only_while_you_ask() {
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let readme = std::fs::read_to_string(repository.join("README.md")).unwrap();
    assert!(readme.contains("Perry reads it only while you ask"), "the README's promise changed");
}

#[test]
fn test_reads_the_screen_and_opens_the_microphone_only_after_the_hold_commits() {
    main_actor(async {
        let probe = Probe::new();
        let output = Rc::new(SilentOutput::default());
        let talk = talk_session(
            &session_controller(),
            &overlay(),
            Rc::new(OutputStub::default()),
            probe_services(&probe, "Explain this", never_ends(&probe), output, answers("Done. ")),
        );
        talk.key_down();
        sleep_ms(50).await;
        assert_eq!((probe.captures.get(), probe.warms.get(), probe.inputs.get()), (0, 0, 0));
        talk.hold_cancelled();
        sleep_ms(50).await;
        assert_eq!((probe.captures.get(), probe.warms.get(), probe.inputs.get()), (0, 0, 0));

        talk.key_down();
        talk.hold_committed();
        assert!(wait_until(|| probe.captures.get() == 1).await);
        assert_eq!((probe.warms.get(), probe.inputs.get()), (1, 1));
        talk.cancel();
    });
}

#[test]
fn test_ending_the_turn_drops_an_unfinished_screen_read_and_closes_the_microphone() {
    main_actor(async {
        for end in ["cancel", "barge in", "hold cancelled"] {
            let probe = Probe::new();
            let talk = talk_session(
                &session_controller(),
                &overlay(),
                Rc::new(OutputStub::default()),
                probe_services(
                    &probe,
                    "Explain this",
                    never_ends(&probe),
                    Rc::new(SilentOutput::default()),
                    answers("x"),
                ),
            );
            talk.key_down();
            talk.hold_committed();
            assert!(wait_until(|| probe.captures.get() == 1).await, "{end}");
            match end {
                "cancel" => talk.cancel(),
                "barge in" => talk.key_down(),
                _ => talk.hold_cancelled(),
            }
            assert!(wait_until(|| probe.capture_dropped.get() == 1).await, "{end}: the screen read kept running");
            assert_eq!(probe.input_cancels.get(), 1, "{end}: the microphone stayed open");
            talk.cancel();
        }
    });
}

#[test]
fn test_a_turn_cancelled_while_saving_never_reads_the_screen_again_or_sends() {
    main_actor(async {
        let probe = Probe::new();
        let save = Barrier::default();
        let output = Rc::new(SilentOutput::default());
        let mut services = probe_services(
            &probe,
            "Explain this",
            || async { Ok(editor_observation()) }.boxed_local(),
            output.clone(),
            answers("Done. "),
        );
        let gate = save.clone();
        services.accept_input = Rc::new(move |text, thread_id, _| {
            let gate = gate.clone();
            AcceptedInput::new(
                thread_id.unwrap_or_else(Uuid::new_v4),
                perry_brain::thread_store::WaitingInput::new(Uuid::new_v4(), text, perry_core::date::Date::now()),
                async move {
                    gate.wait().await;
                    Ok(())
                },
            )
        });
        let talk = talk_session(&session_controller(), &overlay(), Rc::new(OutputStub::default()), services);
        talk.key_down();
        talk.hold_committed();
        talk.key_up();
        sleep_ms(400).await;
        talk.cancel();
        save.release();
        sleep_ms(100).await;
        assert_eq!(probe.captures.get(), 1);
        assert!(probe.runs.borrow().is_empty());
        assert!(output.spoken.borrow().is_empty());
        assert_eq!(talk.phase(), Phase::Idle);
    });
}

fn protected_observation() -> GuideObservation {
    GuideObservation::new(AXSnapshot::new(one_password_id(), "Vault", Vec::new()))
        .identified(Some(9), Some(9), Some(1))
        .with_window_bounds(frame(0.0, 0.0, 400.0, 300.0))
        .with_screenshot(vec![1, 2, 3], "image/jpeg")
}

#[test]
fn test_a_protected_window_and_its_circled_area_never_reach_the_model() {
    main_actor(async {
        let probe = Probe::new();
        let output = Rc::new(OutputStub::default());
        let overlay = overlay();
        let mut services = probe_services(
            &probe,
            "What is this?",
            || async { Ok(protected_observation()) }.boxed_local(),
            Rc::new(SilentOutput::default()),
            answers("x"),
        );
        services.circled_area = Rc::new(|| Some(CgRect::new(10.0, 10.0, 100.0, 100.0)));
        let talk = talk_session(&session_controller(), &overlay, output.clone(), services);
        talk.key_down();
        talk.hold_committed();
        talk.key_up();
        assert!(wait_until(|| talk.phase() == Phase::Idle).await);
        assert!(probe.runs.borrow().is_empty());
        assert!(probe.circled.borrow().is_empty());
        assert_eq!(overlay.borrow().buddy_state, BuddyState::Blocked);
        assert_eq!(
            output.failures.borrow().last().map(|(message, _)| message.as_str()),
            Some(GuidePlannerError::ProtectedWindow.to_string().as_str())
        );
    });
}

#[test]
fn test_the_circled_area_goes_with_an_unprotected_window() {
    main_actor(async {
        let probe = Probe::new();
        let mut services = probe_services(
            &probe,
            "What is this?",
            || async { Ok(editor_observation()) }.boxed_local(),
            Rc::new(SilentOutput::default()),
            answers("Done. "),
        );
        services.circled_area = Rc::new(|| Some(CgRect::new(10.0, 10.0, 100.0, 100.0)));
        let talk = talk_session(&session_controller(), &overlay(), Rc::new(OutputStub::default()), services);
        talk.key_down();
        talk.hold_committed();
        talk.key_up();
        assert!(wait_until(|| probe.runs.borrow().len() == 1).await);
        assert_eq!(*probe.circled.borrow(), [Some(CgRect::new(10.0, 10.0, 100.0, 100.0))]);
        talk.cancel();
    });
}

fn window(id: u64, app_id: &str, process_id: u32, title: &str) -> Window {
    Window {
        id,
        app: AppRef { id: app_id.into(), name: title.into(), process_id },
        title: title.into(),
        frame: Rect::new(0.0, 0.0, 400.0, 300.0),
        z: 0,
        is_on_screen: true,
    }
}

fn capture_of(window_id: u64) -> FixedWindowCapture {
    let image = CapturedImage { width: 8, height: 6, rgba: vec![200; 8 * 6 * 4] };
    FixedWindowCapture { allowed: true, images: BTreeMap::from([(window_id, image)]), requests: Mutex::new(Vec::new()) }
}

fn hint(window_id: i64) -> ScreenTargetHint {
    ScreenTargetHint { window_id: Some(window_id), ..ScreenTargetHint::default() }
}

#[test]
fn test_the_local_observer_never_captures_a_protected_window() {
    main_actor(async {
        let workspace = Arc::new(MemoryWorkspace { process_id: 1, ..MemoryWorkspace::default() });
        workspace.windows.lock().unwrap().push(window(9, one_password_id(), 9, "Vault"));
        workspace.windows.lock().unwrap().push(window(7, "editor", 7, "Document"));
        let capture = Arc::new(capture_of(9));
        let accessibility = Arc::new(MemoryAccessibility::default());
        *accessibility.nearby.lock().unwrap() = vec![
            NearbyElement {
                role: "button".into(),
                label: Some("Save".into()),
                frame: Rect::new(10.0, 20.0, 60.0, 24.0),
                is_secure: false,
            },
            NearbyElement {
                role: "textField".into(),
                label: None,
                frame: Rect::new(10.0, 50.0, 200.0, 24.0),
                is_secure: true,
            },
        ];
        let observer =
            LocalTalkObserver::new(workspace.clone(), accessibility.clone(), capture.clone(), Arc::new(RustImageCodec));

        let refused = observer.observe(&hint(9), None).await;
        assert!(matches!(refused, Err(GuideError::Planner(GuidePlannerError::ProtectedWindow))));
        assert!(capture.requests.lock().unwrap().is_empty());
        assert!(accessibility.nearby_asked.lock().unwrap().is_empty(), "a protected window's elements were read");

        let capture = Arc::new(capture_of(7));
        let observer =
            LocalTalkObserver::new(workspace, accessibility.clone(), capture.clone(), Arc::new(RustImageCodec));
        let seen = observer.observe(&hint(7), Some(Point::new(30.0, 30.0))).await.unwrap();
        assert_eq!(seen.snapshot.app_bundle_id, "editor");
        assert!(seen.screenshot_data.is_some());
        assert_eq!(*capture.requests.lock().unwrap(), [7]);
        let asked = accessibility.nearby_asked.lock().unwrap().clone();
        assert_eq!(
            asked.iter().map(|(app, point)| (app.id.as_str(), *point)).collect::<Vec<_>>(),
            [("editor", Point::new(30.0, 30.0))]
        );
        let elements: Vec<(&str, Role, Option<&str>, bool, AXSensitivity)> = seen
            .snapshot
            .elements
            .iter()
            .map(|element| {
                (
                    element.stable_id.as_str(),
                    element.role,
                    element.label.as_deref(),
                    element.is_actionable,
                    element.sensitivity,
                )
            })
            .collect();
        assert_eq!(
            elements,
            [
                ("local-0", Role::Button, Some("Save"), true, AXSensitivity::Unknown),
                ("local-1", Role::TextField, None, true, AXSensitivity::Secure),
            ]
        );
    });
}

fn capture_with(
    read: Result<GuideObservation, GuideError>,
    window_capture: &Arc<FixedWindowCapture>,
) -> TalkObservationCapture {
    let workspace = Arc::new(MemoryWorkspace { process_id: 1, ..MemoryWorkspace::default() });
    workspace.windows.lock().unwrap().push(window(7, "editor", 7, "Document"));
    let read = Rc::new(RefCell::new(Some(read)));
    TalkObservationCapture {
        workers: Arc::new(FakeScreenWorkers::new(Arc::new(FakeScreenWorker::default()))),
        target_hint: Rc::new(|| hint(7)),
        app_bundle_id: Rc::new(|_| Some("editor".into())),
        read_tree: Rc::new(move |_, _| {
            let result = read.borrow_mut().take().unwrap();
            async move { result }.boxed_local()
        }),
        local: LocalTalkObserver::new(
            workspace,
            Arc::new(MemoryAccessibility::default()),
            window_capture.clone(),
            Arc::new(RustImageCodec),
        ),
        pointer: Rc::new(|| None),
    }
}

#[test]
fn test_a_screen_read_the_worker_refused_or_cancelled_never_falls_back_to_a_screenshot() {
    main_actor(async {
        for (read, expected) in [
            (Err(GuideError::Planner(GuidePlannerError::ProtectedWindow)), "protected"),
            (Err(GuideError::Cancelled), "cancelled"),
        ] {
            let window_capture = Arc::new(capture_of(7));
            let result = capture_with(read, &window_capture).capture().await;
            assert!(result.is_err(), "{expected}");
            assert!(window_capture.requests.lock().unwrap().is_empty(), "{expected}: fell back to a screenshot");
        }
    });
}

#[test]
fn test_a_failed_worker_read_falls_back_to_the_window_screenshot() {
    main_actor(async {
        let window_capture = Arc::new(capture_of(7));
        let failure = GuideError::other(std::io::Error::other("cua-driver is missing"));
        let observation = capture_with(Err(failure), &window_capture).capture().await.unwrap();
        assert_eq!(observation.window_id, Some(7));
        assert!(observation.screenshot_data.is_some());
        assert_eq!(*window_capture.requests.lock().unwrap(), [7]);

        let window_capture = Arc::new(capture_of(7));
        let read = capture_with(Ok(editor_observation()), &window_capture).capture().await.unwrap();
        assert_eq!(read.snapshot.app_bundle_id, "com.example.Editor");
        assert!(window_capture.requests.lock().unwrap().is_empty());
    });
}

#[test]
fn test_barge_in_stops_speech_and_drops_the_rest_of_the_old_answer() {
    main_actor(async {
        let output = Rc::new(SilentOutput::default());
        let pending: Rc<RefCell<Option<mpsc::UnboundedSender<AgentLoopEvent>>>> = Rc::default();
        let slot = pending.clone();
        let talk = talk_session(
            &session_controller(),
            &overlay(),
            Rc::new(OutputStub::default()),
            talk_support::services_with(
                || -> Rc<dyn TalkSpeechInput> { Input::new("Explain this") },
                output.clone(),
                editor_observation,
                move |input| {
                    let (run, sender) = open_run(input.thread_id);
                    *slot.borrow_mut() = Some(sender);
                    run
                },
            ),
        );
        talk.key_down();
        talk.hold_committed();
        talk.key_up();
        assert!(wait_until(|| pending.borrow().is_some()).await);
        let send = |event| {
            let _ = pending.borrow().as_ref().unwrap().send(event);
        };
        send(AgentLoopEvent::TextDelta("One. ".into()));
        assert!(wait_until(|| *output.spoken.borrow() == ["One."]).await);
        let shut_ups = output.shut_ups.get();
        talk.key_down();
        assert_eq!(output.shut_ups.get(), shut_ups + 1);
        send(AgentLoopEvent::TextDelta("Two. ".into()));
        send(AgentLoopEvent::Finished(AgentFinish::Completed));
        sleep_ms(50).await;
        assert_eq!(*output.spoken.borrow(), ["One."]);
        assert_eq!(talk.phase(), Phase::Listening);
        talk.cancel();
    });
}

#[test]
fn test_a_replaced_question_never_shows_or_speaks_the_old_answer() {
    main_actor(async {
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let first = Barrier::default();
        let gate = first.clone();
        let mut services = talk_support::scripted_runner(
            || {},
            move |call| {
                let gate = gate.clone();
                async move {
                    if call == 1 {
                        gate.wait().await;
                        return talk_support::answering("Old answer.");
                    }
                    futures::future::pending::<()>().await;
                    Vec::new()
                }
                .boxed_local()
            },
        );
        services.capture = Rc::new(|| async { Ok(editor_observation()) }.boxed_local());
        let talk = talk_session(&session, &overlay(), output.clone(), services);
        talk.submit_composer("First");
        sleep_ms(50).await;
        talk.submit_composer("Replacement");
        sleep_ms(50).await;
        first.release();
        sleep_ms(50).await;
        let SessionState::Asking(ask) = session.borrow().state().clone() else { panic!("expected asking") };
        assert_eq!(ask.question, "Replacement");
        assert_eq!(ask.answer_text, None);
        assert!(output.spoken.borrow().is_empty());
        talk.cancel();
    });
}

#[test]
fn test_screen_recording_notice_is_offered_once_when_there_is_no_screenshot() {
    main_actor(async {
        let output = Rc::new(OutputStub::default());
        let probe = Probe::new();
        let mut services = probe_services(
            &probe,
            "Explain this",
            || async { Ok(editor_observation()) }.boxed_local(),
            Rc::new(SilentOutput::default()),
            answers("Done. "),
        );
        services.screen_recording_granted = Rc::new(|| false);
        let talk = talk_session(&session_controller(), &overlay(), output.clone(), services);
        for turn in 1..=2 {
            talk.key_down();
            talk.hold_committed();
            talk.key_up();
            assert!(wait_until(|| probe.runs.borrow().len() == turn).await);
            assert!(wait_until(|| talk.phase() == Phase::Idle).await);
        }
        let notices: Vec<_> = output
            .failures
            .borrow()
            .iter()
            .filter(|(_, recovery)| *recovery == Some(FailureRecovery::Privacy(PrivacyPane::ScreenRecording)))
            .cloned()
            .collect();
        assert_eq!(notices.len(), 1);
        talk.cancel();
    });
}

#[test]
fn test_marks_land_on_named_elements_and_follow_their_window() {
    main_actor(async {
        let overlay = overlay();
        let window = Rc::new(Cell::new(Rect::new(0.0, 0.0, 800.0, 600.0)));
        let moved = window.clone();
        let finished = Rc::new(Cell::new(false));
        let mut services = talk_support::services_with(
            || -> Rc<dyn TalkSpeechInput> { Input::new("Where is save") },
            Rc::new(SilentOutput::default()),
            || {
                GuideObservation::new(AXSnapshot::new(
                    "com.example.Editor",
                    "Document",
                    vec![element("save", Role::Button, "Save", frame(10.0, 20.0, 80.0, 30.0), AXSensitivity::Ordinary)],
                ))
                .identified(Some(42), Some(7), None)
                .with_window_bounds(frame(0.0, 0.0, 800.0, 600.0))
            },
            |input| {
                talk_support::scripted_run(
                    input.thread_id,
                    vec![
                        AgentLoopEvent::Draw(DrawCommand::new(DrawVerb::Ring, Some("e1".into()), Some("Save".into()))),
                        AgentLoopEvent::TextDelta("Here. ".into()),
                        AgentLoopEvent::Finished(AgentFinish::Completed),
                    ],
                )
            },
        );
        services.window_frame = Rc::new(move |id| (id == 7).then(|| moved.get()));
        let talk = talk_session(&session_controller(), &overlay, Rc::new(OutputStub::default()), services);
        let done = finished.clone();
        talk.set_on_turn_completed(move || done.set(true));
        talk.key_down();
        talk.hold_committed();
        talk.key_up();
        assert!(wait_until(|| finished.get()).await);
        let ring = overlay.borrow().guidance_overlays.first().and_then(|mark| mark.rect).expect("a ring on Save");
        assert_eq!(ring, Rect::new(2.0, 12.0, 96.0, 46.0));
        assert_eq!(overlay.borrow().guidance_overlays[0].style.caption.as_deref(), Some("Save"));
        window.set(Rect::new(30.0, 40.0, 800.0, 600.0));
        assert!(
            wait_until(|| overlay.borrow().guidance_overlays[0].rect == Some(Rect::new(32.0, 52.0, 96.0, 46.0))).await
        );
        talk.cancel();
        assert!(overlay.borrow().guidance_overlays.is_empty());
    });
}

struct Recording {
    requests: Mutex<Vec<ModelRequest>>,
}

#[async_trait]
impl ModelProvider for Recording {
    fn id(&self) -> ProviderId {
        ProviderId::new(ProviderId::CODEX)
    }
    fn display_name(&self) -> String {
        "Recording".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::VISION | ModelCapabilities::STREAMING
    }
    fn stream(&self, request: ModelRequest) -> EventStream {
        self.requests.lock().unwrap().push(request);
        Box::pin(futures::stream::iter([
            Ok(ModelEvent::TextDelta("Sent. ".into())),
            Ok(ModelEvent::Done(ModelStopReason::EndTurn)),
        ]))
    }
    async fn warm(&self) {}
    async fn context_window(&self, _tier: ModelTier) -> Result<Option<i64>, BrainError> {
        Ok(None)
    }
}

#[test]
fn test_a_spoken_question_reaches_the_provider_with_personal_details_hidden() {
    main_actor(async {
        let recording = Arc::new(Recording { requests: Mutex::new(Vec::new()) });
        let vaults = Arc::new(RedactionVaults::new(Arc::new(Vec::new)));
        let base: Arc<dyn ModelProvider> = recording.clone();
        let source: ProviderSource = Rc::new(move |_| {
            let provider: Arc<dyn ModelProvider> = Arc::new(RedactingProvider::new(base.clone(), vaults.clone()));
            async move { Ok(provider) }.boxed_local()
        });
        let root = std::env::temp_dir().join(format!("perry-talk-safety-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let coordinator = AgentCoordinator::builder(
            source,
            Arc::new(PerryToolHost::new(Vec::new())),
            Arc::new(ThreadStore::new(&root)),
            Arc::new(ToolConsentStore::new(None)),
        )
        .build();
        let finished = Rc::new(Cell::new(false));
        let mut services = talk_support::services_with(
            || -> Rc<dyn TalkSpeechInput> { Input::new("Email jane.doe@example.com the notes") },
            Rc::new(SilentOutput::default()),
            editor_observation,
            |_| unreachable!(),
        );
        services.run = Rc::new(move |input, spatial| TalkRun {
            thread_id: input.thread_id,
            events: coordinator
                .run(
                    input.thread_id,
                    &input.request.text,
                    RunKind::Talk(spatial.map(Box::new)),
                    Uuid::new_v4(),
                    None,
                    None,
                )
                .boxed_local(),
            completion: None,
        });
        let talk = talk_session(&session_controller(), &overlay(), Rc::new(OutputStub::default()), services);
        let done = finished.clone();
        talk.set_on_turn_completed(move || done.set(true));
        talk.key_down();
        talk.hold_committed();
        talk.key_up();
        assert!(wait_until(|| finished.get()).await);
        let requests = recording.requests.lock().unwrap().clone();
        assert!(!requests.is_empty());
        for request in &requests {
            let sent = format!("{request:?}");
            assert!(!sent.contains("jane.doe@example.com"), "the email reached the provider");
            assert!(request.system.contains(PersonalDetails::NOTE));
        }
        talk.cancel();
        yield_now().await;
        let _ = std::fs::remove_dir_all(root);
    });
}

#[test]
fn test_no_log_or_print_call_in_the_talk_module() {
    let sources = [
        include_str!("../src/talk/session.rs"),
        include_str!("../src/talk/capture.rs"),
        include_str!("../src/talk/observer.rs"),
        include_str!("../src/talk/marks.rs"),
        include_str!("../src/talk/pointer_trace.rs"),
        include_str!("../src/talk/context.rs"),
        include_str!("../src/talk/ink_accent.rs"),
    ];
    for source in sources {
        for call in ["println!", "eprintln!", "print!(", "eprint!(", "dbg!(", "log::", "tracing::", ".log("] {
            assert!(!source.contains(call), "talk code must not log what Perry heard or read: {call}");
        }
    }
}

#[test]
fn talk_divergences_cite_swift_lines() {
    for (citation, note) in perry_engine::talk::DIVERGENCES {
        let (path, line) = citation.rsplit_once(':').expect("path:line");
        assert!(path.starts_with("App/") || path.starts_with("AppTests/"), "{citation}");
        assert!(path.ends_with(".swift"), "{citation}");
        assert!(line.split('-').all(|part| part.parse::<u32>().is_ok()), "{citation}");
        assert!(!note.is_empty());
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let source =
            std::fs::read_to_string(repository.join(path)).unwrap_or_else(|_| panic!("{citation} does not exist"));
        let last = line.split('-').map(|part| part.parse::<usize>().unwrap()).max().unwrap();
        assert!(source.lines().count() >= last, "{citation} is past the end of the file");
    }
}
