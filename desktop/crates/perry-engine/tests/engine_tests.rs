mod foreground_support;

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use perry_contract::fixtures::StateFixture;
use perry_contract::state::SliceValue;
use perry_contract::state::session::SessionSlice;
use perry_contract::ui::MenuItem;
use perry_drivers::testing::FakeScreenWorker;
use perry_engine::agent::worker_lease::testing::FakeScreenWorkers;
use perry_engine::app::interaction::VoicePlatform;
use perry_engine::app::launch_overrides::LaunchOverrides;
use perry_engine::app::subsystems::{Engine, EngineConfig, Platform};
use perry_engine::testing::shell::{RecordingShell, ShellCall};
use perry_platform::defaults::MemoryDefaults;
use perry_platform::permissions::{PermissionStatus, PlatformPermissions};
use perry_platform::testing;
use perry_platform::testing::FixedPermissionProbe;
use perry_platform::testing::MemorySecretStore;
use perry_platform::testing::accessibility::MemoryAccessibility;
use perry_platform::testing::clipboard::MemoryClipboard;
use perry_platform::testing::focus_mode::FixedFocusMode;
use perry_platform::testing::notifier::RecordingNotifier;
use perry_platform::testing::pdf_text::FixedPdfText;
use perry_platform::testing::url_opener::RecordingUrlOpener;
use perry_platform::testing::workspace::MemoryWorkspace;

struct Built {
    engine: Engine,
    shell: Rc<RecordingShell>,
    root: tempfile::TempDir,
    hotkeys: Arc<testing::global_hotkeys::MemoryGlobalHotkeys>,
    speech: Arc<testing::speech_to_text::ScriptedSpeechToText>,
    workspace: Arc<MemoryWorkspace>,
    secrets: Arc<MemorySecretStore>,
    login_item: Arc<testing::login_item::MemoryLoginItem>,
    defaults: Arc<MemoryDefaults>,
}

const PERRY_PID: u32 = 4242;

fn display() -> perry_platform::displays::Display {
    use perry_platform::geometry::Rect;
    perry_platform::displays::Display {
        id: "display-1".into(),
        frame: Rect::new(0.0, 0.0, 1920.0, 1080.0),
        visible_frame: Rect::new(0.0, 0.0, 1920.0, 1040.0),
        scale: 1.0,
        has_notch: false,
    }
}

fn build() -> Built {
    build_with(LaunchOverrides::default())
}

fn build_with(overrides: LaunchOverrides) -> Built {
    build_launch(overrides, true)
}

fn build_first_launch() -> Built {
    build_launch(LaunchOverrides::default(), false)
}

fn build_launch(overrides: LaunchOverrides, onboarded: bool) -> Built {
    build_holding(overrides, onboarded, Vec::new())
}

fn build_holding(
    overrides: LaunchOverrides,
    onboarded: bool,
    taken: Vec<perry_platform::global_hotkeys::Chord>,
) -> Built {
    let root = tempfile::tempdir().unwrap();
    let mut hotkeys = testing::global_hotkeys::MemoryGlobalHotkeys::default();
    hotkeys.taken = taken;
    let hotkeys = Arc::new(hotkeys);
    let speech = Arc::new(testing::speech_to_text::ScriptedSpeechToText { on_device: true, ..Default::default() });
    let defaults = Arc::new(MemoryDefaults::default());
    if !hotkeys.taken.is_empty() {
        perry_engine::preferences::SETTINGS_TAB.set(defaults.as_ref(), "voice".into());
    }
    perry_engine::preferences::ONBOARDING_COMPLETED.set(defaults.as_ref(), onboarded);
    let workspace = Arc::new(MemoryWorkspace { process_id: PERRY_PID, ..MemoryWorkspace::default() });
    let secrets = Arc::new(MemorySecretStore::default());
    let login_item = Arc::new(testing::login_item::MemoryLoginItem::default());
    let platform = Platform {
        defaults: defaults.clone(),
        workspace: workspace.clone(),
        permissions: Arc::new(FixedPermissionProbe {
            accessibility: true,
            screen_recording: PermissionStatus::Granted,
            input_monitoring: true,
            microphone: PermissionStatus::Granted,
            microphone_request_result: true,
            platform: PlatformPermissions::default(),
        }),
        urls: Arc::new(RecordingUrlOpener::default()),
        focus: Arc::new(FixedFocusMode(AtomicBool::new(false))),
        secrets: secrets.clone(),
        clipboard: Arc::new(MemoryClipboard::default()),
        accessibility: Arc::new(MemoryAccessibility::default()),
        pdf: Arc::new(FixedPdfText::default()),
        notifier: Arc::new(RecordingNotifier::default()),
        workers: {
            let worker = FakeScreenWorker::default();
            worker.windows.lock().unwrap().push(foreground_support::routine_window());
            Arc::new(FakeScreenWorkers::new(Arc::new(worker)))
        },
        input: Arc::new(perry_platform::testing::input::ScriptedInputMonitor::default()),
        voice: VoicePlatform {
            audio_input: Arc::new(testing::audio_input::ScriptedAudioInput::default()),
            speech_to_text: speech.clone(),
            languages: Arc::new(testing::language::TableLanguageDetector::default()),
            audio_output: Arc::new(testing::audio_output::RecordingAudioOutput::default()),
            system_speech: Arc::new(testing::text_to_speech::RecordingTextToSpeech::default()),
            text_insertion: Arc::new(testing::text_insertion::RecordingTextInsertion::default()),
            window_capture: Arc::new(testing::window_capture::FixedWindowCapture::default()),
            auth: Arc::new(testing::auth_session::ScriptedAuthSession::default()),
            local_socket: Arc::new(testing::local_socket::MemoryLocalSocket::default()),
        },
        calendar: Arc::new(testing::calendar::FixedCalendar::new(
            perry_platform::calendar::CalendarAccess::Unavailable,
            false,
            None,
        )),
        displays: Arc::new(testing::displays::FixedDisplays::new(vec![display()])),
        session_monitor: Arc::new(testing::session_monitor::ScriptedSessionMonitor::default()),
        hotkeys: hotkeys.clone(),
        system_hotkeys: Arc::new(testing::FixedSystemHotkeys(Vec::new())),
        machine: Arc::new(testing::machine_probe::FixedMachineProbe::default()),
        updater: None,
        login_item: login_item.clone(),
    };
    let config = EngineConfig {
        support_directory: Some(root.path().join("support")),
        home_directory: root.path().join("home"),
        temporary_directory: root.path().join("tmp"),
        caches_directory: Some(root.path().join("caches")),
        defaults_path: None,
        version: "1.0".into(),
        build: "7".into(),
        platform_detail: "Test OS 1.0".into(),
        resources_directory: None,
        has_updater: false,
        overrides,
    };
    let shell = Rc::new(RecordingShell::default());
    let engine = Engine::new(platform, shell.clone(), config);
    Built { engine, shell, root, hotkeys, speech, workspace, secrets, login_item, defaults }
}

