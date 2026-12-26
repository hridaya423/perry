//! `AppSubsystems` and `AppController` composition: [`Engine::new`] builds the engine from
//! perry-platform trait objects and a [`Shell`], wires every slice to the [`Store`], and routes
//! [`ShellEvent`]s to the controllers that own them.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;

#[path = "connectors_glue.rs"]
mod connectors_glue;
#[path = "files_glue.rs"]
mod files_glue;
#[path = "memory_glue.rs"]
mod memory_glue;
#[path = "notch_glue.rs"]
mod notch_glue;
#[path = "settings_glue.rs"]
mod settings_glue;
#[path = "shortcuts_glue.rs"]
mod shortcuts_glue;
#[path = "surfaces_glue.rs"]
mod surfaces_glue;

use crate::maintenance::coordinator::{Async, Fallible};
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use perry_contract::event::ShellEvent;
use perry_contract::fixtures::StateFixture;
use perry_contract::state::home::Selection;
use perry_contract::state::{AppState, SliceId};
use perry_core::date::Date;
use perry_platform::defaults::Defaults;
use perry_platform::focus_mode::FocusMode;
use perry_platform::permissions::PermissionProbe;
use perry_platform::url_opener::UrlOpener;
use perry_platform::workspace::Workspace;
use perry_runtimes::CancellationToken;
use uuid::Uuid;

use crate::app::launch_overrides::LaunchOverrides;
use crate::app::menu::{MenuState, menu};
use crate::app::sound::{SoundPlayer, cue};
use crate::home::controller::HomeController;
use crate::maintenance::coordinator::{ConfirmationText, MaintenanceCoordinator, MaintenanceHost, TerminateReply};
use crate::maintenance::erasers::{ErasurePaths, LiveStores, json_defaults_keys, live_erasers};
use crate::maintenance::erasure::{
    CompleteErasureCoordinator, DataEraser, Erase, ErasureCategory, ErasureItem, Inventory,
};
use perry_core::keychain_store::KeychainStore;

const PROVIDER_KEYCHAIN_SERVICES: [&str; 3] =
    ["dev.perry.integrations", "dev.perry.keys", crate::integrations::custom_connectors::KEYCHAIN_SERVICE];
use crate::maintenance::update_notice::UpdateNoticeController;
use crate::notch::confirmation::NotchConfirmation;
use crate::notch::presentation::NotchPresentation;
use crate::notch::status_pill::StatusPillState;
use crate::session::controller::{SessionController, SessionState};
use crate::session::projection;
use crate::shell::Shell;
use crate::store::Store;
use crate::tasks::activity::AgentActivityStripState;

/// `ScreenWorkerService.withWorkersStopped` around a main-actor body: the workers stay stopped
/// until `body` finishes on this thread.
fn with_workers_stopped(
    workers: Arc<dyn crate::agent::worker_lease::ScreenWorkers>,
    body: crate::maintenance::coordinator::Erasing,
) -> LocalBoxFuture<'static, Result<crate::maintenance::erasure::ErasureReport, String>> {
    async move {
        let (stopped, workers_stopped) = tokio::sync::oneshot::channel::<()>();
        let (finished, body_finished) = tokio::sync::oneshot::channel::<()>();
        let hold = Box::pin(async move {
            let _ = stopped.send(());
            let _ = body_finished.await;
        });
        let service = tokio::spawn(async move { workers.with_workers_stopped(hold).await });
        if workers_stopped.await.is_err() {
            return Err(match service.await {
                Ok(Err(error)) => error.to_string(),
                _ => "The screen workers didn’t stop.".to_owned(),
            });
        }
        let report = body.await;
        let _ = finished.send(());
        service.await.map_err(|error| error.to_string())?.map_err(|error| error.to_string())?;
        Ok(report)
    }
    .boxed_local()
}

/// `GuideSessionBridge` as Talk's output.
struct EngineTalkOutput(Weak<Inner>);

impl crate::talk::session::TalkOutput for EngineTalkOutput {
    fn show_overlay(&self) {
        if let Some(this) = Engine::upgrade(&self.0) {
            this.reveal_overlay();
        }
    }

    fn set_status(&self, status: &str) {
        if let Some(this) = Engine::upgrade(&self.0) {
            this.set_status(status);
        }
    }

    fn speak(&self, text: &str, _identity: crate::talk::session::GuideSpeechIdentity) {
        if let Some(this) = Engine::upgrade(&self.0) {
            this.interaction_ref().voice.speak(text, false);
        }
    }

    fn play(&self, cue: perry_contract::ui::Cue) {
        if let Some(this) = Engine::upgrade(&self.0) {
            this.inner.sound.play(this.inner.shell.as_ref(), cue);
        }
    }

    fn set_buddy_state(&self, state: perry_overlay::state::BuddyState) {
        if let Some(this) = Engine::upgrade(&self.0) {
            this.set_buddy(state);
        }
    }

    fn report_failure(&self, message: &str, recovery: Option<crate::talk::session::FailureRecovery>) {
        if let Some(this) = Engine::upgrade(&self.0) {
            this.present_failure(message, recovery);
        }
    }

    fn clear_failure(&self) {
        if let Some(this) = Engine::upgrade(&self.0) {
            this.inner.failure.clear();
        }
    }
}

/// The system services the engine runs on, as perry-platform trait objects.
#[derive(Clone)]
pub struct Platform {
    pub defaults: Arc<dyn Defaults>,
    pub workspace: Arc<dyn Workspace>,
    pub permissions: Arc<dyn PermissionProbe>,
    pub urls: Arc<dyn UrlOpener>,
    pub focus: Arc<dyn FocusMode>,
    pub secrets: Arc<dyn perry_platform::secrets::SecretStore>,
    pub clipboard: Arc<dyn perry_platform::clipboard::Clipboard>,
    pub accessibility: Arc<dyn perry_platform::accessibility::Accessibility>,
    pub pdf: Arc<dyn perry_platform::pdf_text::PdfText>,
    pub notifier: Arc<dyn perry_platform::notifier::Notifier>,
    /// Screen workers over the bundled drivers (`perry_drivers::worker::ScreenWorkerService::bundled`).
    pub workers: Arc<dyn crate::agent::worker_lease::ScreenWorkers>,
    pub input: Arc<dyn perry_platform::input::InputMonitor>,
    pub voice: crate::app::interaction::VoicePlatform,
    pub calendar: Arc<dyn perry_platform::calendar::Calendar>,
    pub displays: Arc<dyn perry_platform::displays::Displays>,
    pub session_monitor: Arc<dyn perry_platform::session_monitor::SessionMonitor>,
    /// The wake chord, and the talk chord on Wayland.
    pub hotkeys: Arc<dyn perry_platform::global_hotkeys::GlobalHotkeys>,
    /// The system's own shortcuts, for the shortcut recorders' conflict check.
    pub system_hotkeys: Arc<dyn perry_platform::SystemHotkeys>,
    /// Memory, GPU and power, for the local brain's offers.
    pub machine: Arc<dyn perry_platform::machine_probe::MachineProbe>,
    /// The signed update feed; `None` when this build has none.
    pub updater: Option<Arc<dyn perry_platform::updater::Updater>>,
    pub login_item: Arc<dyn perry_platform::login_item::LoginItem>,
}

/// Where the engine keeps its files and which build it is.
#[derive(Clone)]
pub struct EngineConfig {
    pub support_directory: Option<PathBuf>,
    pub home_directory: PathBuf,
    pub temporary_directory: PathBuf,
    pub caches_directory: Option<PathBuf>,
    /// The JSON file behind `Platform::defaults`, read to erase keys by prefix.
    pub defaults_path: Option<PathBuf>,
    pub version: String,
    /// The build number shown in diagnostics.
    pub build: String,
    /// The operating system and its version, for diagnostics (`ProcessInfo.operatingSystemVersionString`).
    pub platform_detail: String,
    /// The app's bundled resources; its `Models` folder holds the local brain's model.
    pub resources_directory: Option<PathBuf>,
    pub has_updater: bool,
    pub overrides: LaunchOverrides,
}

struct Inner {
    platform: Platform,
    config: EngineConfig,
    shell: Rc<dyn Shell>,
    store: Rc<Store>,
    session: Rc<RefCell<SessionController>>,
    notch: NotchPresentation,
    activity: RefCell<AgentActivityStripState>,
    home: HomeController,
    sound: SoundPlayer,
    menu: RefCell<MenuState>,
    maintenance: RefCell<Option<MaintenanceCoordinator>>,
    update_notice: RefCell<Option<UpdateNoticeController>>,
    confirmation_cancel: RefCell<CancellationToken>,
    core: RefCell<Option<Rc<crate::app::core::Core>>>,
    features: RefCell<Option<Rc<crate::app::features::Features>>>,
    interaction: RefCell<Option<Rc<crate::app::interaction::Interaction>>>,
    overlay_retired: Cell<bool>,
    manual_overlay: Cell<bool>,
    task_offer: RefCell<Option<CancellationToken>>,
    pill: RefCell<StatusPillState>,
    suggestions: RefCell<Option<crate::home::suggestions::SuggestionController>>,
    scheduler: RefCell<Option<crate::home::scheduler::PerrySchedulerController>>,
    failure: crate::notch::failure_notice::FailureNotice,
    panel: RefCell<crate::notch::panel::SessionPanel>,
    presence: RefCell<crate::notch::presence::NotchPresence>,
    hover_timer: RefCell<Option<tokio::task::JoinHandle<()>>>,
    epoch: std::time::Instant,
    shortcuts: RefCell<Option<shortcuts_glue::Shortcuts>>,
    connectors: RefCell<Option<crate::integrations::custom_connectors::CustomConnectors>>,
    voice_keys: RefCell<Option<crate::settings::voice_key_capture::VoiceKeyCapture>>,
    mic_meter: RefCell<Option<tokio::task::JoinHandle<()>>>,
    cloud_voices: RefCell<settings_glue::CloudVoices>,
}

/// The engine on the main actor. Clones share one engine.
#[derive(Clone)]
pub struct Engine {
    inner: Rc<Inner>,
}

const PDF_WARM_UP_DELAY: std::time::Duration = std::time::Duration::from_secs(5);
const VOICE_ENTRY_ID: Uuid = Uuid::from_u128(0x7e1c_4a0d_9b2f_4c3e_8d61_5a90_1f2b_3c4d);

