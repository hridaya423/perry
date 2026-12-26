//! The feature controllers of `AppSubsystems` that sit on the task core: background tasks, the
//! guide, routines, onboarding and the permission guide.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use perry_contract::state::SliceId;
use perry_contract::state::onboarding::PermissionSnapshot;
use perry_contract::state::permission_guide::PermissionGuideSlice;
use perry_contract::ui::WindowKind;
use perry_contract::wire::PermissionState;
use perry_guide::guide_plan::GuidePlanner;
use perry_guide::learned_routine::RoutineStore;
use perry_guide::resumable_task_runner::ResumableTaskRunner;
use perry_guide::task_coordinator::TaskCoordinator;
use perry_platform::permissions::PermissionStatus;

use crate::app::core::Core;
use crate::app::subsystems::{EngineConfig, Platform};
use crate::background::context_store::BackgroundTaskContextStore;
use crate::background::controller::{BackgroundServices, BackgroundTaskController, Hooks as BackgroundHooks};
use crate::guide::coordinator::{GuideServices, GuideSessionCoordinator};
use crate::guide::ports::GuideOutput;
use crate::notch::presentation::NotchPresentation;
use crate::onboarding::coordinator::{OnboardingCoordinator, OnboardingServices};
use crate::onboarding::interview::{InterviewEffects, InterviewModel};
use crate::onboarding::listener::InterviewListener;
use crate::permissions::grant_monitor::{self, GrantMonitor, GrantStatus, PrivacyPane};
use crate::permissions::guide::{PermissionGuideCoordinator, PermissionGuideServices, Surface};
use crate::permissions::pane::settings_target;
use crate::permissions::settings_window::SettingsWindowTracker;
use crate::routines::library::{RoutineLibraryController, RoutineLibraryHooks, RoutineLibraryServices};
use crate::session::controller::SessionController;
use crate::shell::Shell;
use crate::store::Store;

pub struct Features {
    pub background: BackgroundTaskController,
    pub tasks: Arc<TaskCoordinator>,
    pub task_contexts: Rc<BackgroundTaskContextStore>,
    pub guide: GuideSessionCoordinator,
    pub routines: RoutineLibraryController,
    pub onboarding: OnboardingCoordinator,
    pub permission_guide: Rc<RefCell<Option<PermissionGuideCoordinator>>>,
    pub guide_permission: GuidePermission,
}

pub type GuidePermission = Rc<dyn Fn(PrivacyPane) -> futures::future::LocalBoxFuture<'static, GrantStatus>>;

pub struct FeatureParts<'a> {
    pub platform: &'a Platform,
    pub config: &'a EngineConfig,
    pub shell: Rc<dyn Shell>,
    pub store: Rc<Store>,
    pub session: Rc<RefCell<SessionController>>,
    pub notch: NotchPresentation,
    pub core: Rc<Core>,
    pub set_status: Rc<dyn Fn(&str)>,
    pub is_erasing: Rc<dyn Fn() -> bool>,
    pub background_finished: Rc<dyn Fn(&str)>,
    /// `statusCountsChanged(total, active, awaiting)`.
    pub status_counts_changed: Rc<dyn Fn(usize, usize, usize)>,
    pub request_onboarding: Rc<dyn Fn()>,
    pub set_recording: Rc<dyn Fn(bool)>,
    pub guide_output: GuideOutput,
    pub speak_and_wait: crate::onboarding::Say,
    pub start_conversation: crate::onboarding::StartConversation,
    pub show_panel: Rc<dyn Fn()>,
    /// `VoiceController.speak`, for the routine library.
    pub speak: Rc<dyn Fn(&str)>,
    pub collapse_notch: Rc<dyn Fn()>,
    pub set_home_onboarding: Rc<dyn Fn(bool)>,
}

type PrepareAsk = (
    uuid::Uuid,
    uuid::Uuid,
    Arc<dyn perry_brain::model_types::ModelProvider>,
    perry_brain::model_types::ModelRequest,
    tokio::sync::oneshot::Sender<Result<perry_brain::model_types::ModelRequest, perry_brain::error::BrainError>>,
);