async fn until(mut condition: impl FnMut() -> bool) -> bool {
    for _ in 0..500 {
        if condition() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

async fn settle() {
    for _ in 0..5 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "current_thread")]
async fn test_the_engine_builds_from_doubles_starts_a_fixture_session_and_publishes_it() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell, root: _root, .. } = build();
            let publisher = engine.start();

            engine.load_fixture(StateFixture::Running);
            settle().await;

            let menu = shell.calls().into_iter().find_map(|call| match call {
                ShellCall::SetTrayMenu(menu) => Some(menu),
                _ => None,
            });
            let titles: Vec<String> = menu
                .expect("the tray menu was never set")
                .items
                .into_iter()
                .filter_map(|item| match item {
                    MenuItem::Action { title, .. } => Some(title),
                    MenuItem::Separator => None,
                })
                .collect();
            assert_eq!(titles.first().map(String::as_str), Some("Talk to Perry"));
            assert_eq!(titles.last().map(String::as_str), Some("Quit Perry"));

            let published = shell.published();
            let session = published.iter().rev().find_map(|update| match &update.value {
                SliceValue::Session(slice) => Some(slice.clone()),
                _ => None,
            });
            let session = session.expect("the session slice was never published");
            assert_ne!(session.state, SessionSlice::default().state, "the fixture session did not reach the shell");
            assert!(published.iter().any(|update| matches!(update.value, SliceValue::Activity(_))));
            assert_eq!(engine.store().read(|state| state.session.state.clone()), session.state);
            publisher.abort();
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_complete_erasure_deletes_perry_folders_and_says_so() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell: _shell, root, .. } = build();
            let support = root.path().join("support");
            let demo = root.path().join("home").join("PerryDemo");
            let keep = root.path().join("home").join("Documents");
            for directory in [&support.join("Transcripts"), &demo, &keep] {
                std::fs::create_dir_all(directory).unwrap();
            }
            std::fs::write(support.join("tasks.json"), "[]").unwrap();
            std::fs::write(keep.join("notes.txt"), "mine").unwrap();
            let _publisher = engine.start();

            engine.maintenance().debug_set_fixture(true, None);
            engine.maintenance().request_complete_erasure();
            settle().await;
            assert!(until(|| engine.maintenance().is_idle()).await, "erasure never finished");

            assert!(!support.exists(), "the support folder survived");
            assert!(!demo.exists(), "PerryDemo survived");
            assert!(keep.join("notes.txt").exists(), "erasure touched a file Perry does not own");
            assert_eq!(engine.store().read(|state| state.session.status_line.clone()), "Perry data was erased.");
            assert!(engine.maintenance().is_idle());
        })
        .await;
}