impl Engine {
    /// Builds the engine. Call on the main actor; nothing runs until [`Engine::start`].
    pub fn new(platform: Platform, shell: Rc<dyn Shell>, config: EngineConfig) -> Self {
        let defaults = platform.defaults.clone();
        let store = Rc::new(Store::new(AppState::new(crate::fixtures::settings(defaults.as_ref()))));
        let notch = NotchPresentation::new();
        let has_updater = platform.updater.is_some();
        let engine = Self {
            inner: Rc::new(Inner {
                sound: SoundPlayer::new(defaults.clone(), platform.focus.clone()),
                platform,
                config,
                shell,
                store,
                session: Rc::new(RefCell::new(SessionController::new())),
                notch: notch.clone(),
                activity: RefCell::new(AgentActivityStripState::new()),
                home: HomeController::new(),
                menu: RefCell::new(MenuState { has_updater, ..MenuState::default() }),
                maintenance: RefCell::new(None),
                update_notice: RefCell::new(None),
                confirmation_cancel: RefCell::new(CancellationToken::new()),
                core: RefCell::new(None),
                features: RefCell::new(None),
                interaction: RefCell::new(None),
                overlay_retired: Cell::new(false),
                manual_overlay: Cell::new(false),
                task_offer: RefCell::new(None),
                pill: RefCell::new(StatusPillState::default()),
                suggestions: RefCell::new(None),
                scheduler: RefCell::new(None),
                failure: crate::notch::failure_notice::FailureNotice::new(notch.clone()),
                panel: RefCell::new(crate::notch::panel::SessionPanel::default()),
                presence: RefCell::new(crate::notch::presence::NotchPresence::new()),
                hover_timer: RefCell::new(None),
                epoch: std::time::Instant::now(),
                shortcuts: RefCell::new(None),
                connectors: RefCell::new(None),
                voice_keys: RefCell::new(None),
                mic_meter: RefCell::new(None),
                cloud_voices: RefCell::new(Default::default()),
            }),
        };
        if let Some(support) = &engine.inner.config.support_directory
            && let Err(error) = std::fs::create_dir_all(support.join("workspace"))
        {
            engine.inner.home.model().set_storage_error(Some(format!(
                "Couldn’t prepare Perry’s work folder. File tasks won’t start until it exists. {error}"
            )));
        }
        let core = crate::app::core::build(crate::app::core::CoreParts {
            platform: &engine.inner.platform,
            config: &engine.inner.config,
            shell: engine.inner.shell.clone(),
            session: engine.inner.session.clone(),
            notch: engine.inner.notch.clone(),
            hooks: engine.foreground_hooks(),
            open_settings: Some(engine.perry_settings_opener()),
        });
        let mut core = core;
        let learned = core.learned.take();
        let core = Rc::new(core);
        *engine.inner.core.borrow_mut() = Some(core.clone());
        let features = crate::app::features::build(engine.feature_parts(core));
        let features = Rc::new(features);
        *engine.inner.features.borrow_mut() = Some(features.clone());
        let interaction = crate::app::interaction::build(engine.interaction_parts(features));
        *engine.inner.interaction.borrow_mut() = Some(Rc::new(interaction));
        engine.wire_spatial();
        engine.wire_shortcuts();
        engine.watch_local_phase();
        engine.watch_codex_download();
        engine.wire_connectors();
        engine.wire_voice_keys();
        engine.start_overlay_sync();
        engine.wire_talk();
        engine.wire_home_services(learned);
        engine.wire_composer();
        engine.wire_session();
        engine.wire_notch();
        engine.wire_home();
        *engine.inner.maintenance.borrow_mut() = Some(MaintenanceCoordinator::new(engine.maintenance_host()));
        *engine.inner.update_notice.borrow_mut() = Some(engine.update_notice());
        engine
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.inner)
    }

    fn upgrade(weak: &Weak<Inner>) -> Option<Self> {
        weak.upgrade().map(|inner| Self { inner })
    }

    pub fn core(&self) -> Option<Rc<crate::app::core::Core>> {
        self.inner.core.borrow().clone()
    }

    pub fn features(&self) -> Option<Rc<crate::app::features::Features>> {
        self.inner.features.borrow().clone()
    }

    fn feature_parts(&self, core: Rc<crate::app::core::Core>) -> crate::app::features::FeatureParts<'_> {
        let status = self.weak();
        let erasing = self.weak();
        let count = self.weak();
        let recording = self.weak();
        let onboarding = self.weak();
        crate::app::features::FeatureParts {
            platform: &self.inner.platform,
            config: &self.inner.config,
            shell: self.inner.shell.clone(),
            store: self.inner.store.clone(),
            session: self.inner.session.clone(),
            notch: self.inner.notch.clone(),
            guide_output: self.guide_output(),
            speak_and_wait: {
                let weak = self.weak();
                Rc::new(move |text: &str| {
                    let (weak, text) = (weak.clone(), text.to_owned());
                    Box::pin(async move {
                        let Some(voice) = Self::upgrade(&weak).map(|this| this.interaction_ref().voice.clone()) else {
                            return;
                        };
                        voice.speak(&text, false);
                        let (started, deadline) = (
                            tokio::time::Instant::now() + std::time::Duration::from_secs(1),
                            tokio::time::Instant::now() + std::time::Duration::from_secs(15),
                        );
                        while tokio::time::Instant::now() < deadline
                            && (voice.is_speaking() || tokio::time::Instant::now() < started)
                        {
                            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        }
                    })
                })
            },
            speak: {
                let weak = self.weak();
                Rc::new(move |text: &str| {
                    if let Some(this) = Self::upgrade(&weak) {
                        this.interaction_ref().voice.speak(text, false);
                    }
                })
            },
            show_panel: {
                let weak = self.weak();
                Rc::new(move || {
                    if let Some(this) = Self::upgrade(&weak) {
                        this.show_panel();
                    }
                })
            },
            collapse_notch: {
                let weak = self.weak();
                Rc::new(move || {
                    if let Some(this) = Self::upgrade(&weak) {
                        this.collapse_notch();
                    }
                })
            },
            set_home_onboarding: {
                let home = self.inner.home.clone();
                Rc::new(move |active| {
                    home.model().update(|state| {
                        state.onboarding_active = active;
                        if active {
                            state.sidebar_selection = None;
                        }
                    });
                })
            },
            start_conversation: {
                let weak = self.weak();
                Rc::new(move |text: &str, mode| {
                    if let Some(this) = Self::upgrade(&weak) {
                        let model = this.inner.home.model();
                        model.update(|state| state.composer_mode = mode);
                        model.on_start_conversation(text.to_owned());
                    }
                })
            },
            core,
            set_status: Rc::new(move |text| {
                if let Some(this) = Self::upgrade(&status) {
                    this.set_status(text);
                }
            }),
            is_erasing: Rc::new(move || {
                Self::upgrade(&erasing)
                    .and_then(|this| this.inner.maintenance.borrow().clone())
                    .is_some_and(|maintenance| maintenance.is_erasure_in_progress())
            }),
            background_finished: {
                let weak = self.weak();
                Rc::new(move |line| {
                    if let Some(this) = Self::upgrade(&weak) {
                        this.show_status_line(line, Selection::Tasks);
                    }
                })
            },
            status_counts_changed: Rc::new(move |total, active, awaiting| {
                if let Some(this) = Self::upgrade(&count) {
                    this.set_background_task_count(total);
                    this.update_pill(|pill| {
                        pill.background_count = active;
                        pill.awaiting_approval = awaiting;
                    });
                    this.refresh_peek();
                }
            }),
            request_onboarding: Rc::new(move || {
                if let Some(this) = Self::upgrade(&onboarding) {
                    this.features_ref().onboarding.run(true);
                }
            }),
            set_recording: Rc::new(move |is_recording| {
                if let Some(this) = Self::upgrade(&recording) {
                    this.inner.menu.borrow_mut().is_recording = is_recording;
                    this.publish_menu();
                    this.update_pill(|pill| pill.is_recording = is_recording);
                }
            }),
        }
    }

    /// `openSettings(SettingsPage(perryPage:))` for the Perry tools, which run off the main actor.
    fn perry_settings_opener(&self) -> perry_brain::tools::perry_tools::OpenSettings {
        let (sender, mut pages) = tokio::sync::mpsc::unbounded_channel::<Option<String>>();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            while let Some(page) = pages.recv().await {
                let Some(this) = Self::upgrade(&weak) else { return };
                this.open_settings(crate::settings::SettingsPage::from_perry_page(page.as_deref()));
            }
        });
        Arc::new(move |page| {
            let _ = sender.send(page);
            Box::pin(async {})
        })
    }

    /// `AppController.openSettings(_:)`: Home's settings on `page`.
    pub fn open_settings(&self, page: crate::settings::SettingsPage) {
        let defaults = self.inner.platform.defaults.as_ref();
        crate::preferences::SETTINGS_TAB.set(defaults, page.raw_value().to_owned());
        if crate::preferences::ONBOARDING_COMPLETED.get(defaults) {
            crate::preferences::OPEN_AT_LOGIN.set(defaults, self.inner.platform.login_item.enabled());
        }
        let preferences = crate::fixtures::settings(defaults).preferences;
        self.inner.store.write(SliceId::Settings, |app| app.settings.preferences = preferences);
        self.write_memory_page();
        self.write_permissions();
        self.write_dictionary();
        self.write_calendar(false, None);
        self.write_voices();
        self.inner.home.open_home(Some(Selection::Settings));
    }

    fn write_skills(&self) {
        let skills = self.core_ref().skills.clone();
        let rows = skills
            .listed_skills()
            .into_iter()
            .map(|skill| perry_contract::state::settings::SkillRow {
                enabled: skills.is_enabled(&skill.bundle_id),
                id: skill.bundle_id,
                name: skill.display_name,
            })
            .collect();
        self.inner.store.write(SliceId::Settings, |app| app.settings.skills = rows);
    }

    fn pronunciation_store(&self) -> perry_brain::talk::pronunciation::PronunciationStore {
        perry_brain::talk::pronunciation::PronunciationStore::new(self.inner.config.support_directory.as_deref())
    }

    fn write_dictionary(&self) {
        let voice = &self.interaction_ref().voice;
        let replacements = match voice.voice_dictionary_entries() {
            Ok(entries) => entries
                .into_iter()
                .map(|(spoken, replacement)| perry_contract::state::settings::ReplacementRow { spoken, replacement })
                .collect(),
            Err(error) => {
                self.set_status(&error.to_string());
                Vec::new()
            }
        };
        let pronunciations = self
            .pronunciation_store()
            .entries()
            .into_iter()
            .map(|entry| perry_contract::state::settings::PronunciationRow {
                written: entry.written,
                spoken: entry.spoken,
            })
            .collect();
        self.inner.store.write(SliceId::Settings, |app| {
            app.settings.replacements = replacements;
            app.settings.pronunciations = pronunciations;
        });
    }

    fn dictionary_changed(&self, saved: Result<(), String>) {
        if let Err(error) = saved {
            self.set_status(&error);
        }
        let voice = &self.interaction_ref().voice;
        if let Ok(preferences) = voice.current_dictation_preferences() {
            voice.update_dictation_preferences(&preferences);
        }
        self.write_dictionary();
    }

    fn write_calendar(&self, asking: bool, failure: Option<String>) {
        use perry_contract::state::settings::{CalendarAccessState, CalendarRow};
        use perry_platform::calendar::CalendarAccess;
        let access = match self.inner.platform.calendar.access() {
            CalendarAccess::NotAsked => CalendarAccessState::NotAsked,
            CalendarAccess::Granted => CalendarAccessState::Granted,
            CalendarAccess::Denied => CalendarAccessState::Denied,
            CalendarAccess::Unavailable => CalendarAccessState::Unavailable,
        };
        self.inner
            .store
            .write(SliceId::Settings, |app| app.settings.calendar = CalendarRow { access, asking, failure });
    }

    fn connect_calendar(&self) {
        if self.inner.store.read(|app| app.settings.calendar.asking) {
            return;
        }
        self.write_calendar(true, None);
        let calendar = crate::integrations::system_calendar::SystemCalendar::new(self.inner.platform.calendar.clone());
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let failure = calendar.connect().await.err().map(|error| error.to_string());
            if let Some(this) = Self::upgrade(&weak) {
                this.write_calendar(false, failure);
            }
        });
    }

    fn open_skills_folder(&self) {
        let Some(support) = self.inner.config.support_directory.as_deref() else { return };
        let directory = support.join("AppSkills");
        if let Err(error) = std::fs::create_dir_all(&directory) {
            self.set_status(&error.to_string());
            return;
        }
        self.inner.shell.open_path(&directory);
    }

    fn write_permissions(&self) {
        let snapshot = crate::app::features::snapshot(&self.inner.platform);
        let wayland = matches!(
            self.inner.platform.permissions.platform(),
            perry_platform::permissions::PlatformPermissions::Linux(linux)
                if linux.session_type == perry_platform::permissions::SessionType::Wayland
        );
        self.inner.store.write(SliceId::Settings, |app| {
            app.settings.permissions = Some(snapshot);
            app.settings.wayland = wayland;
        });
    }

    fn foreground_hooks(&self) -> crate::tasks::foreground::Hooks {
        let weak = self.weak();
        let on = |act: fn(&Engine)| -> Rc<dyn Fn()> {
            let weak = weak.clone();
            Rc::new(move || {
                if let Some(this) = Self::upgrade(&weak) {
                    act(&this);
                }
            })
        };
        let text = |act: fn(&Engine, &str)| -> Rc<dyn Fn(&str)> {
            let weak = weak.clone();
            Rc::new(move |text: &str| {
                if let Some(this) = Self::upgrade(&weak) {
                    act(&this, text);
                }
            })
        };
        let (erasing, verified) = (self.weak(), self.weak());
        let retire = self.weak();
        let offer = Rc::new(self.routine_offer());
        crate::tasks::foreground::Hooks {
            set_status: text(|this, text| this.set_status(text)),
            set_transcript_preview: text(|this, text| {
                let text = text.to_owned();
                this.inner.store.write(SliceId::Session, |state| state.session.transcript_preview = text);
            }),
            is_erasure_in_progress: Rc::new(move || {
                Self::upgrade(&erasing)
                    .and_then(|this| this.inner.maintenance.borrow().clone())
                    .is_some_and(|maintenance| maintenance.is_erasure_in_progress())
            }),
            request_onboarding: on(|this| this.features_ref().onboarding.run(true)),
            hide_panel: on(Engine::hide_panel),
            dismiss_intent_card: on(|this| this.core_ref().intent_cards.dismiss()),
            stop_spatial_monitoring: on(|this| {
                if let Some(spatial) = this.spatial() {
                    spatial.stop_monitoring();
                }
            }),
            stop_guide_observation: on(|this| this.features_ref().guide.stop_click_observation()),
            routine_verified: Rc::new(move |id| {
                if let Some(this) = Self::upgrade(&verified) {
                    this.features_ref().routines.record_verified_run(id);
                }
            }),
            retire_overlay: Rc::new(move || Self::upgrade(&retire).is_none_or(|this| this.retire_overlay())),
            gui_task_completed: Rc::new(move || offer.task_finished(true)),
            speak: text(|this, text| this.interaction_ref().voice.speak(text, false)),
            deliver_answer: text(|this, text| this.interaction_ref().voice.deliver_answer(text)),
            deliver_voice_reply: text(|this, text| this.interaction_ref().voice.deliver_voice_reply(text)),
            refresh_wake_word_listener: on(|this| this.interaction_ref().voice.refresh_wake_word_listener()),
            play_send_cue: on(|this| {
                this.inner.sound.play(this.inner.shell.as_ref(), perry_contract::ui::Cue::Send);
            }),
            present_failure: text(|this, text| this.present_failure(text, None)),
            ..crate::tasks::foreground::Hooks::default()
        }
    }

    fn routine_offer(&self) -> crate::routines::offer::RoutineOffer {
        let (onboarding, present) = (self.weak(), self.weak());
        let defaults = self.inner.platform.defaults.clone();
        let mark = defaults.clone();
        let id = Uuid::new_v4();
        crate::routines::offer::RoutineOffer::new(
            Rc::new(move || {
                Self::upgrade(&onboarding).is_some_and(|this| this.inner.home.model().state().onboarding_active)
            }),
            Rc::new(move || crate::preferences::ROUTINE_OFFERED.get(defaults.as_ref())),
            Rc::new(move || crate::preferences::ROUTINE_OFFERED.set(mark.as_ref(), true)),
            Rc::new(move || {
                let Some(this) = Self::upgrade(&present) else { return };
                let answer = this.weak();
                this.inner.notch.present(
                    crate::notch::presentation::Present::new(
                        id,
                        perry_contract::card::NotchPriority::Routine,
                        perry_contract::card::NotchCard::RoutineOffer,
                    )
                    .on_answer(move |reply| {
                        let Some(this) = Self::upgrade(&answer) else { return };
                        this.inner.notch.remove(id);
                        if reply == perry_contract::card::NotchAnswer::ShowMe {
                            this.request_recording();
                        }
                    }),
                );
            }),
        )
    }

    /// `AppController.guideConversationID`: the selected conversation unless it is running, else a new one.
    fn guide_conversation_id(&self) -> Uuid {
        let model = self.inner.home.model();
        let running = self.core_ref().agent.running_threads();
        if let Some(Selection::Thread { id }) = model.state().sidebar_selection.clone()
            && !running.contains(&id)
        {
            return id;
        }
        let id = Uuid::new_v4();
        model.update(|state| state.sidebar_selection = Some(Selection::Thread { id }));
        id
    }

    fn start_guiding(&self, goal: &str) {
        let thread_id = self.guide_conversation_id();
        let target = self.inner.home.model().state().new_conversation_target.clone();
        drop(self.features_ref().guide.start_guiding(goal, thread_id, target, false, None));
    }

    fn wire_composer(&self) {
        let Some(core) = self.core() else { return };
        let guiding = self.weak();
        let queueing = self.weak();
        self.inner.home.set_composer_starts(Some(crate::home::controller::ComposerStarts {
            session: self.inner.session.clone(),
            foreground: core.foreground.clone(),
            start_guiding: Rc::new(move |goal| {
                if let Some(this) = Self::upgrade(&guiding) {
                    this.start_guiding(&goal);
                }
            }),
            queue_background: Rc::new(move |goal, queued| {
                if let Some(this) = Self::upgrade(&queueing) {
                    this.features_ref().background.queue_with_receipt(&goal, Some(queued));
                }
            }),
        }));
        self.inner.home.bind_working_threads(&core.agent);
    }

    pub fn store(&self) -> Rc<Store> {
        self.inner.store.clone()
    }

    pub fn session(&self) -> Rc<RefCell<SessionController>> {
        self.inner.session.clone()
    }

    pub fn notch(&self) -> NotchPresentation {
        self.inner.notch.clone()
    }

    pub fn home(&self) -> HomeController {
        self.inner.home.clone()
    }

    pub fn maintenance(&self) -> MaintenanceCoordinator {
        self.inner.maintenance.borrow().clone().expect("maintenance is built in Engine::new")
    }

    fn set_status(&self, status: &str) {
        let status = status.to_owned();
        self.inner.store.write(SliceId::Session, |state| state.session.status_line = status);
    }

    fn wire_session(&self) {
        let weak = self.weak();
        let previous = RefCell::new(self.inner.session.borrow().state().clone());
        self.inner.session.borrow_mut().set_on_change(move |state: &SessionState| {
            let Some(this) = Self::upgrade(&weak) else { return };
            if let Some(core) = this.core() {
                core.foreground.handle_session_state(state);
            }
            if !matches!(state, SessionState::Idle | SessionState::Reporting(_) | SessionState::Failed(_))
                && this.inner.overlay_retired.get()
            {
                this.reveal_overlay();
            }
            let old = previous.replace(state.clone());
            if let Some(cue) = cue(&old, state) {
                this.inner.sound.play(this.inner.shell.as_ref(), cue);
            }
            this.inner.activity.borrow_mut().apply(state);
            let view = projection::session(state);
            let activity = this.inner.activity.borrow().to_slice();
            this.inner.store.write(SliceId::Session, |app| app.session.state = view);
            this.inner.store.write(SliceId::Activity, |app| app.activity = activity);
        });
    }

    fn wire_notch(&self) {
        let weak = self.weak();
        self.inner.notch.set_on_change(move || {
            let Some(this) = Self::upgrade(&weak) else { return };
            let notch = this.inner.notch.clone();
            this.inner.store.write(SliceId::Notch, |app| notch.write_slice(&mut app.notch));
            this.refresh_peek();
        });
    }

    fn wire_home(&self) {
        let home = &self.inner.home;
        home.set_presentation(Some(self.inner.notch.clone()));
        let weak = self.weak();
        home.model().set_on_change(move || {
            let Some(this) = Self::upgrade(&weak) else { return };
            let slice = this.inner.home.model().slice();
            this.inner.store.write(SliceId::Home, |app| app.home = slice);
            this.refresh_peek();
        });
    }

    fn update_notice(&self) -> UpdateNoticeController {
        let present = self.weak();
        let speak = self.weak();
        UpdateNoticeController::new(
            self.inner.platform.defaults.clone(),
            &self.inner.config.version,
            self.inner.config.has_updater,
            Rc::new(move || {
                if let Some(this) = Self::upgrade(&present) {
                    this.inner.home.open_home(Some(Selection::WhatsNew));
                }
            }),
            Rc::new(move |line| {
                if let Some(this) = Self::upgrade(&speak) {
                    this.set_status(line);
                }
            }),
        )
    }

    fn erasure(&self) -> CompleteErasureCoordinator {
        let config = &self.inner.config;
        let paths = ErasurePaths::new(
            config.support_directory.as_deref(),
            &config.home_directory,
            &config.temporary_directory,
            config.caches_directory.as_deref(),
        );
        let keys = config.defaults_path.clone().map(json_defaults_keys).unwrap_or_else(|| Rc::new(Vec::new));
        let stores = self.live_stores();
        let erasers = live_erasers(&paths, self.inner.platform.defaults.clone(), keys, stores);
        CompleteErasureCoordinator::new(erasers, Some(paths.sweeper(Some(config.home_directory.clone()))))
    }

    fn live_stores(&self) -> LiveStores {
        let core = self.core().expect("the core is built in Engine::new");
        let features = self.features().expect("features are built in Engine::new");
        let eraser = |category, inventory: Inventory, erase: Erase| DataEraser { category, inventory, erase };
        let tasks = features.tasks.clone();
        let contexts = features.task_contexts.clone();
        let (erase_tasks, erase_contexts) = (tasks.clone(), contexts.clone());
        let activity = core.activity_log.clone();
        let transcripts = core.transcripts.clone();
        let (erase_activity, erase_transcripts) = (activity.clone(), transcripts.clone());
        let memory = core.memory.clone();
        let erase_memory = memory.clone();
        let secrets = self.inner.platform.secrets.clone();
        let erase_secrets = secrets.clone();
        LiveStores {
            tasks: eraser(
                ErasureCategory::Tasks,
                Rc::new(move || {
                    let mut items: Vec<ErasureItem> = tasks
                        .records()
                        .iter()
                        .map(|record| {
                            ErasureItem::new(ErasureCategory::Tasks, format!("task:{}", record.id.raw_value()))
                        })
                        .collect();
                    items.extend(
                        contexts
                            .snapshot()
                            .keys()
                            .map(|id| ErasureItem::new(ErasureCategory::Tasks, format!("context:{}", id.raw_value()))),
                    );
                    futures::future::ready(Ok(items)).boxed_local()
                }),
                Rc::new(move || {
                    let result = (|| {
                        for record in erase_tasks.records() {
                            erase_tasks
                                .cancel(&record.id, "Perry data erasure")
                                .map_err(|error| error.localized_description())?;
                        }
                        erase_contexts.wipe().map(drop)
                    })();
                    futures::future::ready(result).boxed_local()
                }),
            ),
            history: eraser(
                ErasureCategory::History,
                Rc::new(move || {
                    let mut items: Vec<ErasureItem> = (0..activity.lock().unwrap().snapshot().len())
                        .map(|index| ErasureItem::new(ErasureCategory::History, format!("activity:{index}")))
                        .collect();
                    items.extend(
                        transcripts.lock().unwrap().snapshot().iter().map(|entry| {
                            ErasureItem::new(ErasureCategory::History, format!("transcript:{}", entry.id))
                        }),
                    );
                    futures::future::ready(Ok(items)).boxed_local()
                }),
                Rc::new(move || {
                    let result = (|| {
                        let mut activity = erase_activity.lock().unwrap();
                        if !activity.wipe() {
                            return Err(activity
                                .last_persistence_error()
                                .map_or_else(|| "activity log refused to wipe".to_owned(), ToString::to_string));
                        }
                        let mut transcripts = erase_transcripts.lock().unwrap();
                        if !transcripts.wipe() {
                            return Err(transcripts
                                .last_persistence_error()
                                .map_or_else(|| "transcript store refused to wipe".to_owned(), ToString::to_string));
                        }
                        Ok(())
                    })();
                    futures::future::ready(result).boxed_local()
                }),
            ),
            memory: eraser(
                ErasureCategory::Memory,
                Rc::new(move || {
                    let items = (0..memory.snapshot().len())
                        .map(|index| ErasureItem::new(ErasureCategory::Memory, format!("record:{index}")))
                        .collect();
                    futures::future::ready(Ok(items)).boxed_local()
                }),
                Rc::new(move || {
                    let result = if erase_memory.wipe() {
                        Ok(())
                    } else {
                        Err(erase_memory
                            .last_persistence_error()
                            .map_or_else(|| "memory store refused to wipe".to_owned(), |error| error.to_string()))
                    };
                    futures::future::ready(result).boxed_local()
                }),
            ),
            provider_keychain: eraser(
                ErasureCategory::ProviderKeychain,
                Rc::new(move || {
                    let result = PROVIDER_KEYCHAIN_SERVICES
                        .iter()
                        .map(|service| {
                            let accounts = KeychainStore::new(*service, secrets.clone()).accounts();
                            accounts.map_err(|error| error.to_string()).map(|accounts| {
                                accounts
                                    .into_iter()
                                    .map(|account| {
                                        ErasureItem::new(
                                            ErasureCategory::ProviderKeychain,
                                            format!("{service}/{account}"),
                                        )
                                    })
                                    .collect::<Vec<_>>()
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .map(|lists| lists.into_iter().flatten().collect());
                    futures::future::ready(result).boxed_local()
                }),
                Rc::new(move || {
                    let result = PROVIDER_KEYCHAIN_SERVICES.iter().try_for_each(|service| {
                        let store = KeychainStore::new(*service, erase_secrets.clone());
                        let accounts = store.accounts().map_err(|error| error.to_string())?;
                        accounts
                            .iter()
                            .try_for_each(|account| store.delete_checked(account).map_err(|error| error.to_string()))
                    });
                    futures::future::ready(result).boxed_local()
                }),
            ),
        }
    }

    fn core_ref(&self) -> Rc<crate::app::core::Core> {
        self.core().expect("the core is built in Engine::new")
    }

    fn features_ref(&self) -> Rc<crate::app::features::Features> {
        self.features().expect("features are built in Engine::new")
    }

    fn stop_presence(&self) {
        self.inner.presence.borrow_mut().stop();
        self.reschedule_hover_deadline();
        self.write_presence();
    }

    fn stop_home_services(&self) {
        if let Some(scheduler) = self.inner.scheduler.borrow().as_ref() {
            scheduler.stop();
        }
        if let Some(suggestions) = self.inner.suggestions.borrow().as_ref() {
            suggestions.stop();
        }
    }

    async fn join_home_services(&self) {
        let scheduler = self.inner.scheduler.borrow().clone();
        if let Some(scheduler) = scheduler {
            scheduler.join_all().await;
        }
        let suggestions = self.inner.suggestions.borrow().clone();
        if let Some(suggestions) = suggestions {
            suggestions.join_all().await;
        }
    }

    async fn pause_owned_background_tasks(&self) -> Result<(), String> {
        self.features_ref().background.pause_all_owned_for_worker_stop().await?;
        self.core_ref().foreground.cancel_active_supervisor();
        Ok(())
    }

    async fn prepare_for_termination(&self) -> Result<(), String> {
        let (core, features) = (self.core_ref(), self.features_ref());
        let interaction = self.interaction_ref();
        features.background.close_controls();
        core.brain.stop_setup().await;
        interaction.talk.cancel_ask();
        interaction.talk.cancel();
        interaction.talk.join_input_saves().await;
        self.inner.home.join_pending_writes(std::time::Duration::from_secs(2)).await;
        self.inner.shell.hide_notch();
        self.stop_presence();
        self.stop_home_services();
        if let Some(connectors) = self.connectors() {
            connectors.disconnect_all();
        }
        features.routines.stop();
        features.guide.stop_click_observation();
        self.pause_owned_background_tasks().await?;
        interaction.voice.cancel_input();
        core.foreground.cancel_start_task();
        features.guide.prepare_for_termination();
        if let Some(spatial) = self.spatial() {
            spatial.cancel_description();
        }
        Ok(())
    }

    async fn join_after_worker_shutdown(&self) {
        let (core, features) = (self.core_ref(), self.features_ref());
        features.guide.join_after_worker_shutdown().await;
        core.agent.join_all().await;
        self.join_home_services().await;
        self.inner.home.join_all().await;
        self.interaction_ref().voice.join_input_work().await;
        core.foreground.join_start_task().await;
        features.background.join_all().await;
    }

    async fn stop_work_for_erasure(&self) {
        self.update_pill(|pill| pill.line = None);
        let (core, features, interaction) = (self.core_ref(), self.features_ref(), self.interaction_ref());
        interaction.mcp.discard().await;
        core.brain.stop_setup().await;
        interaction.talk.reset_conversation();
        interaction.talk.cancel_ask();
        interaction.talk.cancel();
        interaction.talk.join_input_saves().await;
        self.inner.shell.hide_notch();
        self.stop_presence();
        self.stop_home_services();
        if let Some(connectors) = self.connectors() {
            connectors.forget_all();
        }
        features.routines.stop();
        features.guide.stop_for_erasure().await;
        core.agent.join_all().await;
        self.join_home_services().await;
        self.inner.home.join_all().await;
        if let Some(spatial) = self.spatial() {
            spatial.stop_monitoring();
        }
        core.foreground.cancel_start_task();
        core.foreground.cancel_active_supervisor();
        features.background.cancel_all_owned();
        interaction.voice.join_input_work().await;
        if let Some(spatial) = self.spatial() {
            spatial.cancel_description();
        }
        core.foreground.join_start_task().await;
        features.background.join_all().await;
        features.background.reset_tasks();
    }

    fn maintenance_host(&self) -> MaintenanceHost {
        let weak = self.weak();
        let with = |body: fn(&Engine)| -> Rc<dyn Fn()> {
            let weak = weak.clone();
            Rc::new(move || {
                if let Some(this) = Self::upgrade(&weak) {
                    body(&this);
                }
            })
        };
        let fallible = |body: fn(Engine) -> LocalBoxFuture<'static, Result<(), String>>| -> Fallible {
            let weak = weak.clone();
            Rc::new(move || match Self::upgrade(&weak) {
                Some(this) => body(this),
                None => futures::future::ready(Ok(())).boxed_local(),
            })
        };
        let task = |body: fn(Engine) -> LocalBoxFuture<'static, ()>| -> Async {
            let weak = weak.clone();
            Rc::new(move || match Self::upgrade(&weak) {
                Some(this) => body(this),
                None => futures::future::ready(()).boxed_local(),
            })
        };
        let workers = self.inner.platform.workers.clone();
        let shutdown = workers.clone();
        let status = weak.clone();
        let speak = weak.clone();
        let confirm = weak.clone();
        let erase_weak = weak.clone();
        let reply = weak.clone();
        let unsaved = weak.clone();
        MaintenanceHost {
            set_status: Rc::new(move |text| {
                if let Some(this) = Self::upgrade(&status) {
                    this.set_status(text);
                }
            }),
            speak: Rc::new(move |text| {
                if let Some(this) = Self::upgrade(&speak) {
                    this.set_status(text);
                }
            }),
            close_admission: with(|this| {
                let core = this.core_ref();
                this.interaction_ref().mcp.suspend();
                core.agent.close_admission();
                core.brain.close_admission();
                this.inner.home.close_admission();
                this.inner.presence.borrow_mut().suspend();
                this.reschedule_hover_deadline();
                this.write_presence();
                this.hide_panel();
            }),
            reopen_admission: with(|this| {
                let core = this.core_ref();
                core.agent.reopen_admission();
                core.brain.reopen_admission();
                this.inner.home.reopen_admission();
                this.inner.presence.borrow_mut().resume();
                this.write_presence();
                this.interaction_ref().mcp.resume();
                if let Some(connectors) = this.connectors() {
                    connectors.connect_all();
                }
            }),
            close_background_controls: with(|this| this.features_ref().background.close_controls()),
            reopen_background_controls: with(|this| this.features_ref().background.reopen_controls()),
            stop_click_observation: with(|this| this.features_ref().guide.stop_click_observation()),
            prepare_guide_for_termination: with(|this| this.features_ref().guide.prepare_for_termination()),
            cancel_authorization: with(|this| this.interaction_ref().oauth.cancel_authorization()),
            open_home: with(|this| this.inner.home.open_home(None)),
            has_unsaved_home_requests: Rc::new(move || {
                Self::upgrade(&unsaved).is_some_and(|this| !this.inner.home.model().slice().unsaved_inputs.is_empty())
            }),
            confirm: Rc::new(move |text: &ConfirmationText| {
                let Some(this) = Self::upgrade(&confirm) else { return futures::future::ready(false).boxed_local() };
                let confirmation = NotchConfirmation::new(
                    text.title,
                    text.detail,
                    text.confirm_title,
                    text.cancel_title,
                    true,
                    &this.inner.notch,
                );
                let cancel = CancellationToken::new();
                *this.inner.confirmation_cancel.borrow_mut() = cancel.clone();
                async move { confirmation.confirm(&cancel).await }.boxed_local()
            }),
            cancel_confirmation: with(|this| this.inner.confirmation_cancel.borrow().cancel()),
            prepare_for_termination: fallible(|this| async move { this.prepare_for_termination().await }.boxed_local()),
            shutdown_workers: Rc::new(move || {
                let workers = shutdown.clone();
                async move { workers.shutdown().await.map_err(|error| error.to_string()) }.boxed_local()
            }),
            stop_mcp: task(|this| async move { this.interaction_ref().mcp.stop().await }.boxed_local()),
            join_after_worker_shutdown: task(|this| {
                async move { this.join_after_worker_shutdown().await }.boxed_local()
            }),
            pause_owned_background_tasks: fallible(|this| {
                async move { this.pause_owned_background_tasks().await }.boxed_local()
            }),
            with_workers_stopped: Rc::new(move |body| with_workers_stopped(workers.clone(), body)),
            stop_work_for_erasure: task(|this| async move { this.stop_work_for_erasure().await }.boxed_local()),
            erase: Rc::new(move || {
                let Some(this) = Self::upgrade(&erase_weak) else {
                    return futures::future::pending().boxed_local();
                };
                let erasure = this.erasure();
                async move { erasure.erase().await }.boxed_local()
            }),
            reload_after_erasure: task(|this| {
                async move {
                    this.core_ref().brain.reload_preferences();
                    this.inner.home.reload_after_erasure().await;
                    if let Some(suggestions) = this.inner.suggestions.borrow().as_ref() {
                        suggestions.reload_cards();
                    }
                    this.write_memory_page();
                }
                .boxed_local()
            }),
            reply_to_termination: Rc::new(move |terminate| {
                if terminate && let Some(this) = Self::upgrade(&reply) {
                    this.inner.shell.quit();
                }
            }),
        }
    }

    /// Publishes the tray menu, starts the update notice, and runs the publisher for the life of
    /// the engine; the shell reads the first state with `Store::snapshot`. Call inside the main
    /// actor's `LocalSet`.
    pub fn start(&self) -> tokio::task::JoinHandle<()> {
        let (core, features, interaction) = (self.core_ref(), self.features_ref(), self.interaction_ref());
        self.write_permissions();
        self.listen_for_notification_replies();
        self.listen_for_session_events();
        self.listen_for_display_changes();
        let weak = self.weak();
        self.inner.notch.set_on_present(move |priority| {
            if let Some(this) = Self::upgrade(&weak) {
                use perry_contract::card::NotchPriority;
                this.show_panel_with(matches!(priority, NotchPriority::Approval | NotchPriority::Routine), false);
            }
        });
        self.inner.presence.borrow_mut().start();
        self.write_presence();
        self.publish_menu();
        self.write_brain();
        self.start_shortcuts();
        self.refresh_integrations();
        self.write_memory_page();
        let pdf = self.inner.platform.pdf.clone();
        tokio::task::spawn_local(async move {
            tokio::time::sleep(PDF_WARM_UP_DELAY).await;
            let _ = tokio::task::spawn_blocking(move || pdf.warm_up()).await;
        });
        if crate::preferences::SPEECH_ENGINE.get(self.inner.platform.defaults.as_ref()) == "kokoro" {
            self.install_kokoro();
        }
        interaction.voice.start_input_listeners();
        if let Some(realtime) = (interaction.realtime_talk)() {
            realtime.warm_up();
        }
        if let Some(scheduler) = self.inner.scheduler.borrow().clone() {
            scheduler.start();
        }
        if let Some(suggestions) = self.inner.suggestions.borrow().clone() {
            suggestions.start(Date::now());
        }
        if let Some(directory) = self.inner.config.support_directory.clone() {
            interaction.mcp.start_after_launch(directory);
            if let Some(connectors) = self.connectors() {
                connectors.connect_all();
            }
        }
        features.onboarding.run_if_needed();
        let brain = core.brain.clone();
        tokio::task::spawn_local(async move {
            use perry_brain::model_types::{ModelCapabilities, ModelTier};
            let requirement = perry_brain::router::provider_router::RouteRequirement::new(
                ModelCapabilities::VISION | ModelCapabilities::STREAMING,
                ModelTier::Fast,
                None,
            );
            if let Ok(decision) = brain.route(requirement).await {
                decision.provider.warm().await;
            }
        });
        interaction.voice.refresh_wake_word_listener();
        features.background.recover_interrupted_and_start_queued();
        let workers = self.inner.platform.workers.clone();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let health = workers.health().await;
            if !health.ready
                && let Some(this) = Self::upgrade(&weak)
            {
                this.set_status(&health.summary);
            }
        });
        if let Some(notice) = &*self.inner.update_notice.borrow() {
            notice.start();
        }
        let store = self.inner.store.clone();
        let shell = self.inner.shell.clone();
        tokio::task::spawn_local(async move { crate::publisher::run(&store, shell.as_ref()).await })
    }

    pub fn publish_menu(&self) {
        self.inner.shell.set_tray_menu(menu(*self.inner.menu.borrow()));
    }

    pub fn set_background_task_count(&self, count: usize) {
        self.inner.menu.borrow_mut().background_task_count = count;
        self.publish_menu();
    }

    /// `DebugStateFixture`: puts the session (and its status line) into `fixture`'s state.
    pub fn load_fixture(&self, fixture: StateFixture) {
        let state = crate::fixtures::app_state(fixture, Date::now(), self.inner.platform.defaults.as_ref());
        if let Some(session) = crate::fixtures::session_state(fixture, Date::now(), Uuid::new_v4()) {
            self.inner.session.borrow_mut().debug_set(session);
        }
        self.set_status(&state.session.status_line);
        if !state.notch.entries.is_empty() {
            self.inner.store.write(SliceId::Notch, |app| app.notch = state.notch);
        }
    }

    fn interaction_ref(&self) -> Rc<crate::app::interaction::Interaction> {
        self.inner.interaction.borrow().clone().expect("the voice half is built in Engine::new")
    }

    pub fn interaction(&self) -> Option<Rc<crate::app::interaction::Interaction>> {
        self.inner.interaction.borrow().clone()
    }

    fn interaction_parts(
        &self,
        features: Rc<crate::app::features::Features>,
    ) -> crate::app::interaction::InteractionParts<'_> {
        let core = self.core_ref();
        let (status, preview, dispatch, wake, idle, executing, cue) =
            (self.weak(), self.weak(), self.weak(), self.weak(), self.weak(), self.weak(), self.weak());
        let failure = self.weak();
        let wake_listening = self.weak();
        let empty_wake = self.weak();
        let may_start = self.weak();
        let windows = self.weak();
        let composer = self.weak();
        let talk_bridge = self.guide_output();
        crate::app::interaction::InteractionParts {
            platform: &self.inner.platform,
            config: &self.inner.config,
            session: self.inner.session.clone(),
            core,
            home: self.inner.home.clone(),
            guide: features.guide.clone(),
            voice_hooks: crate::voice::controller::Hooks {
                set_status: Box::new(move |text| {
                    if let Some(this) = Self::upgrade(&status) {
                        this.set_status(text);
                    }
                }),
                set_transcript_preview: Box::new(move |text| {
                    if let Some(this) = Self::upgrade(&preview) {
                        let text = text.to_owned();
                        this.inner.store.write(SliceId::Session, |state| state.session.transcript_preview = text);
                    }
                }),
                composer_request: Rc::new(move |request| {
                    if let Some(this) = Self::upgrade(&composer) {
                        this.spoken_request(request);
                    }
                }),
                dispatch: Box::new(move |text, scope| {
                    if let Some(this) = Self::upgrade(&dispatch) {
                        this.route_command(text.as_deref(), scope);
                    }
                }),
                wake: Box::new(move || {
                    if let Some(this) = Self::upgrade(&wake) {
                        this.wake(false);
                    }
                }),
                session_is_idle: Box::new(move || {
                    Self::upgrade(&idle).is_some_and(|this| *this.inner.session.borrow().state() == SessionState::Idle)
                }),
                wake_listening_changed: Box::new(move |listening| {
                    if let Some(this) = Self::upgrade(&wake_listening) {
                        this.update_pill(|pill| pill.listening_for_wake = listening);
                    }
                }),
                executing_task_id: Box::new(move || {
                    Self::upgrade(&executing).and_then(|this| match this.inner.session.borrow().state() {
                        SessionState::Executing(execution) => Some(execution.task_id),
                        _ => None,
                    })
                }),
                play_wake_cue: Box::new(move || {
                    if let Some(this) = Self::upgrade(&cue) {
                        if this.inner.overlay_retired.get() {
                            this.display_overlay();
                        }
                        this.inner.sound.play(this.inner.shell.as_ref(), perry_contract::ui::Cue::Wake);
                    }
                }),
                wake_without_command: Box::new(move || {
                    if let Some(this) = Self::upgrade(&empty_wake)
                        && this.inner.overlay_retired.get()
                    {
                        this.retire_overlay();
                    }
                }),
            },
            talk_output: Rc::new(EngineTalkOutput(self.weak())),
            target_hint: talk_bridge.target_hint.clone(),
            app_bundle_id: talk_bridge.app_bundle_id.clone(),
            report_failure: Rc::new(move |message| {
                if let Some(this) = Self::upgrade(&failure) {
                    this.set_status(&message);
                }
            }),
            may_start_mcp: Rc::new(move || {
                Self::upgrade(&may_start)
                    .and_then(|this| this.inner.maintenance.borrow().clone())
                    .is_some_and(|maintenance| maintenance.is_idle())
            }),
            perry_windows: Box::new(move || {
                let Some(this) = Self::upgrade(&windows) else { return Vec::new() };
                let panel = this.inner.panel.borrow().frame();
                [panel, this.core_ref().intent_cards.frame()]
                    .into_iter()
                    .flatten()
                    .map(|frame| crate::talk::pointer_trace::PerryWindow {
                        frame: perry_brain::geometry::CgRect::new(frame.x, frame.y, frame.width, frame.height),
                        is_visible: true,
                        ignores_mouse_events: false,
                        alpha: 1.0,
                    })
                    .collect()
            }),
        }
    }

    /// `AppSubsystems.homeController`: Home's thread store, answers, stop, Perrys, routines and suggestions.
    fn wire_home_services(&self, learned: Option<tokio::sync::mpsc::UnboundedReceiver<crate::app::core::Learned>>) {
        let (core, features, interaction) = (self.core_ref(), self.features_ref(), self.interaction_ref());
        let home = &self.inner.home;
        home.set_thread_store(Some(core.threads.clone()));
        let probe = core.probe.clone();
        home.set_capture_target(move || probe.presentation_target());
        let probe = core.probe.clone();
        home.set_available_targets(move || probe.available_targets());
        let (agent, brain) = (core.agent.clone(), core.brain.clone());
        home.set_on_typing(move |thread_id, draft, task| {
            if brain.model_choice() == perry_contract::state::brain::ModelChoice::ClaudeCode {
                agent.prepare_while_typing(thread_id, draft, task);
            }
        });
        let weak = self.weak();
        home.set_answer_provider(Rc::new(move |input, target, on_partial| {
            let Some(this) = Self::upgrade(&weak) else {
                return futures::future::ready(perry_brain::tools::agent_loop::AgentFinish::Failed(
                    "Perry is shutting down.".into(),
                ))
                .boxed_local();
            };
            this.answer(input, target, on_partial)
        }));
        let stop_agent = core.agent.clone();
        home.set_on_stop(move |id| stop_agent.stop(id));
        let open = self.weak();
        home.set_on_open_conversation(move || {
            if let Some(this) = Self::upgrade(&open) {
                this.present_prepared_panel(true, false);
            }
        });
        let close = self.weak();
        home.set_on_close_home(move || {
            if let Some(this) = Self::upgrade(&close) {
                this.collapse_notch();
            }
        });
        if let Some(perrys) = core.perrys.clone() {
            home.set_perry_list_provider(Rc::new(move || futures::future::ready(perrys.list()).boxed_local()));
        }
        let list = features.routines.clone();
        home.set_routine_list_provider(move || list.routines());
        let run = features.routines.clone();
        home.set_on_routine_run(move |routine| run.run(routine));
        let remove = features.routines.clone();
        home.set_on_routine_remove(move |routine| remove.remove(routine.id));
        let suggestions = crate::home::suggestions::SuggestionController::new(
            core.agent.clone(),
            core.integration_backend.clone(),
            {
                let foreground = core.foreground.clone();
                Rc::new(move || foreground.supervisor_active())
            },
            self.inner.platform.defaults.clone(),
            self.inner.platform.focus.clone(),
            perry_brain::perrys::perry_store::Calendar::Local,
            Rc::new(Date::now),
        );
        let cards_home = home.clone();
        suggestions.set_on_suggestions_changed(move |cards| cards_home.update_suggestions(cards.to_vec()));
        home.set_suggestion_controller(Some(suggestions.clone()));
        *self.inner.suggestions.borrow_mut() = Some(suggestions);
        if let Some(perrys) = core.perrys.clone() {
            let scheduler = crate::home::scheduler::PerrySchedulerController::new(
                perrys,
                core.agent.clone(),
                {
                    let foreground = core.foreground.clone();
                    Rc::new(move || foreground.supervisor_active())
                },
                self.inner.platform.session_monitor.clone(),
                Rc::new(Date::now),
                perry_brain::perrys::perry_store::Calendar::Local,
            );
            let perrys_home = home.clone();
            scheduler.set_on_perrys_changed(move |perrys| perrys_home.update_perrys(perrys.to_vec()));
            *self.inner.scheduler.borrow_mut() = Some(scheduler);
        }
        drop(interaction);
        if let Some(mut learned) = learned {
            let weak = self.weak();
            tokio::task::spawn_local(async move {
                while let Some(event) = learned.recv().await {
                    let Some(this) = Self::upgrade(&weak) else { return };
                    match event {
                        crate::app::core::Learned::Remembered(id, records) => this
                            .inner
                            .home
                            .model()
                            .update(|state| state.remembered.entry(id).or_default().extend(records)),
                        crate::app::core::Learned::Titled => {
                            let home = this.inner.home.clone();
                            tokio::task::spawn_local(async move { home.refresh_threads().await });
                        }
                    }
                }
            });
        }
    }

    /// `homeController.answerProvider`: a Home question as a guide or an agent turn, read aloud as it streams.
    fn answer(
        &self,
        input: crate::talk::session::AcceptedInput,
        target: Option<perry_drivers::models::screen::ScreenTargetHint>,
        on_partial: crate::home::controller::OnPartial,
    ) -> LocalBoxFuture<'static, perry_brain::tools::agent_loop::AgentFinish> {
        use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
        use perry_guide::guide_support::{GuideIntentParser, Intent};
        let full = match GuideIntentParser::parse(&input.request.text) {
            Intent::Guide { .. } => Some(false),
            Intent::ShowEverything { .. } => Some(true),
            _ => None,
        };
        if let Some(full) = full {
            let task = self.features_ref().guide.start_guiding(
                &input.request.text,
                input.thread_id,
                target,
                full,
                Some(input.request.id),
            );
            return match task {
                Some(task) => {
                    on_partial("Preparing a guide…".into());
                    task
                }
                None => futures::future::ready(AgentFinish::Failed(
                    "Finish or stop the current session before starting Guide. Your request is still here.".into(),
                ))
                .boxed_local(),
            };
        }
        let core = self.core_ref();
        let voice = self.interaction_ref().voice.clone();
        let features = self.features_ref();
        let events = core.agent.run(
            input.thread_id,
            &input.request.text,
            crate::agent::coordinator::RunKind::Chat,
            input.request.id,
            target,
            Some(input.request.id),
        );
        let overlay = core.overlay.clone();
        let weak = self.weak();
        async move {
            use futures::StreamExt;
            let mut events = events;
            let mut text = String::new();
            let mut finish = AgentFinish::Interrupted;
            let mut chunker = perry_brain::talk::sentence_chunker::SentenceChunker::new();
            while let Some(event) = events.next().await {
                match event {
                    AgentLoopEvent::TextDelta(delta) => {
                        text.push_str(&delta);
                        on_partial(text.clone());
                        for sentence in chunker.feed(&delta) {
                            voice.enqueue_speech(&sentence);
                        }
                    }
                    AgentLoopEvent::Draw(command) => {
                        crate::agent::tools::draw::apply_command(&mut overlay.borrow_mut(), &command)
                    }
                    AgentLoopEvent::Finished(outcome) => finish = outcome,
                    _ => {}
                }
            }
            if finish == AgentFinish::Completed {
                if let Some(rest) = chunker.finish() {
                    voice.enqueue_speech(&rest);
                }
                features.onboarding.note_talk_turn_completed();
            }
            if !matches!(finish, AgentFinish::Interrupted | AgentFinish::Paused)
                && !perry_brain::cancel::is_cancelled()
                && let Some(this) = Self::upgrade(&weak)
                && !this.inner.home.model().state().stopping_threads.contains(&input.thread_id)
            {
                this.return_answer(input.thread_id, (finish == AgentFinish::Completed).then_some(text.trim()));
            }
            finish
        }
        .boxed_local()
    }

    fn listen_for_notification_replies(&self) {
        let mut responses = self.core_ref().notifier.responses();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            while let Some(response) = responses.recv().await {
                let Some(this) = Self::upgrade(&weak) else { return };
                let background = this.features_ref().background.clone();
                match this.core_ref().notifier.reply(&response) {
                    crate::app::notifier::NotificationReply::Approve { task_id, action_id, revision } => {
                        background.approve(&task_id, &action_id, revision);
                    }
                    crate::app::notifier::NotificationReply::Deny { task_id, revision } => {
                        background.deny(&task_id, revision)
                    }
                    crate::app::notifier::NotificationReply::Open => {
                        this.inner.home.open_home(Some(Selection::Tasks));
                    }
                }
            }
        });
    }

    /// `handleSystemSleep`: the person takes over a running task before the Mac sleeps.
    fn listen_for_session_events(&self) {
        let mut events = self.inner.platform.session_monitor.events();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            while let Some(event) = events.recv().await {
                let Some(this) = Self::upgrade(&weak) else { return };
                if event == perry_platform::session_monitor::SessionEvent::WillSleep {
                    this.core_ref().foreground.take_over();
                }
            }
        });
    }

    fn listen_for_display_changes(&self) {
        let mut events = self.inner.platform.displays.events();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            while events.recv().await.is_some() {
                let Some(this) = Self::upgrade(&weak) else { return };
                this.screen_layout_changed();
            }
        });
    }

    fn wire_talk(&self) {
        let weak = self.weak();
        let shown = Rc::new(std::cell::Cell::new(perry_contract::state::talk::ClickState::Idle));
        self.interaction_ref().talk.set_on_slice_change(move |slice| {
            let Some(this) = Self::upgrade(&weak) else { return };
            let state = slice.click_state;
            let slice = slice.clone();
            this.inner.store.write(SliceId::Talk, |app| app.talk = slice);
            if shown.replace(state) != state {
                this.present_conversation_voice(state);
            }
        });
    }

    /// `SessionPanelPresenter.presentConversationVoice(_:)`.
    fn present_conversation_voice(&self, state: perry_contract::state::talk::ClickState) {
        use perry_contract::card::{NotchCard, NotchPriority};
        use perry_contract::state::talk::ClickState;
        let notch = &self.inner.notch;
        match state {
            ClickState::Idle => {
                notch.remove(VOICE_ENTRY_ID);
                let opened = std::mem::take(&mut self.inner.panel.borrow_mut().voice_opened_notch);
                if opened && notch.current().is_none() {
                    self.hide_panel();
                }
            }
            ClickState::RequestingPermission => {}
            ClickState::Listening | ClickState::Thinking | ClickState::Speaking | ClickState::Failed => {
                if self.inner.home.model().state().onboarding_active || notch.contains(VOICE_ENTRY_ID) {
                    return;
                }
                let visible = self.inner.panel.borrow().is_visible();
                self.inner.panel.borrow_mut().voice_opened_notch = !visible;
                let weak = self.weak();
                notch.present(
                    crate::notch::presentation::Present::new(VOICE_ENTRY_ID, NotchPriority::Voice, NotchCard::Voice)
                        .on_dismiss(move || {
                            if let Some(this) = Self::upgrade(&weak) {
                                this.interaction_ref().talk.cancel_click();
                            }
                        }),
                );
                if !visible {
                    self.show_panel_with(false, false);
                }
                self.focus_without_activating();
            }
        }
    }

    fn write_brain(&self) {
        let core = self.core_ref();
        let slice = core.brain.slice();
        let (offers, profile) = self.local_offers();
        let chosen = core.local.chosen(&offers).map(|offer| offer.rung.id());
        let phase = core.local.phase();
        self.inner.store.write(SliceId::Brain, |app| {
            app.brain = perry_contract::state::brain::BrainSlice {
                kokoro: app.brain.kokoro.clone(),
                local_phase: phase,
                machine_line: crate::brain::local::brain::machine_line(&profile),
                local_offers: crate::settings::offer_rows(&offers),
                local_chosen: chosen,
                ..slice
            };
        });
    }

    fn write_brain_around(&self, work: impl std::future::Future<Output = ()> + 'static) {
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let mut work = Box::pin(work);
            if futures::poll!(work.as_mut()).is_pending() {
                if let Some(this) = Self::upgrade(&weak) {
                    this.write_brain();
                }
                work.await;
            }
            if let Some(this) = Self::upgrade(&weak) {
                this.write_brain();
            }
        });
    }

    fn local_offers(&self) -> (Vec<perry_brain::model_fit::ModelOffer>, perry_brain::model_fit::MachineProfile) {
        let profile = crate::brain::local::brain::current_profile(self.inner.platform.machine.as_ref(), false);
        let free_space: crate::brain::local::downloader::FreeSpace =
            Arc::new(crate::brain::local::downloader::available_capacity);
        (self.core_ref().local.offers(&profile, &free_space), profile)
    }

    fn watch_local_phase(&self) {
        let mut phases = self.core_ref().local.subscribe();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            while phases.changed().await.is_ok() {
                let Some(this) = Self::upgrade(&weak) else { return };
                this.write_brain();
            }
        });
    }

    fn watch_codex_download(&self) {
        let mut stages = self.core_ref().brain.subscribe_codex_download();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            while stages.changed().await.is_ok() {
                let Some(this) = Self::upgrade(&weak) else { return };
                this.write_brain();
            }
        });
    }

    /// `AppController.presentFailure(_:recovery:)`.
    pub fn present_failure(&self, message: &str, recovery: Option<crate::talk::session::FailureRecovery>) {
        let recover = self.weak();
        let hide = self.weak();
        let visible = self.inner.pill.borrow().conversation_visible;
        self.inner.failure.present(
            message,
            recovery,
            visible,
            Rc::new(move |recovery| {
                if let Some(this) = Self::upgrade(&recover) {
                    this.recover(recovery);
                }
            }),
            Rc::new(move || {
                if let Some(this) = Self::upgrade(&hide) {
                    this.hide_panel();
                }
            }),
        );
    }

    fn recover(&self, recovery: crate::talk::session::FailureRecovery) {
        use crate::talk::session::FailureRecovery;
        match recovery {
            FailureRecovery::Settings(page) => self.open_settings(page),
            FailureRecovery::Privacy(pane) => {
                let target = crate::permissions::pane::settings_target(pane);
                if let Err(error) = self.inner.platform.urls.open_settings(target) {
                    self.set_status(&error.to_string());
                }
            }
            FailureRecovery::Thread(id) => {
                self.inner.home.model().update(|state| state.sidebar_selection = Some(Selection::Thread { id }));
                self.show_panel();
            }
        }
    }

    fn refresh_peek(&self) {
        let Some(features) = self.features() else { return };
        let current = self.inner.notch.current();
        let needs_you = crate::notch::peek::needs_you(current.as_ref(), self.inner.notch.shows_interaction());
        let parked =
            crate::onboarding::coordinator::OnboardingCoordinator::is_parked(self.inner.platform.defaults.as_ref());
        let rows = crate::notch::peek::build(
            self.inner.home.model(),
            needs_you,
            &features.background.records(),
            |id| features.background.is_running(id),
            parked,
            Date::now(),
        );
        self.inner.store.write(SliceId::Notch, |app| app.notch.peek_rows = rows);
    }

    fn allows_status_line(&self) -> bool {
        let defaults = self.inner.platform.defaults.as_ref();
        crate::preferences::NOTCH_STATUS_ENABLED.get(defaults)
            && !crate::preferences::HIDE_PERSONAL_DETAILS.get(defaults)
            && !self.inner.panel.borrow().is_visible()
            && !self.inner.maintenance.borrow().as_ref().is_some_and(|m| m.is_erasure_in_progress())
    }

    fn return_answer(&self, id: Uuid, answer: Option<&str>) {
        use unicode_segmentation::UnicodeSegmentation;
        if !self.allows_status_line() || answer == Some("") {
            return;
        }
        let route = Selection::Thread { id };
        if let Some(text) = answer
            && text.graphemes(true).count() <= 140
            && !text.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
            && !crate::talk::session::TalkSession::asks_for_reply(text)
        {
            self.show_status_line(text, route);
        } else if !self.inner.pill.borrow().is_recording && self.inner.notch.current().is_none() {
            self.inner.home.model().update(|state| state.sidebar_selection = Some(route));
            self.show_panel_with(false, false);
        }
    }

    fn show_status_line(&self, text: &str, route: Selection) {
        use unicode_segmentation::UnicodeSegmentation;
        if !self.allows_status_line() {
            return;
        }
        let id = Uuid::new_v4();
        let line = perry_contract::state::notch::StatusLine { id, text: text.to_owned() };
        self.update_pill(|pill| pill.line = Some((line, route)));
        let seconds = (2.5 + text.graphemes(true).count() as f64 * 0.06).min(12.0);
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            tokio::time::sleep(std::time::Duration::from_secs_f64(seconds)).await;
            if let Some(this) = Self::upgrade(&weak)
                && this.inner.pill.borrow().line.as_ref().is_some_and(|(line, _)| line.id == id)
            {
                this.update_pill(|pill| pill.line = None);
            }
        });
    }

    fn update_pill(&self, edit: impl FnOnce(&mut StatusPillState)) {
        let (was_shown, pill, conversation_visible) = {
            let mut state = self.inner.pill.borrow_mut();
            let was_shown = state.pill().is_some();
            edit(&mut state);
            if state.conversation_visible {
                state.line = None;
            }
            (was_shown, state.pill(), state.conversation_visible)
        };
        let shown = pill.is_some();
        self.inner.store.write(SliceId::Notch, |app| app.notch.status_pill = pill);
        if shown == was_shown || conversation_visible || self.inner.panel.borrow().is_visible() {
            return;
        }
        if shown {
            if let Some(layout) = self.notch_layout() {
                self.inner.shell.place_notch(layout.window);
            }
            self.inner.shell.show_notch(None, false, false);
        } else {
            self.inner.shell.hide_notch();
        }
    }

    /// `AppController.wake(cue:)`.
    pub fn wake(&self, cue: bool) {
        let woke = {
            let mut session = self.inner.session.borrow_mut();
            *session.state() == SessionState::Idle
                && session.transition(|session| session.wake(Date::now(), Uuid::new_v4()))
        };
        if !woke {
            return;
        }
        self.interaction_ref().voice.refresh_wake_word_listener();
        self.set_status("Listening for a request.");
        self.inner.store.write(SliceId::Session, |state| state.session.transcript_preview.clear());
        self.wake_surfaces();
        self.show_panel();
        if cue {
            self.inner.sound.play(self.inner.shell.as_ref(), perry_contract::ui::Cue::Wake);
        }
    }

    /// `AppController.dismiss`.
    pub fn dismiss(&self) {
        let (core, features, interaction) = (self.core_ref(), self.features_ref(), self.interaction_ref());
        features.routines.cancel_recording_request();
        if features.guide.dismiss_if_active() {
            return;
        }
        let directive = self.inner.session.borrow_mut().request_dismissal();
        if directive == crate::session::controller::DismissalDirective::StopExecution {
            self.set_status("Stopping safely…");
            interaction.voice.cancel_input();
            interaction.voice.shut_up();
            core.intent_cards.dismiss();
            core.foreground.cancel_active_supervisor();
            self.hide_panel();
            return;
        }
        core.foreground.cancel_start_task();
        let invocation = match self.inner.session.borrow().state() {
            SessionState::Invoking(invocation) => Some(invocation.id),
            _ => None,
        };
        if let Some(id) = invocation {
            core.foreground.cancel_invocation_if_current(id);
        }
        self.set_status("Ready when you are.");
        self.dismiss_surfaces();
        features.guide.stop_click_observation();
        interaction.voice.cancel_input();
        interaction.voice.shut_up();
        core.intent_cards.dismiss();
        core.foreground.cancel_active_supervisor();
        self.clear_session_surfaces();
    }

    /// `CommandRouter.route(commandText:voiceTaskScope:)`.
    pub fn route_command(&self, text: Option<&str>, scope: Option<Uuid>) {
        use crate::session::command_router::{Route, decide};
        let route = decide(text, &self.inner.session.borrow().state().clone(), scope);
        let core = self.core_ref();
        match route {
            Route::ShowPanel => self.show_panel(),
            Route::Status(status) => self.set_status(&status),
            Route::Steer(text) => core.foreground.steer(&text),
            Route::Dismiss => self.dismiss(),
            Route::AskInGuide { request, full } => self.ask_in_guide(&request, full),
            Route::Ask(question) => self.interaction_ref().talk.submit_composer(&question),
            Route::Guide(goal) => self.start_guiding(&goal),
            Route::ShowEverything(goal) => {
                let thread_id = self.guide_conversation_id();
                self.features_ref().guide.show_everything(&goal, thread_id, None);
            }
            Route::DoTask(goal) => core.foreground.start(&goal, None, None),
            Route::OfferTask(goal) => self.offer_task(goal),
        }
    }

    fn ask_in_guide(&self, request: &str, full: bool) {
        let thread_id = match self.inner.session.borrow().state() {
            SessionState::Asking(ask) => ask.thread_id,
            _ => return,
        };
        if self.maintenance().is_erasure_in_progress() {
            return;
        }
        self.interaction_ref().talk.cancel_ask();
        let thread_id = thread_id.unwrap_or_else(Uuid::new_v4);
        self.inner.home.model().update(|state| state.sidebar_selection = Some(Selection::Thread { id: thread_id }));
        drop(self.features_ref().guide.start_guiding(request, thread_id, None, full, None));
    }

    fn offer_task(&self, goal: String) {
        if let Some(previous) = self.inner.task_offer.borrow_mut().take() {
            previous.cancel();
        }
        let (title, detail, confirm, cancel_title) = crate::session::command_router::task_offer_copy(&goal);
        let offer = NotchConfirmation::new(&title, &detail, &confirm, &cancel_title, false, &self.inner.notch);
        let cancel = CancellationToken::new();
        *self.inner.task_offer.borrow_mut() = Some(cancel.clone());
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let confirmed = offer.confirm(&cancel).await;
            let Some(this) = Self::upgrade(&weak) else { return };
            this.inner.task_offer.borrow_mut().take();
            let thread_id = match this.inner.session.borrow().state() {
                SessionState::Asking(ask) => ask.thread_id,
                _ => return,
            };
            if !confirmed || this.maintenance().is_erasure_in_progress() {
                return;
            }
            this.dismiss();
            this.core_ref().foreground.start(&goal, thread_id, None);
        });
    }

    fn route_voice_and_task(&self, event: &ShellEvent) -> bool {
        let (core, interaction) = (self.core_ref(), self.interaction_ref());
        match event {
            ShellEvent::DictateBegin { steering } => interaction.voice.begin_dictation(*steering, false),
            ShellEvent::DictateFinish => interaction.voice.finish_dictation(),
            ShellEvent::DictateCancel => interaction.voice.cancel_input(),
            ShellEvent::TaskRetry => core.foreground.retry(),
            ShellEvent::TaskSteer { text } => core.foreground.steer(text),
            ShellEvent::TaskTakeOver => core.foreground.take_over(),
            ShellEvent::ExportDiagnostics => self.export_diagnostics(),
            ShellEvent::ExportActivityLog => self.export_activity_log(),
            _ => return false,
        }
        true
    }

    /// `DiagnosticsExporter.export`: the redacted report, handed to the shell to save.
    fn export_activity_log(&self) {
        let data = self.core_ref().activity_log.lock().unwrap().export_data();
        match data {
            Ok(data) => self.inner.shell.save_file("perry-activity.json", data),
            Err(error) => self.set_status(&format!("Activity export failed: {error}")),
        }
    }

    fn export_diagnostics(&self) {
        let core = self.core_ref();
        let activity = core.activity_log.lock().unwrap().snapshot();
        let transcripts = core.transcripts.lock().unwrap().snapshot();
        let records = core.memory.snapshot();
        let configuration = core.memory.current_configuration();
        let home = self.inner.config.home_directory.to_string_lossy().into_owned();
        let codex_bundled = crate::brain::runtimes::codex_executable(
            self.inner.config.support_directory.as_deref(),
            self.inner.config.resources_directory.as_deref(),
        )
        .is_ok();
        let codex_log =
            crate::brain::runtimes::RuntimeCatalog::codex_runtime_home(self.inner.config.support_directory.as_deref())
                .map(|home| home.join("app-server-stderr.log"));
        let report = crate::maintenance::diagnostics::report(&crate::maintenance::diagnostics::DiagnosticsInputs {
            version: &self.inner.config.version,
            build: &self.inner.config.build,
            operating_system: self.inner.config.platform_detail.clone(),
            activity: &activity,
            transcripts: &transcripts,
            memory_configuration: &configuration,
            memory_records: &records,
            permissions: perry_core::permission_probe::PermissionSnapshot::probe(
                self.inner.platform.permissions.as_ref(),
            ),
            codex_bundled,
            claude_installed: perry_runtimes::cli_runtime::standard_locator().is_ok(),
            codex_log: codex_log.as_deref(),
            home: &home,
        });
        match report {
            Ok(json) => self.inner.shell.save_file("perry-diagnostics.json", json.into_bytes()),
            Err(error) => self.set_status(&format!("Diagnostics export failed: {error}")),
        }
    }

    fn route_settings(&self, event: &ShellEvent) -> bool {
        let brain = self.core_ref().brain.clone();
        let profile = |id: &str| brain.profiles().into_iter().find(|profile| profile.id == id);
        let local = |id: &str| brain.local_models().into_iter().find(|model| model.id() == id);
        match event {
            ShellEvent::SetModelChoice { choice } => brain.set_model_choice(*choice),
            ShellEvent::SetAcpAgent { agent: Some(agent) } => {
                brain.set_acp_agent(perry_brain::providers::acp_agent::AcpAgent {
                    id: agent.id.clone(),
                    name: agent.name.clone(),
                    command: agent.command.clone(),
                    arguments: agent.arguments.clone(),
                    environment: agent.environment.clone(),
                })
            }
            ShellEvent::SetAcpAgent { agent: None } => {}
            ShellEvent::AddProfile { profile: row, key } => {
                let profile = crate::brain::profiles::ModelProfile {
                    id: row.id.clone(),
                    preset_id: row.preset_id.clone(),
                    base_url: row.base_url.clone(),
                    model: row.model.clone(),
                    fast_model: row.fast_model.clone(),
                    key_account: row.key_account.clone(),
                };
                let _ = brain.add_profile(profile, Some(key));
            }
            ShellEvent::ListProfileModels { preset_id, base_url, key } => {
                let (preset_id, base_url, key) = (preset_id.clone(), base_url.clone(), key.clone());
                self.write_brain_around(async move { brain.list_profile_models(&preset_id, &base_url, &key).await });
            }
            ShellEvent::LoadAcpRegistry => {
                self.write_brain_around(async move { brain.load_acp_registry().await });
            }
            ShellEvent::InstallAcpAgent { id } => {
                let id = id.clone();
                self.write_brain_around(async move { brain.install_acp_agent(&id).await });
            }
            ShellEvent::RemoveProfile { id } => {
                if let Some(profile) = profile(id) {
                    let _ = brain.remove_profile(&profile);
                }
            }
            ShellEvent::SetActiveProfile { id } => brain.set_active_profile(id.as_deref().unwrap_or_default()),
            ShellEvent::CheckProfile { id } => {
                if let Some(profile) = profile(id) {
                    brain.check_profile(&profile);
                }
            }
            ShellEvent::CheckLocalModel { id } => {
                if let Some(model) = local(id) {
                    brain.check_local_model(&model);
                }
            }
            ShellEvent::CancelLocalCheck { id } => {
                if let Some(model) = local(id) {
                    brain.cancel_local_check(&model);
                }
            }
            ShellEvent::ChooseLocalOffer { id } => {
                let (offers, _) = self.local_offers();
                if let Some(offer) = offers.iter().find(|offer| offer.rung.id() == *id && offer.blocker.is_none()) {
                    self.core_ref().local.choose(offer);
                }
            }
            ShellEvent::SetUpLocalBrain => {
                let (offers, _) = self.local_offers();
                let local = self.core_ref().local.clone();
                let rung = local
                    .chosen(&offers)
                    .map(|offer| offer.rung)
                    .or_else(|| offers.first().map(|offer| offer.rung.clone()))
                    .unwrap_or_else(perry_brain::model_fit::ModelRung::holo31_4b_q4km);
                tokio::task::spawn_local(async move { local.set_up(&rung).await });
            }
            ShellEvent::SignInChatGpt => {
                brain.sign_in_with_chat_gpt(Box::new(|_| {}));
                let brain = brain.clone();
                self.write_brain_around(async move { brain.sign_in_settled().await });
            }
            ShellEvent::CancelSignIn => brain.cancel_sign_in(),
            ShellEvent::RefreshSetupStates => {
                brain.refresh_profile_keys();
                let catalog = brain.runtime_catalog(
                    self.inner.config.support_directory.as_deref(),
                    self.inner.config.resources_directory.clone().unwrap_or_default(),
                );
                let weak = self.weak();
                let probe = self.core().map(|core| core.probe.clone());
                tokio::task::spawn_local(async move {
                    let setup = async {
                        brain.refresh_setup_states(&catalog).await;
                        if let Some(this) = Self::upgrade(&weak) {
                            this.write_brain();
                        }
                    };
                    let screen = async {
                        let Some(probe) = probe else { return };
                        let screen = probe.screen_health().await.summary;
                        if let Some(this) = Self::upgrade(&weak) {
                            this.inner.store.write(SliceId::Settings, |app| app.settings.screen_status = Some(screen));
                        }
                    };
                    tokio::join!(setup, screen);
                });
            }
            ShellEvent::RefreshBrain => {
                brain.refresh_profile_keys();
                let weak = self.weak();
                tokio::task::spawn_local(async move {
                    brain
                        .refresh_with(|| {
                            if let Some(this) = Self::upgrade(&weak) {
                                this.write_brain();
                            }
                        })
                        .await;
                    if let Some(this) = Self::upgrade(&weak) {
                        this.write_brain();
                    }
                });
            }
            ShellEvent::SignOut => {
                let weak = self.weak();
                tokio::task::spawn_local(async move {
                    brain.sign_out().await;
                    if let Some(this) = Self::upgrade(&weak) {
                        this.write_brain();
                    }
                });
            }
            ShellEvent::SetPreference { key, value } => {
                let defaults = self.inner.platform.defaults.as_ref();
                if let Err(error) = crate::preferences::set(defaults, *key, value) {
                    self.set_status(&error);
                } else if *key == perry_contract::state::settings::PreferenceKey::OpenAtLogin {
                    let login_item = &self.inner.platform.login_item;
                    let wanted = crate::preferences::OPEN_AT_LOGIN.get(defaults);
                    if wanted != login_item.enabled()
                        && let Err(error) = login_item.set(wanted)
                    {
                        self.set_status(&error.to_string());
                    }
                    crate::preferences::OPEN_AT_LOGIN.set(defaults, login_item.enabled());
                } else if *key == perry_contract::state::settings::PreferenceKey::WakeWordEnabled {
                    let enabled = crate::preferences::WAKE_WORD_ENABLED.get(defaults);
                    self.interaction_ref().voice.update_wake_word_enabled(enabled);
                }
                if !self.allows_status_line() && self.inner.pill.borrow().line.is_some() {
                    self.update_pill(|pill| pill.line = None);
                }
                let settings = crate::fixtures::settings(self.inner.platform.defaults.as_ref());
                self.inner.store.write(SliceId::Settings, |app| {
                    app.settings.preferences = settings.preferences;
                    app.settings.shortcuts = settings.shortcuts;
                });
                if matches!(
                    key,
                    perry_contract::state::settings::PreferenceKey::SpeechEngine
                        | perry_contract::state::settings::PreferenceKey::SpeechVoiceIdentifier
                        | perry_contract::state::settings::PreferenceKey::RealtimeVoiceProvider
                        | perry_contract::state::settings::PreferenceKey::RealtimeVoiceEndpoint
                ) {
                    self.write_voices();
                }
                return true;
            }
            ShellEvent::RefreshPermissions => {
                self.write_permissions();
                return true;
            }
            ShellEvent::RefreshSkills => self.write_skills(),
            ShellEvent::OpenSkillsFolder => self.open_skills_folder(),
            ShellEvent::SetSkillEnabled { id, enabled } => {
                self.core_ref().skills.set_enabled(*enabled, id);
                self.write_skills();
            }
            ShellEvent::AddReplacement { spoken, replacement } => {
                let (spoken, replacement) = (spoken.trim(), replacement.trim());
                if !spoken.is_empty() && !replacement.is_empty() {
                    let saved = self.interaction_ref().voice.save_voice_dictionary_entry(spoken, replacement);
                    self.dictionary_changed(saved.map_err(|error| error.to_string()));
                }
            }
            ShellEvent::RemoveReplacement { spoken } => {
                let removed = self.interaction_ref().voice.remove_voice_dictionary_entry(spoken);
                self.dictionary_changed(removed.map_err(|error| error.to_string()));
            }
            ShellEvent::AddPronunciation { written, spoken } => {
                if !written.is_empty() && !spoken.is_empty() {
                    let entry = perry_brain::talk::pronunciation::Pronunciation {
                        written: written.clone(),
                        spoken: spoken.clone(),
                        source: perry_brain::talk::pronunciation::PronunciationSource::User,
                    };
                    let saved = self.pronunciation_store().set(entry);
                    self.dictionary_changed(saved.map_err(|error| error.to_string()));
                    self.interaction_ref().voice.speak(written, false);
                }
            }
            ShellEvent::RemovePronunciation { written } => {
                let removed = self.pronunciation_store().remove(written);
                self.dictionary_changed(removed.map_err(|error| error.to_string()));
            }
            ShellEvent::SayPronunciation { written } => self.interaction_ref().voice.speak(written, false),
            ShellEvent::ConnectCalendar => self.connect_calendar(),
            ShellEvent::CancelAuthorization => self.interaction_ref().oauth.cancel_authorization(),
            _ => return false,
        }
        self.write_brain();
        true
    }

    fn spoken_request(&self, request: crate::session::command_router::SpokenRequest) {
        use crate::notch::dialog::{Action, DialogSpec, NotchDialog};
        use crate::session::command_router::SpokenRequest;
        use perry_contract::card::NotchPriority;

        if self.maintenance().is_erasure_in_progress() {
            return;
        }
        let mut dialog = match request {
            SpokenRequest::Tasks => {
                self.inner.home.open_home(Some(Selection::Tasks));
                self.show_panel();
                return;
            }
            SpokenRequest::ListRoutines => {
                let routines = self.features_ref().routines.routines();
                let mut dialog = DialogSpec::new("Saved routines", vec![]);
                dialog.cancel_title = "Close".into();
                dialog.message = Some(if routines.is_empty() {
                    "No saved routines yet.".into()
                } else {
                    routines.into_iter().map(|routine| routine.name).collect::<Vec<_>>().join("\n")
                });
                dialog
            }
            SpokenRequest::ConfirmRecording => {
                if !self.routine_available(false) {
                    return;
                }
                let weak = self.weak();
                let start = Action::new("Start recording", None, move || {
                    if let Some(this) = Self::upgrade(&weak) {
                        this.request_recording();
                    }
                });
                let mut dialog = DialogSpec::new("Record a routine?", vec![start]);
                dialog.message = Some("Perry will capture your clicks and typing. You can review the steps before saving.".into());
                dialog
            }
        };
        dialog.priority = NotchPriority::Routine;
        NotchDialog::new(dialog, &self.inner.notch).present();
    }

    fn request_recording(&self) {
        if self.routine_available(false) {
            let weak = self.weak();
            self.features_ref()
                .routines
                .request_recording(move || Self::upgrade(&weak).is_some_and(|engine| engine.routine_available(false)));
        }
    }

    fn routine_available(&self, continuing_review: bool) -> bool {
        use perry_contract::card::{NotchCard, NotchPriority};
        let core = self.core_ref();
        let features = self.features_ref();
        let available = *self.inner.session.borrow().state() == SessionState::Idle
            && !core.foreground.supervisor_active()
            && !core.foreground.start_is_in_flight()
            && !self.maintenance().is_erasure_in_progress()
            && self.inner.store.read(|app| {
                app.home.working_threads.is_empty()
                    && !app.notch.entries.iter().any(|entry| {
                        entry.priority == NotchPriority::Approval
                            || (!continuing_review && matches!(entry.card, NotchCard::RoutineReview))
                    })
            })
            && !features.background.has_running_tasks()
            && features.background.awaiting_approval_count() == 0
            && !features.routines.is_recording();
        if !available {
            let message = "Finish the current task, approval or recording before changing or running a routine.";
            self.set_status(message);
            if continuing_review {
                use crate::notch::dialog::{DialogSpec, NotchDialog};
                let mut dialog = DialogSpec::new(message, vec![]);
                dialog.cancel_title = "Dismiss".into();
                dialog.priority = NotchPriority::Routine;
                NotchDialog::new(dialog, &self.inner.notch).present();
            } else {
                self.present_failure(message, None);
            }
        }
        available
    }

    fn route_feature(&self, event: &ShellEvent) -> bool {
        let Some(features) = self.features() else { return false };
        let background = &features.background;
        let task = |id: &str| perry_core::task_id::TaskId::new(id);
        match event {
            ShellEvent::BgQueue { goal } => background.queue(goal),
            ShellEvent::BgPause { id } => background.pause(&task(id)),
            ShellEvent::BgResume { id } => background.resume(&task(id)),
            ShellEvent::BgResumeAll => background.resume_all(),
            ShellEvent::BgCancel { id } => background.cancel(&task(id), None),
            ShellEvent::BgDiscard { id } => background.discard(&task(id)),
            ShellEvent::BgApprove { id, revision } | ShellEvent::BgApproveWorkspace { id, revision } => {
                let action = background.records().into_iter().find(|record| record.id == task(id)).and_then(|record| {
                    record.workspace_action_to_approve().map(|action| action.id.raw_value().to_owned())
                });
                background.approve(&task(id), action.as_deref().unwrap_or_default(), *revision);
            }
            ShellEvent::BgDeny { id, revision } => background.deny(&task(id), *revision),
            ShellEvent::BgUndo { id } => {
                if let Some(record) = background.records().into_iter().find(|record| record.id == task(id)) {
                    background.undo_workspace_changes(&record);
                }
            }
            ShellEvent::GuideDone => features.guide.advance_guide(),
            ShellEvent::GuideBack => features.guide.go_back_guide_step(),
            ShellEvent::GuideSkip => features.guide.skip_guide_step(),
            ShellEvent::GuideRepoint => features.guide.repoint_guide_step(),
            ShellEvent::GuideSelectMarker { index } => features.guide.select_marker(*index as usize),
            ShellEvent::GuideChooseInput { index } => features.guide.answer_guide_input(*index as usize),
            ShellEvent::GuideTakeOver => features.guide.take_over_guide(),
            ShellEvent::GuideStop => {
                features.guide.dismiss_if_active();
            }
            ShellEvent::RoutineRun | ShellEvent::RoutineSaveAndTry if !self.routine_available(true) => {}
            ShellEvent::RoutineRunLibrary { .. } | ShellEvent::RoutineRemove { .. }
                if !self.routine_available(false) => {}
            ShellEvent::RoutineStopRecording => {
                features.routines.cancel_recording_request();
                if !features.routines.is_recording() {
                    return true;
                }
                let routines = features.routines.clone();
                tokio::task::spawn_local(async move { routines.stop_recording_for_review().await });
            }
            ShellEvent::RoutineDiscard => features.routines.discard_pending_review(),
            ShellEvent::RoutineSave | ShellEvent::RoutineSaveAndTry => {
                features.routines.save_pending_routine(matches!(event, ShellEvent::RoutineSaveAndTry));
                self.inner.home.refresh_routines();
            }
            ShellEvent::RoutineRun => features.routines.run_pending_routine(),
            ShellEvent::RoutineEdit { name, parameterized, values } => {
                features.routines.edit(name, parameterized, values)
            }
            ShellEvent::RoutineToggleRecording => self.request_recording(),
            ShellEvent::RoutineRunLibrary { id } => features.routines.run_by_id(*id),
            ShellEvent::RoutineRemove { id } => {
                features.routines.remove(*id);
                self.inner.home.refresh_routines();
            }
            ShellEvent::PermDragBegan
            | ShellEvent::PermDragEnded { .. }
            | ShellEvent::PermReopenSettings
            | ShellEvent::PermRestart
            | ShellEvent::PermClose => {
                let Some(guide) = features.permission_guide.borrow().clone() else { return true };
                match event {
                    ShellEvent::PermDragBegan => guide.drag_began(),
                    ShellEvent::PermDragEnded { accepted } => guide.drag_ended(*accepted),
                    ShellEvent::PermReopenSettings => guide.reopen_settings(),
                    ShellEvent::PermRestart => guide.restart(),
                    _ => {
                        features.routines.cancel_recording_request();
                        guide.close();
                    }
                }
            }
            event => return self.route_onboarding(&features.onboarding, event),
        }
        true
    }

    fn route_onboarding(
        &self,
        onboarding: &crate::onboarding::coordinator::OnboardingCoordinator,
        event: &ShellEvent,
    ) -> bool {
        if let ShellEvent::RunOnboarding { force } = event {
            onboarding.run(*force);
            return true;
        }
        let Some(director) = onboarding.director() else {
            return matches!(event, ShellEvent::OnbStart { .. }) && {
                onboarding.run(true);
                true
            };
        };
        let interview = || onboarding.interview();
        match event {
            ShellEvent::OnbStart { resume } => director.start(*resume),
            ShellEvent::OnbSkip => director.skip(),
            ShellEvent::OnbAcceptName { name } => director.accept_name(name),
            ShellEvent::OnbBack => director.go_back(),
            ShellEvent::OnbClose => director.close(),
            ShellEvent::OnbChooseBrain { choosing } => director.set_choosing_brain(*choosing),
            ShellEvent::OnbGrant { pane } => {
                let Some(pane) = crate::permissions::grant_monitor::pane_from_raw(pane) else { return true };
                tokio::task::spawn_local(async move { director.grant(pane).await });
            }
            ShellEvent::OnbIntroduceAccess => {
                tokio::task::spawn_local(async move { director.introduce_access().await });
            }
            ShellEvent::OnbRefreshPermissions => {
                tokio::task::spawn_local(async move { director.refresh_permissions().await });
            }
            ShellEvent::OnbBeginFirstTask { goal } => onboarding.begin_first_task(Some(goal), ""),
            ShellEvent::IvConfirmPronunciation
            | ShellEvent::IvSayName
            | ShellEvent::IvAnswer { .. }
            | ShellEvent::IvChooseImport { .. }
            | ShellEvent::IvAllowImport { .. }
            | ShellEvent::IvCancelImport
            | ShellEvent::IvSuspendImport
            | ShellEvent::IvConfirmSummary
            | ShellEvent::IvCorrect { .. }
            | ShellEvent::IvDraft { .. }
            | ShellEvent::IvToggleNote { .. } => {
                let Some(model) = interview() else { return true };
                match event {
                    ShellEvent::IvConfirmPronunciation => model.confirm_pronunciation(),
                    ShellEvent::IvSayName => model.say_name(None),
                    ShellEvent::IvAnswer { text } => model.answer(text.as_deref()),
                    ShellEvent::IvChooseImport { service } => model.choose_import(*service),
                    ShellEvent::IvAllowImport { allowed } => model.allow_import(*allowed),
                    ShellEvent::IvCancelImport => model.cancel_import(),
                    ShellEvent::IvSuspendImport => model.suspend_import(),
                    ShellEvent::IvConfirmSummary => model.confirm_summary(),
                    ShellEvent::IvCorrect { text } => model.correct(text),
                    ShellEvent::IvDraft { text } => model.set_draft(text),
                    ShellEvent::IvToggleNote { id } => {
                        let kept = model.notes().iter().find(|note| note.id == *id).is_some_and(|note| note.kept);
                        model.set_note_kept(*id, !kept);
                    }
                    _ => {}
                }
            }
            _ => return false,
        }
        true
    }

    /// The shell asked to quit (window close, tray Quit, system shutdown).
    pub fn request_termination(&self) -> TerminateReply {
        self.maintenance().request_termination()
    }

    /// Routes one shell event. Returns false when no composed controller took it.
    pub fn handle(&self, event: ShellEvent) -> bool {
        match &event {
            ShellEvent::Quit => {
                if self.request_termination() == TerminateReply::Now {
                    self.inner.shell.quit();
                }
                true
            }
            ShellEvent::RequestCompleteErasure => {
                self.maintenance().request_complete_erasure();
                true
            }
            ShellEvent::OpenSettings { page } => {
                self.open_settings(
                    page.as_deref()
                        .map_or(crate::settings::SettingsPage::General, crate::settings::SettingsPage::from_stored),
                );
                true
            }
            ShellEvent::TaskPause | ShellEvent::TaskResume | ShellEvent::TaskStop => {
                let Some(core) = self.core() else { return false };
                match event {
                    ShellEvent::TaskPause => core.foreground.pause(),
                    ShellEvent::TaskResume => core.foreground.resume(),
                    _ => {
                        self.features_ref().routines.cancel_recording_request();
                        core.foreground.cancel();
                    }
                }
                true
            }
            ShellEvent::NotchAnswer { entry_id, answer } => {
                self.inner.notch.answer(*entry_id, answer.clone());
                true
            }
            ShellEvent::Dismiss => {
                self.dismiss();
                true
            }
            ShellEvent::Wake => {
                self.wake(true);
                true
            }
            event if self.interaction_ref().talk.handle(event) => true,
            event if self.route_notch(event) => true,
            event if self.route_shortcuts(event) => true,
            event if self.route_files(event) => true,
            event if self.route_remaining(event) => true,
            event if self.route_memory(event) => true,
            event if self.route_settings_pages(event) => true,
            event if self.route_voice_and_task(event) => true,
            event if self.route_settings(event) => true,
            event if self.route_feature(event) => true,
            ShellEvent::ShowWhatsNew => {
                self.inner.home.open_home(Some(Selection::WhatsNew));
                true
            }
            _ => self.inner.home.handle(&event),
        }
    }
}