/// `agentCoordinator.prepareGuideRequest`, which runs on the main actor, for the guide planner's
/// `Send` request hook.
fn guide_request_preparer(
    agent: crate::agent::coordinator::AgentCoordinator,
) -> impl Fn(uuid::Uuid, uuid::Uuid) -> crate::brain::controller::PrepareRequest {
    let (sender, mut asks) = tokio::sync::mpsc::unbounded_channel::<PrepareAsk>();
    tokio::task::spawn_local(async move {
        while let Some((thread, run, provider, request, reply)) = asks.recv().await {
            let agent = agent.clone();
            tokio::task::spawn_local(async move {
                let _ = reply.send(agent.prepare_guide_request(thread, run, provider, request).await);
            });
        }
    });
    move |thread, run| {
        let sender = sender.clone();
        Arc::new(move |provider, request| {
            let sender = sender.clone();
            async move {
                let (reply, answer) = tokio::sync::oneshot::channel();
                sender
                    .send((thread, run, provider, request, reply))
                    .map_err(|_| perry_brain::error::BrainError::Cancelled)?;
                answer.await.map_err(|_| perry_brain::error::BrainError::Cancelled)?
            }
            .boxed()
        })
    }
}

fn routine_completer(brain: crate::brain::controller::BrainController) -> crate::routines::library::ProviderComplete {
    use perry_guide::learned_routine::RoutineError;
    type Ask = (String, tokio::sync::oneshot::Sender<Result<String, String>>);
    let (sender, mut asks) = tokio::sync::mpsc::unbounded_channel::<Ask>();
    tokio::task::spawn_local(async move {
        while let Some((prompt, reply)) = asks.recv().await {
            let brain = brain.clone();
            tokio::task::spawn_local(async move {
                let _ = reply.send(brain.complete_text(&prompt).await.map_err(|error| error.to_string()));
            });
        }
    });
    let stopped = || RoutineError::Provider("Perry stopped before the model answered.".into());
    Arc::new(move |prompt| {
        let sender = sender.clone();
        async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            sender.send((prompt, reply)).map_err(|_| stopped())?;
            answer.await.map_err(|_| stopped())?.map_err(RoutineError::Provider)
        }
        .boxed()
    })
}

fn recognized_control_ring(
    overlay: Rc<crate::overlay_cell::SharedOverlay>,
) -> Rc<dyn Fn(perry_guide::ax_models::AXElementFrame)> {
    Rc::new(move |frame| {
        let rect =
            perry_platform::geometry::Rect::new(frame.x - 6.0, frame.y - 6.0, frame.width + 12.0, frame.height + 12.0);
        let ring = perry_overlay::state::GuidanceOverlay::ellipse(rect, Some("#F59E0B"), 3.0, 0.0, None, 1.2);
        let id = ring.id;
        overlay.borrow_mut().guidance_overlays.push(ring);
        let overlay = overlay.clone();
        tokio::task::spawn_local(async move {
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            overlay.borrow_mut().guidance_overlays.retain(|overlay| overlay.id != id);
        });
    })
}

pub(crate) fn snapshot(platform: &Platform) -> PermissionSnapshot {
    let state = |status: PermissionStatus| match status {
        PermissionStatus::Granted => PermissionState::Granted,
        PermissionStatus::Denied => PermissionState::Denied,
        PermissionStatus::NotDetermined => PermissionState::NotDetermined,
    };
    let probe = platform.permissions.as_ref();
    PermissionSnapshot {
        accessibility: probe.check_accessibility(),
        screen_recording: state(probe.check_screen_recording()),
        microphone: state(probe.check_microphone()),
        input_monitoring: probe.check_input_monitoring(),
    }
}