mod flow {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use futures::FutureExt;
    use perry_brain::error::BrainError;
    use perry_brain::json_value::JsonValue;
    use perry_brain::model_types::{
        EventStream, ModelCapabilities, ModelEvent, ModelProvider, ModelRequest, ModelStopReason, ProviderId, ToolCall,
        ToolSpec,
    };
    use perry_brain::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};
    use perry_contract::card::{NotchAnswer, NotchCard};
    use perry_contract::event::ShellEvent;
    use perry_contract::state::home::ComposerMode;
    use perry_contract::state::session::{ExecutionPhase, ReportOutcome, SessionView};
    use perry_core::TrustTier;

    use super::*;
    use crate::foreground_support::{Gate, fixture_context};

    pub struct ScriptedModel {
        pub calls: AtomicUsize,
        pub gate: Arc<Gate>,
    }

    #[async_trait::async_trait]
    impl ModelProvider for ScriptedModel {
        fn id(&self) -> ProviderId {
            ProviderId::new("fixture.scripted")
        }
        fn display_name(&self) -> String {
            "Scripted".into()
        }
        fn capabilities(&self) -> ModelCapabilities {
            ModelCapabilities::STREAMING | ModelCapabilities::TOOLS
        }
        fn stream(&self, _request: ModelRequest) -> EventStream {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            let (sender, receiver) = futures::channel::mpsc::unbounded();
            let gate = self.gate.clone();
            tokio::spawn(async move {
                if call == 0 {
                    let tool =
                        ToolCall::new("archive-1", "files.archive", JsonValue::object(Vec::<(&str, JsonValue)>::new()));
                    let _ = sender.unbounded_send(Ok(ModelEvent::ToolCall(tool)));
                    let _ = sender.unbounded_send(Ok(ModelEvent::Done(ModelStopReason::ToolUse)));
                    return;
                }
                gate.pause().await;
                let _ = sender.unbounded_send(Ok(ModelEvent::TextDelta("Archived the draft.".into())));
                let _ = sender.unbounded_send(Ok(ModelEvent::Done(ModelStopReason::EndTurn)));
            });
            Box::pin(receiver)
        }
        async fn warm(&self) {}
    }

    pub struct ArchiveTool {
        pub spec: ToolSpec,
        pub ran: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl ToolExecutor for ArchiveTool {
        fn spec(&self) -> &ToolSpec {
            &self.spec
        }
        async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
            self.ran.fetch_add(1, Ordering::SeqCst);
            Ok(ToolResult::text(call.id, "Archived.", false))
        }
    }

    fn session(engine: &Engine) -> SessionView {
        engine.store().read(|state| state.session.state.clone())
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_a_typed_task_asks_for_approval_runs_pauses_stops_and_reports_to_the_shell() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let gate = Arc::new(Gate::default());
                let model = Arc::new(ScriptedModel { calls: AtomicUsize::new(0), gate: gate.clone() });
                let tool = Arc::new(ArchiveTool {
                    spec: ToolSpec::new("files.archive", "Archives a file.", JsonValue::empty_object()).tier(TrustTier::Orange),
                    ran: AtomicUsize::new(0),
                });
                let overrides = LaunchOverrides {
                    model_provider: Some(model.clone()),
                    tools: Some(vec![tool.clone() as Arc<dyn ToolExecutor>]),
                    screen_context_loader: Some(Rc::new(|_, _| async { fixture_context() }.boxed_local())),
                    ..LaunchOverrides::default()
                };
                let Built { engine, shell, root: _root, .. } = build_with(overrides);
                let publisher = engine.start();

                assert!(engine.handle(ShellEvent::ComposerMode { mode: ComposerMode::Task }));
                assert!(engine.handle(ShellEvent::StartConversation { text: "archive the draft".into() }));

                let card = until(|| {
                    engine.store().read(|state| {
                        state.notch.entries.iter().any(|entry| matches!(entry.card, NotchCard::IntentCard { .. }))
                    })
                })
                .await;
                assert!(card, "no approval card: {:?}", session(&engine));
                assert_eq!(tool.ran.load(Ordering::SeqCst), 0, "the tool ran before it was approved");
                let entry = engine
                    .store()
                    .read(|state| state.notch.entries.iter().find(|entry| matches!(entry.card, NotchCard::IntentCard { .. })).map(|entry| entry.id))
                    .unwrap();
                assert!(engine.handle(ShellEvent::NotchAnswer { entry_id: entry, answer: NotchAnswer::Approve }));

                assert!(until(|| tool.ran.load(Ordering::SeqCst) == 1 && model.calls.load(Ordering::SeqCst) >= 2).await);

                assert!(engine.handle(ShellEvent::TaskPause));
                let paused = until(|| matches!(session(&engine), SessionView::Executing(view) if view.phase == ExecutionPhase::Paused)).await;
                assert!(paused, "{:?}", session(&engine));

                assert!(engine.handle(ShellEvent::TaskStop));
                gate.release();
                let reported = until(|| matches!(session(&engine), SessionView::Reporting { .. })).await;
                assert!(reported, "{:?}", session(&engine));
                let SessionView::Reporting { outcome, summary, .. } = session(&engine) else { unreachable!() };
                assert_eq!(outcome, ReportOutcome::Stopped, "{summary}");
                settle().await;
                let shell_saw_report = shell.published().iter().any(|update| {
                    matches!(&update.value, SliceValue::Session(slice) if matches!(slice.state, SessionView::Reporting { outcome: ReportOutcome::Stopped, .. }))
                });
                assert!(shell_saw_report, "the report never reached the shell");
                publisher.abort();
            })
            .await;
    }
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_task_that_cannot_capture_its_window_shows_the_failure_in_the_notch() {
    use futures::FutureExt;
    use perry_contract::card::NotchCard;
    use perry_contract::event::ShellEvent;
    use perry_contract::state::home::ComposerMode;

    tokio::task::LocalSet::new()
        .run_until(async {
            let overrides = LaunchOverrides {
                screen_context_loader: Some(Rc::new(|_, _| {
                    async {
                        let mut captured = foreground_support::fixture_context();
                        captured.context.screenshot_reference_id = Some("screen:failed:capture".into());
                        captured
                    }
                    .boxed_local()
                })),
                ..LaunchOverrides::default()
            };
            let Built { engine, root: _root, .. } = build_with(overrides);
            let publisher = engine.start();
            assert!(engine.handle(ShellEvent::ComposerMode { mode: ComposerMode::Task }));
            assert!(engine.handle(ShellEvent::StartConversation { text: "archive the draft".into() }));
            let notice = until(|| {
                engine.store().read(|state| {
                    state.notch.entries.iter().any(|entry| {
                        matches!(&entry.card, NotchCard::Dialog { title, message, .. }
                            if title == "I couldn’t capture that window, so I stopped before planning." && message.is_none())
                    })
                })
            })
            .await;
            assert!(notice, "{:?}", engine.store().read(|state| state.notch.entries.clone()));
            publisher.abort();
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_settings_show_the_permissions_read_now_and_refresh_on_request() {
    use perry_contract::event::ShellEvent;
    use perry_contract::wire::PermissionState;

    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, root: _root, .. } = build();
            let publisher = engine.start();
            let permissions = engine.store().read(|state| state.settings.permissions);
            let permissions = permissions.expect("settings carry no permissions after launch");
            assert!(permissions.accessibility && permissions.input_monitoring);
            assert_eq!(permissions.screen_recording, PermissionState::Granted);
            assert_eq!(permissions.microphone, PermissionState::Granted);
            assert!(!engine.store().read(|state| state.settings.wayland));
            engine.store().write(perry_contract::state::SliceId::Settings, |state| state.settings.permissions = None);
            assert!(engine.handle(ShellEvent::RefreshPermissions));
            assert!(engine.store().read(|state| state.settings.permissions).is_some());
            publisher.abort();
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_exporting_the_activity_log_hands_the_shell_a_json_file_to_save() {
    use perry_contract::event::ShellEvent;

    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell, root: _root, .. } = build();
            let publisher = engine.start();
            assert!(engine.handle(ShellEvent::ExportActivityLog));
            let saved = shell.calls().into_iter().find_map(|call| match call {
                ShellCall::SaveFile { name, contents } => Some((name, contents)),
                _ => None,
            });
            let (name, contents) = saved.expect("no save dialog for the activity log");
            assert_eq!(name, "perry-activity.json");
            assert!(serde_json::from_slice::<serde_json::Value>(&contents).unwrap().is_array());
            publisher.abort();
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_the_companion_knows_where_the_pointer_is() {
    use perry_contract::event::ShellEvent;
    use perry_platform::geometry::Point;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, root: _root, .. } = build();
            let _publisher = engine.start();
            assert!(!engine.store().read(|state| state.overlay.pointer_on_screen));
            engine.handle(ShellEvent::PointerMoved { screen: None, point: Point::new(400.0, 600.0) });
            let placed = until(|| {
                engine.store().read(|state| {
                    state.overlay.pointer_on_screen && state.overlay.pointer_position == Point::new(400.0, 600.0)
                })
            })
            .await;
            assert!(placed, "the overlay never learned where the pointer is");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_recording_with_the_conversation_closed_keeps_the_pill_on_screen_and_the_pill_reopens_it() {
    use perry_contract::card::NotchCard;
    use perry_contract::event::ShellEvent;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell, root: _root, .. } = build();
            let publisher = engine.start();
            assert!(engine.handle(ShellEvent::RoutineToggleRecording));
            let recording = until(|| {
                engine.store().read(|state| {
                    state.notch.open
                        && state.notch.entries.iter().any(|entry| matches!(entry.card, NotchCard::RoutineReview))
                })
            })
            .await;
            assert!(recording, "the recording card never opened the notch");
            let before = shell.calls().len();
            assert!(engine.handle(ShellEvent::Dismiss));
            settle().await;
            let (open, pill) = engine.store().read(|state| (state.notch.open, state.notch.status_pill.clone()));
            assert!(!open);
            assert!(pill.is_some_and(|pill| pill.is_recording), "no recording pill once the conversation closed");
            let after = shell.calls()[before..].to_vec();
            let hidden = after.iter().position(|call| *call == ShellCall::HideNotch);
            let pill_window = after
                .iter()
                .rposition(|call| *call == ShellCall::ShowNotch { screen: None, activate: false, peek: false });
            assert!(
                matches!((hidden, pill_window), (Some(hidden), Some(shown)) if shown > hidden),
                "the notch window stayed hidden, so the pill could not draw: {after:?}"
            );
            assert!(engine.handle(ShellEvent::OpenConversation));
            settle().await;
            let (open, pill, entries) = engine
                .store()
                .read(|state| (state.notch.open, state.notch.status_pill.clone(), state.notch.entries.len()));
            assert!(open && pill.is_none() && entries == 1, "the pill did not reopen the recording card");
            publisher.abort();
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_tap_to_talk_opens_the_listening_view_and_closes_the_notch_it_opened() {
    use perry_contract::card::NotchCard;
    use perry_contract::event::ShellEvent;
    use perry_contract::state::talk::ClickState;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, root: _root, .. } = build();
            let publisher = engine.start();
            assert!(!engine.store().read(|state| state.notch.open));
            assert!(engine.handle(ShellEvent::ClickStart { for_reply: false }));
            let listening = until(|| {
                engine.store().read(|state| {
                    state.talk.click_state == ClickState::Listening
                        && state.notch.open
                        && state.notch.entries.iter().any(|entry| entry.card == NotchCard::Voice)
                })
            })
            .await;
            assert!(
                listening,
                "no listening view: {:?}",
                engine.store().read(|state| (state.talk.click_state, state.notch.open, state.notch.entries.clone()))
            );
            assert!(engine.handle(ShellEvent::ClickCancel));
            let closed = until(|| {
                engine.store().read(|state| {
                    state.talk.click_state == ClickState::Idle && !state.notch.open && state.notch.entries.is_empty()
                })
            })
            .await;
            assert!(closed, "the notch the voice opened stayed open");
            publisher.abort();
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_dictate_anywhere_listens_for_this_systems_shortcut() {
    use perry_engine::shortcuts::gesture::{Gesture, KeyboardSystem};
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, hotkeys, root: _root, .. } = build();
            let _publisher = engine.start();
            let listening = engine.interaction().unwrap().voice.push_to_talk().gesture();
            let system = KeyboardSystem::current();
            assert!(system.detects(listening), "{system:?} cannot detect {}", listening.raw_value());
            if system != KeyboardSystem::Mac {
                assert_ne!(listening, Gesture::DEFAULT_DICTATE, "dictation still waits for the Mac's fn key");
            }
            let grabbed =
                hotkeys.registered.lock().unwrap().contains_key(perry_engine::shortcuts::hotkey::DICTATE_CHORD_ID);
            assert_eq!(
                grabbed,
                matches!(system, KeyboardSystem::X11 | KeyboardSystem::Windows),
                "the dictation chord must be grabbed on X11 and Windows only"
            );
        })
        .await;
}

fn notch_shows(shell: &RecordingShell, peek: bool) -> bool {
    shell.calls().iter().any(|call| matches!(call, ShellCall::ShowNotch { peek: shown, .. } if *shown == peek))
}

fn hides(shell: &RecordingShell) -> usize {
    shell.calls().iter().filter(|call| matches!(call, ShellCall::HideNotch)).count()
}

#[tokio::test(flavor = "current_thread")]
async fn test_hovering_the_notch_peeks_and_moving_away_ends_the_peek() {
    use perry_contract::event::ShellEvent;
    use perry_platform::geometry::Point;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell, root: _root, .. } = build();
            let _publisher = engine.start();

            engine.handle(ShellEvent::PointerMoved { screen: None, point: Point::new(960.0, 4.0) });
            assert!(until(|| notch_shows(&shell, true)).await, "resting over the notch never peeked");
            assert!(engine.store().read(|state| state.notch.peeking && state.notch.content_shown));
            assert!(!engine.store().read(|state| state.notch.resting_eyes), "the resting eyes stayed while peeking");

            let before = hides(&shell);
            engine.handle(ShellEvent::PointerMoved { screen: None, point: Point::new(400.0, 600.0) });
            assert!(until(|| hides(&shell) > before).await, "moving away never ended the peek");
            assert!(!engine.store().read(|state| state.notch.content_shown));
            assert!(engine.store().read(|state| state.notch.resting_eyes), "the resting eyes did not come back");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_the_wake_hotkey_wakes_shows_the_overlay_and_dismiss_clears_it() {
    use perry_contract::event::ShellEvent;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell, root: _root, hotkeys, .. } = build();
            let _publisher = engine.start();
            assert!(
                hotkeys.registered.lock().unwrap().contains_key("perry.wake"),
                "the wake hotkey was not registered"
            );

            hotkeys.press("perry.wake");
            assert!(
                until(|| engine.store().read(|state| state.overlay.overlay_visible)).await,
                "waking never showed the overlay"
            );
            assert!(notch_shows(&shell, false), "waking never opened the notch");
            assert_ne!(engine.store().read(|state| state.session.state.clone()), SessionSlice::default().state);

            engine.handle(ShellEvent::Dismiss);
            assert!(
                until(|| !engine.store().read(|state| state.overlay.overlay_visible)).await,
                "dismiss left the overlay up"
            );
            assert!(!engine.store().read(|state| state.notch.content_shown), "dismiss left the notch open");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_escape_collapses_an_open_notch_and_a_peek_row_opens_its_page() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::home::Selection;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell, root: _root, .. } = build();
            let _publisher = engine.start();

            engine.handle(ShellEvent::Wake);
            assert!(until(|| engine.store().read(|state| state.notch.content_shown)).await);
            let before = hides(&shell);
            engine.handle(ShellEvent::Escape);
            assert!(until(|| hides(&shell) > before).await, "Escape did not collapse the open notch");

            engine.handle(ShellEvent::PeekApps);
            assert_eq!(engine.store().read(|state| state.settings.preferences.settings_tab.clone()), "general");
            assert_eq!(engine.store().read(|state| state.home.sidebar_selection.clone()), Some(Selection::Settings));
            engine.handle(ShellEvent::OpenSettings { page: Some("voice".into()) });
            assert_eq!(engine.store().read(|state| state.settings.preferences.settings_tab.clone()), "voice");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_updates_without_a_feed_say_so_and_kokoro_reports_it_is_missing() {
    use perry_contract::event::ShellEvent;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell: _shell, root, .. } = build();
            let _publisher = engine.start();

            assert!(engine.handle(ShellEvent::CheckForUpdates));
            assert_eq!(
                engine.store().read(|state| state.session.status_line.clone()),
                perry_engine::maintenance::update_notice::NO_FEED
            );
            assert!(engine.handle(ShellEvent::InstallKokoro));
            assert!(until(|| engine.store().read(|state| !state.brain.kokoro.downloading)).await);
            assert_eq!(
                engine.store().read(|state| state.brain.kokoro.failure.clone()).as_deref(),
                Some("The local voice helper is missing from this build.")
            );
            assert!(root.path().join("Perry/Voices/Kokoro").is_dir());
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_erase_memory_forgets_the_profile_and_keeps_settings_and_a_failed_import_says_so() {
    use perry_contract::event::ShellEvent;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell: _shell, root, .. } = build();
            let _publisher = engine.start();
            let profile = root.path().join("support/memory/PROFILE.md");
            let memory = |engine: &Engine| engine.store().read(|state| state.settings.memory.clone());

            assert!(engine.handle(ShellEvent::OpenSettings { page: Some("you".into()) }));
            assert!(engine.handle(ShellEvent::SetMemoryEnabled { enabled: true }));
            assert!(engine.handle(ShellEvent::SetMemoryCategory { category: "preference".into(), enabled: false }));
            assert!(engine.handle(ShellEvent::SetProfileField { field: "Name".into(), value: "Ada".into() }));
            settle().await;
            let page = memory(&engine);
            assert!(page.enabled);
            assert_eq!(page.categories.len(), 4);
            assert!(!page.categories.iter().find(|row| row.category == "preference").unwrap().enabled);
            assert_eq!(page.profile[0].value, "Ada");
            assert!(profile.exists());
            let tab = engine.store().read(|state| state.settings.preferences.settings_tab.clone());

            assert!(engine.handle(ShellEvent::EraseMemory));

            let page = memory(&engine);
            assert!(page.error.is_none());
            assert!(page.profile.iter().all(|row| row.value.is_empty()));
            assert!(page.records.is_empty());
            assert!(!profile.exists());
            assert!(root.path().join("support").exists());
            assert_eq!(engine.store().read(|state| state.settings.preferences.settings_tab.clone()), tab);

            assert!(engine.handle(ShellEvent::ImportMemoryNotes { text: "I work on Perry.".into() }));
            assert!(until(|| !memory(&engine).importing).await);
            assert!(memory(&engine).error.unwrap().starts_with("I couldn’t read those notes."));
            assert!(engine.handle(ShellEvent::DismissMemoryError));
            assert!(memory(&engine).error.is_none());
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_the_files_page_lists_the_work_folder_newest_first_and_opens_only_listed_files() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::home::Selection;
    use std::time::UNIX_EPOCH;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell, root, .. } = build();
            let _publisher = engine.start();
            let work = root.path().join("support").join("workspace");
            let write = |name: &str, seconds: u64| {
                let path = work.join(name);
                std::fs::write(&path, name).unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
                    .unwrap();
                path
            };
            let older = write("older.txt", 1_000_000);
            let newer = write("newer.txt", 2_000_000);
            write(".hidden", 3_000_000);
            std::fs::create_dir_all(work.join("folder")).unwrap();

            assert!(engine.handle(ShellEvent::Select { selection: Some(Selection::Files) }));
            assert!(until(|| engine.store().read(|state| !state.home.file_piles.is_empty())).await);

            let piles = engine.store().read(|state| state.home.file_piles.clone());
            assert_eq!(piles.len(), 1);
            assert_eq!(piles[0].label, "Made by Perry");
            let names: Vec<_> = piles[0].files.iter().map(|file| file.name.as_str()).collect();
            assert_eq!(names, ["newer.txt", "older.txt"]);
            assert_eq!(engine.store().read(|state| state.home.sidebar_selection.clone()), Some(Selection::Files));

            assert!(engine.handle(ShellEvent::OpenFile { path: newer.to_string_lossy().into_owned() }));
            assert!(engine.handle(ShellEvent::RevealFile { path: older.to_string_lossy().into_owned() }));
            assert!(engine.handle(ShellEvent::OpenFile {
                path: root.path().join("support/secret.txt").to_string_lossy().into_owned()
            }));
            assert!(engine.handle(ShellEvent::OpenFilesFolder));

            let opened: Vec<_> = shell
                .commands()
                .into_iter()
                .filter(|call| matches!(call, ShellCall::OpenPath(_) | ShellCall::RevealPath(_)))
                .collect();
            assert_eq!(opened, [ShellCall::OpenPath(newer), ShellCall::RevealPath(older), ShellCall::OpenPath(work)]);
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_dictation_reaches_the_speech_engine_in_a_language_it_supports() {
    use perry_contract::event::ShellEvent;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell: _shell, root: _root, speech, .. } = build();
            let _publisher = engine.start();

            assert!(engine.handle(ShellEvent::DictateBegin { steering: false }));

            assert!(until(|| !speech.languages.lock().unwrap().is_empty()).await);
            assert_eq!(speech.languages.lock().unwrap()[0].as_deref(), Some("en-US"));
            engine.handle(ShellEvent::DictateCancel);
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_first_launch_shows_onboarding_in_the_notch() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell, root: _root, .. } = build_first_launch();
            let _publisher = engine.start();

            assert!(until(|| engine.store().read(|state| state.home.onboarding_active)).await);
            assert!(until(|| shell.commands().iter().any(|call| matches!(call, ShellCall::ShowNotch { .. }))).await);
            assert_eq!(engine.store().read(|state| state.home.sidebar_selection.clone()), None);
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_opening_the_panel_hides_the_resting_eyes_and_closing_it_brings_them_back() {
    use perry_contract::event::ShellEvent;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell, root: _root, .. } = build();
            let _publisher = engine.start();
            assert!(until(|| engine.store().read(|state| state.notch.resting_eyes)).await, "no resting eyes at launch");

            engine.handle(ShellEvent::Wake);
            assert!(until(|| engine.store().read(|state| state.notch.content_shown)).await);
            assert!(
                !engine.store().read(|state| state.notch.resting_eyes),
                "the resting eyes stayed over the open panel"
            );

            let before = hides(&shell);
            engine.handle(ShellEvent::Escape);
            assert!(until(|| hides(&shell) > before).await);
            assert!(engine.store().read(|state| state.notch.resting_eyes), "the resting eyes did not come back");
        })
        .await;
}