/// `PermissionGuideCoordinator.guide(_:)`: one guide at a time, drawn in the shell's permission
/// helper window; a newer guide closes the older one as not granted.
fn permission_guide(
    platform: &Platform,
    shell: Rc<dyn Shell>,
    store: Rc<Store>,
    active: Rc<RefCell<Option<PermissionGuideCoordinator>>>,
) -> GuidePermission {
    let permissions = platform.permissions.clone();
    let urls = platform.urls.clone();
    let (workspace, displays) = (platform.workspace.clone(), platform.displays.clone());
    Rc::new(move |pane| {
        if let Some(previous) = active.borrow_mut().take() {
            previous.finish(GrantStatus::NotGranted);
        }
        let open_urls = urls.clone();
        let probe = permissions.clone();
        let (workspace, displays) = (workspace.clone(), displays.clone());
        let show = shell.clone();
        let close = shell.clone();
        let relaunch = shell.clone();
        let published = store.clone();
        let guide = PermissionGuideCoordinator::new(
            pane,
            PermissionGuideServices {
                is_granted: Rc::new(move |pane| grant_monitor::granted(probe.as_ref(), pane)),
                open: Rc::new(move |pane| {
                    let _ = open_urls.open_settings(settings_target(pane));
                }),
                can_grant: true,
                tracker: SettingsWindowTracker::new(Rc::new(move || {
                    crate::permissions::settings_window::system_settings_window(&workspace.windows())
                })),
                monitor: Rc::new(GrantMonitor::new(grant_monitor::live_read(permissions.clone()))),
                visible_frame: Rc::new(move |near: Option<perry_platform::geometry::Rect>| {
                    let screens = displays.list();
                    near.and_then(|frame| {
                        displays.screen_at(perry_platform::geometry::Point::new(frame.mid_x(), frame.mid_y()))
                    })
                    .or_else(|| screens.into_iter().next())
                    .map_or_else(perry_platform::geometry::Rect::default, |display| display.visible_frame)
                }),
                relaunch: Rc::new(move || relaunch.relaunch()),
                surface: Surface {
                    show: Rc::new(move |_| show.open_window(WindowKind::PermissionHelper)),
                    close: Rc::new(move || close.close_window(WindowKind::PermissionHelper)),
                    ..Surface::default()
                },
                changed: Rc::new(move |slice: &PermissionGuideSlice| {
                    let slice = slice.clone();
                    published.write(SliceId::PermissionGuide, |app| app.permission_guide = slice);
                }),
                retry_after: Duration::from_secs(15),
                granted_hold: Duration::from_secs(1),
            },
        );
        *active.borrow_mut() = Some(guide.clone());
        let active = Rc::downgrade(&active);
        async move {
            let status = guide.present().await;
            if let Some(active) = Weak::upgrade(&active) {
                active.borrow_mut().take();
            }
            status
        }
        .boxed_local()
    })
}