fn app(name: &str, process_id: u32) -> perry_platform::workspace::AppRef {
    perry_platform::workspace::AppRef { id: format!("lab.{name}"), name: name.into(), process_id }
}

async fn open_then_close(user_moves_to: Option<perry_platform::workspace::AppRef>) -> Vec<ShellCall> {
    use perry_contract::event::ShellEvent;
    let Built { engine, shell, root: _root, workspace, .. } = build();
    let _publisher = engine.start();
    let editor = app("Editor", 100);
    *workspace.front.lock().unwrap() = Some(editor.clone());
    engine.handle(ShellEvent::OpenConversation);
    assert!(
        until(|| shell.calls().iter().any(|call| matches!(call, ShellCall::ShowNotch { activate: true, .. }))).await
    );
    *workspace.front.lock().unwrap() = Some(user_moves_to.unwrap_or_else(|| app("Perry", PERRY_PID)));
    let before = hides(&shell);
    engine.handle(ShellEvent::Dismiss);
    assert!(until(|| hides(&shell) > before).await);
    shell.calls()
}

#[tokio::test(flavor = "current_thread")]
async fn test_closing_the_panel_gives_focus_back_to_the_app_that_was_in_front() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let calls = open_then_close(None).await;
            assert!(calls.contains(&ShellCall::Reactivate(app("Editor", 100))), "{calls:?}");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_closing_the_panel_leaves_focus_with_an_app_the_user_moved_to() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let calls = open_then_close(Some(app("Browser", 200))).await;
            assert!(!calls.iter().any(|call| matches!(call, ShellCall::Reactivate(_))), "{calls:?}");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_the_wake_word_toggle_starts_and_stops_the_listener() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::settings::PreferenceKey;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, root: _root, .. } = build();
            let _publisher = engine.start();
            let listening = || {
                engine
                    .store()
                    .read(|state| state.notch.status_pill.as_ref().is_some_and(|pill| pill.listening_for_wake))
            };
            assert!(!listening());

            engine.handle(ShellEvent::SetPreference {
                key: PreferenceKey::WakeWordEnabled,
                value: serde_json::json!(true),
            });
            assert!(
                until(listening).await,
                "turning the wake word on starts listening, as Swift's updateWakeWordEnabled does"
            );

            engine.handle(ShellEvent::SetPreference {
                key: PreferenceKey::WakeWordEnabled,
                value: serde_json::json!(false),
            });
            assert!(until(|| !listening()).await);
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_the_open_at_login_toggle_registers_and_removes_the_login_item() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::settings::PreferenceKey;
    use perry_platform::login_item::LoginItem;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, root: _root, login_item, .. } = build();
            let _publisher = engine.start();
            let shown = || engine.store().read(|state| state.settings.preferences.open_at_login);

            engine.handle(ShellEvent::OpenSettings { page: Some("general".into()) });
            assert!(until(|| !shown()).await, "General shows the login item as it is, not the onboarding choice");

            engine
                .handle(ShellEvent::SetPreference { key: PreferenceKey::OpenAtLogin, value: serde_json::json!(true) });
            assert!(until(|| login_item.enabled() && shown()).await);

            engine
                .handle(ShellEvent::SetPreference { key: PreferenceKey::OpenAtLogin, value: serde_json::json!(false) });
            assert!(until(|| !login_item.enabled() && !shown()).await);
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_an_api_key_the_store_refuses_names_the_store_on_the_profile_form() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::brain::ModelProfileRow;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, root: _root, secrets, .. } = build();
            let _publisher = engine.start();
            let brain = || engine.store().read(|state| state.brain.clone());
            let status = || engine.store().read(|state| state.session.status_line.clone());
            let row = ModelProfileRow {
                id: "lab".into(),
                preset_id: "custom".into(),
                base_url: "http://127.0.0.1:8765".into(),
                model: "stub".into(),
                fast_model: None,
                key_account: "lab".into(),
                has_key: false,
            };
            let store = if cfg!(windows) { "Windows Credential Manager" } else { "your keyring" };
            let before = status();

            secrets.fail_with(Some(perry_platform::SecretStoreError::USER_CANCELED));
            engine.handle(ShellEvent::AddProfile { profile: row.clone(), key: "sk-lab".into() });
            assert!(until(|| brain().profile_error.is_some()).await);
            let message = brain().profile_error.unwrap();
            assert!(message.starts_with(&format!("I couldn’t save the API key to {store}.")), "{message}");
            assert!(!message.contains("-128") && !message.contains("status"), "{message}");
            assert!(brain().profiles.is_empty());
            assert_eq!(status(), before, "the form shows the failure, not the status line");

            secrets.fail_with(Some(perry_platform::SecretStoreError::NOT_AVAILABLE));
            engine.handle(ShellEvent::AddProfile { profile: row.clone(), key: "sk-lab".into() });
            assert!(until(|| brain().profile_error.as_deref() != Some(message.as_str())).await);
            let unavailable = brain().profile_error.unwrap();
            assert!(!unavailable.contains("-25291"), "{unavailable}");

            secrets.fail_with(None);
            engine.handle(ShellEvent::AddProfile { profile: row.clone(), key: "sk-lab".into() });
            assert!(until(|| !brain().profiles.is_empty()).await);
            assert_eq!(brain().profile_error, None);

            secrets.fail_with(Some(perry_platform::SecretStoreError::INTERACTION_NOT_ALLOWED));
            engine.handle(ShellEvent::RemoveProfile { id: "lab".into() });
            assert!(until(|| brain().profile_error.is_some()).await);
            let removal = brain().profile_error.unwrap();
            assert!(removal.starts_with(&format!("I couldn’t remove the API key from {store}.")), "{removal}");
            assert_eq!(brain().profiles.len(), 1, "a key that stayed keeps its profile");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_replacements_and_pronunciations_are_listed_added_and_removed_from_settings() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::settings::{PronunciationRow, ReplacementRow};
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, root: _root, .. } = build();
            let _publisher = engine.start();
            let settings = || engine.store().read(|state| state.settings.clone());

            engine.handle(ShellEvent::AddReplacement {
                spoken: " perry dot dev ".into(),
                replacement: "perry.dev".into(),
            });
            engine.handle(ShellEvent::AddReplacement { spoken: "  ".into(), replacement: "ignored".into() });
            engine.handle(ShellEvent::AddPronunciation { written: "Siobhan".into(), spoken: "Shi-vawn".into() });
            assert!(until(|| !settings().pronunciations.is_empty()).await);
            assert_eq!(
                settings().replacements,
                [ReplacementRow { spoken: "perry dot dev".into(), replacement: "perry.dev".into() }]
            );
            assert_eq!(
                settings().pronunciations,
                [PronunciationRow { written: "Siobhan".into(), spoken: "Shi-vawn".into() }]
            );

            engine.handle(ShellEvent::RemoveReplacement { spoken: "perry dot dev".into() });
            engine.handle(ShellEvent::RemovePronunciation { written: "siobhan".into() });
            assert!(until(|| settings().pronunciations.is_empty()).await);
            assert!(settings().replacements.is_empty());
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_check_again_looks_for_the_coding_agents() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::brain::{ModelChoice, SetupState};
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, root: _root, .. } = build();
            let _publisher = engine.start();
            let acp = || {
                engine.store().read(|state| {
                    state
                        .brain
                        .setup_states
                        .iter()
                        .find(|row| row.choice == ModelChoice::Acp)
                        .map(|row| row.state.clone())
                })
            };
            assert_eq!(acp(), Some(SetupState::Unchecked));

            engine.handle(ShellEvent::RefreshSetupStates);
            assert!(until(|| acp() == Some(SetupState::NotInstalled)).await, "{:?}", acp());
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_check_again_reads_the_screen_control_status() {
    use futures::FutureExt;
    use perry_contract::event::ShellEvent;
    use perry_drivers::models::screen::ScreenDriverHealth;
    tokio::task::LocalSet::new()
        .run_until(async {
            let overrides = LaunchOverrides {
                screen_health: Some(std::rc::Rc::new(|| {
                    async { ScreenDriverHealth { ready: false, summary: "Screen control needs cua-driver.".into() } }
                        .boxed_local()
                })),
                ..LaunchOverrides::default()
            };
            let Built { engine, root: _root, .. } = build_with(overrides);
            let _publisher = engine.start();
            let status = || engine.store().read(|state| state.settings.screen_status.clone());
            assert_eq!(status(), None);

            engine.handle(ShellEvent::RefreshSetupStates);
            assert!(until(|| status().is_some()).await);
            assert_eq!(status().as_deref(), Some("Screen control needs cua-driver."));
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_connecting_the_calendar_reports_a_system_without_one() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::settings::CalendarAccessState;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, root: _root, .. } = build();
            let _publisher = engine.start();

            engine.handle(ShellEvent::ConnectCalendar);
            assert!(until(|| !engine.store().read(|state| state.settings.calendar.asking)).await);
            let row = engine.store().read(|state| state.settings.calendar.clone());
            assert_eq!(row.access, CalendarAccessState::Unavailable);
            assert_eq!(row.failure, None);
        })
        .await;
}

#[test]
fn test_a_measured_onboarding_height_sizes_the_notch_only_while_onboarding_runs() {
    use perry_engine::notch::expansion::NotchExpansion;
    use perry_engine::notch::panel;
    use perry_overlay::notch_layout::Mode;
    let expansion = NotchExpansion { onboarding_height: Some(296.0), ..NotchExpansion::default() };
    let during = panel::layout(&display(), None, true, &expansion, true);
    let after = panel::layout(&display(), None, true, &expansion, false);
    assert!(matches!(during.mode, Mode::Onboarding { .. }));
    assert!(!matches!(after.mode, Mode::Onboarding { .. }), "the workspace kept the onboarding size: {:?}", after.mode);
}

#[tokio::test(flavor = "current_thread")]
async fn test_app_skills_list_toggle_and_their_folder_opens() {
    use perry_contract::event::ShellEvent;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, shell, root, .. } = build();
            let _publisher = engine.start();
            let folder = root.path().join("support/AppSkills");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("org.example.notes.md"), "Press Ctrl+N for a new note.").unwrap();
            let row = |engine: &Engine| {
                engine
                    .store()
                    .read(|state| state.settings.skills.iter().find(|row| row.id == "org.example.notes").cloned())
            };

            assert!(engine.handle(ShellEvent::RefreshSkills));
            assert!(
                until(|| row(&engine).is_some_and(|row| row.enabled && row.name == "notes")).await,
                "the user skill was not listed"
            );

            assert!(engine.handle(ShellEvent::SetSkillEnabled { id: "org.example.notes".into(), enabled: false }));
            assert!(
                until(|| row(&engine).is_some_and(|row| !row.enabled)).await,
                "the toggle did not reach the library"
            );

            std::fs::remove_dir_all(&folder).unwrap();
            assert!(engine.handle(ShellEvent::OpenSkillsFolder));
            assert!(folder.is_dir(), "the skills folder was not created");
            assert!(shell.commands().contains(&ShellCall::OpenPath(folder)));
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_saving_and_removing_a_cloud_voice_key_changes_the_saved_services() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::settings::VoiceService;
    use perry_core::keychain_store::KeychainStore;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, secrets, .. } = build();
            let _publisher = engine.start();
            let saved = |engine: &Engine| engine.store().read(|state| state.settings.voice_keys.clone());
            let status = |engine: &Engine| engine.store().read(|state| state.session.status_line.clone());
            let keychain = KeychainStore::new("dev.perry.keys", secrets.clone());

            engine.open_settings(perry_engine::settings::SettingsPage::Voice);
            assert_eq!(saved(&engine), Vec::<VoiceService>::new());

            keychain.save("sk-cartesia", "voice.cartesia").unwrap();
            keychain.save("sk-eleven", "voice.elevenLabs").unwrap();
            engine.open_settings(perry_engine::settings::SettingsPage::Voice);
            assert_eq!(saved(&engine), [VoiceService::ElevenLabs, VoiceService::Cartesia]);

            assert!(engine.handle(ShellEvent::VoiceKeyRemove { service: VoiceService::ElevenLabs }));
            assert_eq!(saved(&engine), [VoiceService::Cartesia]);
            assert_eq!(keychain.read_checked("voice.elevenLabs").unwrap(), None);
            assert_eq!(keychain.read_checked("voice.cartesia").unwrap().as_deref(), Some("sk-cartesia"));

            secrets.fail_with(Some(perry_platform::SecretStoreError::USER_CANCELED));
            assert!(engine.handle(ShellEvent::VoiceKeyRemove { service: VoiceService::Cartesia }));
            secrets.fail_with(None);
            assert!(status(&engine).starts_with("I couldn’t remove the Cartesia key from "), "{}", status(&engine));
            assert_eq!(keychain.read_checked("voice.cartesia").unwrap().as_deref(), Some("sk-cartesia"));
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_the_realtime_key_is_saved_under_the_providers_account_and_marks_it_saved() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::settings::PreferenceKey;
    use perry_core::keychain_store::KeychainStore;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, secrets, .. } = build();
            let _publisher = engine.start();
            let keychain = KeychainStore::new("dev.perry.keys", secrets.clone());
            let marked = |engine: &Engine| engine.store().read(|state| state.settings.realtime_key_saved);
            let provider = |engine: &Engine| {
                engine.store().read(|state| state.settings.preferences.realtime_voice_provider.clone())
            };

            assert!(engine.handle(ShellEvent::RealtimeKeySave { key: "sk-nobody".into() }));
            assert_eq!(keychain.accounts().unwrap(), Vec::<String>::new());

            assert!(engine.handle(ShellEvent::SetPreference {
                key: PreferenceKey::RealtimeVoiceProvider,
                value: serde_json::json!("grok"),
            }));
            assert!(!marked(&engine));

            assert!(engine.handle(ShellEvent::RealtimeKeySave { key: "   ".into() }));
            assert_eq!(keychain.accounts().unwrap(), Vec::<String>::new());
            assert!(!marked(&engine));

            assert!(engine.handle(ShellEvent::RealtimeKeySave { key: "  xai-key \n".into() }));
            assert_eq!(keychain.read_checked("realtime.voice.grok").unwrap().as_deref(), Some("xai-key"));
            assert!(marked(&engine));
            assert_eq!(provider(&engine).as_deref(), Some("grok"));

            assert!(engine.handle(ShellEvent::SetPreference {
                key: PreferenceKey::RealtimeVoiceProvider,
                value: serde_json::json!("openAI"),
            }));
            assert!(!marked(&engine), "another provider has no key of its own");

            assert!(engine.handle(ShellEvent::SetPreference {
                key: PreferenceKey::RealtimeVoiceProvider,
                value: serde_json::json!("grok"),
            }));
            assert!(marked(&engine));
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_the_voice_list_follows_the_engine_and_marks_the_selected_voice() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::settings::{PreferenceKey, VoiceOption};
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, root, .. } = build();
            let _publisher = engine.start();
            let voices = |engine: &Engine| engine.store().read(|state| state.settings.voices.clone());
            let selected = |engine: &Engine| -> Vec<String> {
                voices(engine).into_iter().filter(|voice| voice.selected).map(|voice| voice.id).collect()
            };
            let choose = |engine: &Engine, engine_name: &str| {
                assert!(engine.handle(ShellEvent::SetPreference {
                    key: PreferenceKey::SpeechEngine,
                    value: serde_json::json!(engine_name),
                }));
            };

            choose(&engine, "kokoro");
            assert_eq!(voices(&engine), Vec::<VoiceOption>::new(), "the natural voice is not installed");

            let models = root.path().join("Perry/Voices/Kokoro");
            std::fs::create_dir_all(&models).unwrap();
            std::fs::write(models.join(".installed"), "").unwrap();
            choose(&engine, "kokoro");
            let listed = voices(&engine);
            assert_eq!(
                listed.iter().map(|voice| voice.id.as_str()).collect::<Vec<_>>(),
                ["af_heart", "af_bella", "am_michael", "bf_emma", "bm_george"]
            );
            assert_eq!(listed[0].name, "Heart");
            assert_eq!(listed[0].detail.as_deref(), Some("Warm, American"));
            assert_eq!(selected(&engine), ["af_heart"]);

            assert!(engine.handle(ShellEvent::VoiceSelect { id: "bm_george".into() }));
            assert_eq!(selected(&engine), ["bm_george"]);
            assert_eq!(engine.store().read(|state| state.settings.preferences.speech_engine.clone()), "kokoro");

            assert!(engine.handle(ShellEvent::VoiceSelect { id: "not-a-voice".into() }));
            assert_eq!(selected(&engine), ["bm_george"]);

            choose(&engine, "openAI");
            assert_eq!(voices(&engine), Vec::<VoiceOption>::new(), "a cloud service without a key lists nothing");
            choose(&engine, "system");
            assert_eq!(voices(&engine), Vec::<VoiceOption>::new(), "the test machine has no natural voice");
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_an_integration_test_that_needs_a_new_sign_in_marks_the_row_expired() {
    use perry_contract::event::ShellEvent;
    use perry_contract::state::connectors::IntegrationRow;
    tokio::task::LocalSet::new()
        .run_until(async {
            let Built { engine, .. } = build();
            let _publisher = engine.start();
            let row = |engine: &Engine| -> Option<IntegrationRow> {
                engine
                    .store()
                    .read(|state| state.connectors.integrations.iter().find(|row| row.id == "linear").cloned())
            };
            for _ in 0..200 {
                if row(&engine).is_some() {
                    break;
                }
                settle().await;
            }
            let listed = row(&engine).expect("the Linear row");
            assert!(!listed.sign_in_expired);
            assert!(!listed.quick_actions.is_empty());

            assert!(engine.handle(ShellEvent::IntegrationTest { service_id: "linear".into() }));
            for _ in 0..200 {
                if row(&engine).is_some_and(|row| row.sign_in_expired) {
                    break;
                }
                settle().await;
            }
            let tested = row(&engine).unwrap();
            assert!(tested.sign_in_expired);
            assert_eq!(tested.operation, None);
        })
        .await;
}