pub fn build(parts: FeatureParts<'_>) -> Features {
    let FeatureParts {
        platform,
        config,
        shell,
        store,
        session,
        notch,
        core,
        set_status,
        is_erasing,
        background_finished,
        status_counts_changed,
        request_onboarding,
        set_recording,
        guide_output,
        speak_and_wait,
        start_conversation,
        show_panel,
        speak,
        collapse_notch,
        set_home_onboarding,
    } = parts;
    let routine_context = (guide_output.target_hint.clone(), guide_output.app_bundle_id.clone());
    let support = config.support_directory.clone();

    let task_coordinator = core.task_coordinator.clone();
    let task_contexts = Rc::new(BackgroundTaskContextStore::new(support.as_deref()));
    let storage = support.clone();
    let background_store = store.clone();
    let background_cell: Rc<RefCell<Option<BackgroundTaskController>>> = Rc::new(RefCell::new(None));
    let changed_cell = background_cell.clone();
    let background = BackgroundTaskController::new(
        BackgroundServices {
            workers: platform.workers.clone(),
            coordinator: task_coordinator.clone(),
            runner: Arc::new(ResumableTaskRunner::new(task_coordinator.clone(), core.notifier.clone())),
            context_store: task_contexts.clone(),
            transcripts: core.transcripts.clone(),
            notifier: core.notifier.clone(),
            agent_coordinator: core.agent.clone(),
            storage_directory: Rc::new(move || storage.clone()),
            workspace_scope_root: {
                let (defaults, home) = (platform.defaults.clone(), config.home_directory.clone());
                Arc::new(move || crate::preferences::workspace_scope_root(&*defaults, &home))
            },
        },
        BackgroundHooks {
            set_status: set_status.clone(),
            is_erasure_in_progress: is_erasing,
            request_onboarding,
            finished: background_finished,
            status_counts_changed,
            changed: Rc::new(move || {
                if let Some(background) = changed_cell.borrow().as_ref() {
                    let slice = background.slice();
                    background_store.write(SliceId::BackgroundTasks, |app| app.background_tasks = slice);
                }
            }),
        },
    );
    *background_cell.borrow_mut() = Some(background.clone());

    let guide_store = store.clone();
    let planner_brain = core.brain.clone();
    let planner_support = support.clone();
    let prepare = guide_request_preparer(core.agent.clone());
    let planner_model = config.overrides.model_provider.clone();
    let microphone = platform.permissions.clone();
    let guide = GuideSessionCoordinator::new(GuideServices {
        session: session.clone(),
        workers: platform.workers.clone(),
        transcripts: core.transcripts.clone(),
        memory: core.memory.clone(),
        output: guide_output,
        notch: notch.clone(),
        workspace: platform.workspace.clone(),
        input: platform.input.clone(),
        voice_audio: Some(crate::app::interaction::dictation_audio(&platform.voice)),
        voice_permitted: Rc::new(move || microphone.check_microphone() == PermissionStatus::Granted),
        full_guide_capture_loader: config.overrides.full_guide_capture_loader.clone(),
        full_guide_continuation_barrier: config.overrides.full_guide_continuation_barrier.clone(),
        guide_planner_provider: Some(match config.overrides.guide_planner.clone() {
            Some(planner) => Rc::new(move |_| Some(planner.clone())),
            None => Rc::new(move |guide| {
                let prepare = prepare(guide.thread_id, guide.id);
                Some(Arc::new(planner_brain.make_guide_planner_with(
                    planner_support.clone(),
                    Some(prepare),
                    planner_model.clone(),
                )) as Arc<dyn GuidePlanner>)
            }),
        }),
        execution_owner: Some(core.agent.clone()),
        controls_changed: Rc::new(move |slice| {
            let slice = slice.clone();
            guide_store.write(SliceId::GuideControls, |app| app.guide_controls = slice);
        }),
    });

    let permission_helper = Rc::new(RefCell::new(None));
    let guide_permission = permission_guide(platform, shell.clone(), store.clone(), permission_helper.clone());

    let routine_store = store.clone();
    let (routine_target_hint, routine_app_bundle_id) = routine_context;
    let foreground = core.foreground.clone();
    let input_probe = platform.permissions.clone();
    let input_guide = Rc::clone(&guide_permission);
    let routines = RoutineLibraryController::new(
        RoutineLibraryServices {
            store: Arc::new(RoutineStore::new(support.as_deref())),
            workers: platform.workers.clone(),
            input: Some(platform.input.clone()),
            notch: notch.clone(),
            target_hint: routine_target_hint,
            app_bundle_id: routine_app_bundle_id,
        },
        RoutineLibraryHooks {
            set_status: set_status.clone(),
            speak: speak.clone(),
            run_routine: Rc::new(move |routine, parameters: HashMap<String, String>| {
                foreground.start_routine(routine, parameters);
            }),
            on_recording_changed: set_recording,
            show_ring: recognized_control_ring(core.overlay.clone()),
            input_monitoring_granted: Rc::new(move || input_probe.check_input_monitoring()),
            guide_input_monitoring: Rc::new(move || input_guide(PrivacyPane::InputMonitoring)),
            provider_completer: {
                let complete = routine_completer(core.brain.clone());
                Rc::new(move || Some(complete.clone()))
            },
            review_changed: Rc::new(move |slice| {
                let slice = slice.clone();
                routine_store.write(SliceId::RoutineReview, |app| app.routine_review = slice);
            }),
        },
    );

    let probe_platform = platform.clone();
    let onboarding_store = store.clone();
    let listener_store = store.clone();
    let interview_brain = core.brain.clone();
    let interview_say = speak_and_wait.clone();
    let interview_speak = speak.clone();
    let interview_memory = Rc::new(crate::onboarding::memory::InterviewMemoryServices {
        memory_files: support
            .as_ref()
            .map(|support| Arc::new(perry_brain::perrys::memory_files::MemoryFiles::new(support.join("memory")))),
        pronunciations: Rc::new(perry_brain::talk::pronunciation::PronunciationStore::new(support.as_deref())),
        memory: core.memory.clone(),
        set_memory_enabled: {
            let memory = core.memory.clone();
            Rc::new(move |enabled| {
                let current = memory.current_configuration();
                memory.set_configuration(perry_guide::memory_store::MemoryConfiguration::new(
                    enabled,
                    current.category_toggles,
                ));
                futures::future::ready(()).boxed_local()
            })
        },
        urls: platform.urls.clone(),
        agent: core.agent.clone(),
        speak: speak.clone(),
        browser_name: None,
    });
    let save_files =
        support.as_ref().map(|support| perry_brain::perrys::memory_files::MemoryFiles::new(support.join("memory")));
    let read_files = save_files.clone();
    let login_item = platform.login_item.clone();
    let relaunch_shell = shell.clone();
    let mic = platform.permissions.clone();
    let mic_request = platform.permissions.clone();
    let screen = platform.permissions.clone();
    let open_urls = platform.urls.clone();
    let onboarding = OnboardingCoordinator::new(OnboardingServices {
        defaults: platform.defaults.clone(),
        show_notch: show_panel,
        collapse_notch,
        set_home_onboarding,
        permission_probe: Rc::new(move || {
            let snapshot = snapshot(&probe_platform);
            async move { snapshot }.boxed_local()
        }),
        microphone_status: Rc::new(move || mic.check_microphone()),
        request_microphone: Rc::new(move || mic_request.request_microphone()),
        open_privacy: Rc::new(move |pane| {
            let _ = open_urls.open_settings(settings_target(pane));
        }),
        guide_permission: guide_permission.clone(),
        relaunch: Rc::new(move || relaunch_shell.relaunch()),
        speak_and_wait,
        save_profile_field: Rc::new(move |name, value| {
            if let Some(files) = &save_files {
                let _ = files.set_profile_field(name, value);
            }
        }),
        profile_field: Rc::new(move |name| read_files.as_ref().and_then(|files| files.profile_field(name))),
        set_login_item: Rc::new(move |enabled| {
            let _ = login_item.set(enabled);
        }),
        mark: Rc::new(crate::maintenance::perf_log::mark),
        make_interview: Rc::new(move |name| {
            let brain = interview_brain.clone();
            let complete: Option<crate::onboarding::interview::Complete> = (brain.has_saved_choice()
                || brain.on_device_route_available())
            .then(|| {
                Rc::new(move |prompt: String| {
                    let brain = brain.clone();
                    async move { brain.complete_text(&prompt).await.map_err(|error| error.to_string()) }.boxed_local()
                }) as crate::onboarding::interview::Complete
            });
            let (save_memory, notes_memory, import) =
                (interview_memory.clone(), interview_memory.clone(), interview_memory.clone());
            let say_name = interview_speak.clone();
            InterviewModel::new(
                name,
                InterviewEffects {
                    complete,
                    save: Rc::new(move |facts| {
                        let (memory, facts) = (save_memory.clone(), facts.clone());
                        tokio::task::spawn_local(async move {
                            crate::onboarding::memory::save_interview(&memory, &facts).await
                        });
                    }),
                    save_notes: Rc::new(move |facts| {
                        let (memory, facts) = (notes_memory.clone(), facts.to_vec());
                        tokio::task::spawn_local(async move {
                            crate::onboarding::memory::save_imported_facts(&memory, &facts).await
                        });
                    }),
                    say_name: Rc::new(move |text| say_name(text)),
                    say: interview_say.clone(),
                    import_memory: Some(Rc::new(move |service| {
                        let memory = import.clone();
                        async move { crate::onboarding::memory::import_memory(&memory, service).await }.boxed_local()
                    })),
                    ..InterviewEffects::default()
                },
            )
        }),
        installed_apps: Rc::new(crate::onboarding::installed_app_names),
        screen_recording_usable: Rc::new(move || screen.check_screen_recording().is_usable()),
        start_conversation,
        listener: InterviewListener::new(
            Some(crate::app::interaction::dictation_audio(&platform.voice)),
            platform.permissions.clone(),
            Rc::new(move |listening| {
                listener_store.write(SliceId::Onboarding, |app| app.onboarding.listening = listening);
            }),
        ),
        changed: Rc::new(move |slice| {
            let slice = slice.clone();
            onboarding_store.write(SliceId::Onboarding, |app| app.onboarding = slice);
        }),
        registers_login_item: !cfg!(debug_assertions),
    });

    Features {
        background,
        tasks: task_coordinator,
        task_contexts,
        guide,
        routines,
        onboarding,
        permission_guide: permission_helper,
        guide_permission,
    }
}