fn default_wake() -> (perry_platform::global_hotkeys::Chord, String) {
    use perry_engine::shortcuts::gesture::{Gesture, ModifierSet};
    use perry_platform::hotkeys;
    let gesture = perry_engine::preferences::wake_gesture(&MemoryDefaults::default());
    let Gesture::Chord(set, key_code) = gesture else { panic!("the default wake gesture is a chord") };
    let modifiers = [
        (ModifierSet::CONTROL, hotkeys::CONTROL),
        (ModifierSet::OPTION, hotkeys::OPTION),
        (ModifierSet::SHIFT, hotkeys::SHIFT),
        (ModifierSet::COMMAND, hotkeys::COMMAND),
    ]
    .into_iter()
    .filter(|(member, _)| set.contains(*member))
    .fold(0, |bits, (_, flag)| bits | flag as u64);
    (perry_platform::global_hotkeys::Chord { key_code, modifiers }, gesture.plain_keys())
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_taken_wake_shortcut_is_named_in_the_status_and_opens_general() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let (chord, keys) = default_wake();
            let Built { engine, root: _root, .. } = build_holding(LaunchOverrides::default(), true, vec![chord]);
            let _publisher = engine.start();

            let expected = if cfg!(target_os = "macos") {
                format!("I couldn’t set {keys}. Choose another shortcut in Settings > General.")
            } else {
                format!("Another app is using {keys}. Choose another shortcut in Settings > General.")
            };
            assert_eq!(engine.store().read(|state| state.session.status_line.clone()), expected);
            let notice = engine.store().read(|state| state.settings.shortcuts[3].notice.clone()).unwrap();
            assert!(notice.ends_with(" is taken by another app. Pick another."), "{notice}");
            assert!(
                until(|| engine.store().read(|state| state.settings.preferences.settings_tab == "general")).await,
                "Settings > General never opened"
            );
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_taken_wake_shortcut_at_first_launch_waits_for_onboarding_to_end() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let (chord, _keys) = default_wake();
            let Built { engine, root: _root, defaults, .. } =
                build_holding(LaunchOverrides::default(), false, vec![chord]);
            let _publisher = engine.start();

            tokio::time::sleep(Duration::from_millis(1_200)).await;
            assert_ne!(
                engine.store().read(|state| state.settings.preferences.settings_tab.clone()),
                "general",
                "Settings opened over onboarding"
            );

            perry_engine::preferences::ONBOARDING_COMPLETED.set(defaults.as_ref(), true);
            assert!(
                until(|| engine.store().read(|state| state.settings.preferences.settings_tab == "general")).await,
                "Settings > General never opened"
            );
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn test_a_wake_shortcut_replaced_during_onboarding_does_not_reopen_general() {
    use perry_contract::event::ShellEvent;
    tokio::task::LocalSet::new()
        .run_until(async {
            let (chord, _keys) = default_wake();
            let Built { engine, root: _root, defaults, hotkeys, .. } =
                build_holding(LaunchOverrides::default(), false, vec![chord]);
            let _publisher = engine.start();

            engine
                .handle(ShellEvent::UpdateGesture { role: "wake".into(), gesture: "chord:control+command:31".into() });
            assert!(hotkeys.registered.lock().unwrap().contains_key(perry_engine::shortcuts::hotkey::WAKE_HOTKEY_ID));
            perry_engine::preferences::ONBOARDING_COMPLETED.set(defaults.as_ref(), true);
            tokio::time::sleep(Duration::from_millis(2_200)).await;

            assert_ne!(engine.store().read(|state| state.settings.preferences.settings_tab.clone()), "general");
        })
        .await;
}
