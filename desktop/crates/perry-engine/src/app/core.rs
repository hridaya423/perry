//! The task core of `AppSubsystems`: brain, agent coordinator, tool host, approval cards,
//! environment probe and the foreground task controller.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use perry_brain::model_types::ModelProvider;
use perry_brain::thread_store::ThreadStore;
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::PerryToolHost;
use perry_core::activity_log::ActivityLog;
use perry_core::keychain_store::KeychainStore;
use perry_core::transcript_store::TranscriptStore;
use perry_drivers::models::screen::ScreenDriverHealth;
use perry_guide::app_skill_library::AppSkillLibrary;
use perry_guide::intent_card::IntentCard;
use perry_guide::memory_store::{MemoryConfiguration, MemoryStore};
use perry_platform::image_codec::RustImageCodec;
use perry_runtimes::CancellationToken;
use perry_runtimes::do_supervisor::{ConfirmationRequest, Confirmer};
use tokio::sync::{mpsc, oneshot};

use crate::agent::approval::{Approver, ToolApprovalPresenter, serve};
use crate::agent::coordinator::{AgentCoordinator, ProviderSource};
use crate::agent::coordinator::{MemoryContext, PromptEnvironment, PromptEnvironmentSource};
use crate::agent::integration_adapter::AppIntegrationBackend;
use crate::agent::observations::AgentObservationStore;
use crate::agent::tool_host::{self, AppToolHostParts};
use crate::agent::tools::draw::{self, OverlayEdit};
use crate::agent::tools::ui::LocateTarget;
use crate::agent::worker_lease::ForegroundWorkerLease;
use crate::app::notifier::SystemNotifier;
use crate::app::subsystems::{EngineConfig, Platform};
use crate::brain::controller::{BrainController, BrainOptions};
use crate::brain::learner::ConversationLearner;
use crate::brain::local::brain::LocalBrain;
use crate::brain::local::downloader::ModelDownloader;
use crate::browser::devtools::ChromeDevTools;
use crate::browser::lane::BrowserLane;
use crate::integrations::catalog::RemoteIntegrationPermissionStore;
use crate::integrations::client::RemoteIntegrationClient;
use crate::integrations::oauth::OAuthCoordinator;
use crate::integrations::oauth_credentials::OAuthCredentialStore;
use crate::integrations::system_calendar::SystemCalendar;
use crate::notch::intent_card::IntentCardPresenter;
use crate::notch::presentation::NotchPresentation;
use crate::session::controller::SessionController;
use crate::shell::Shell;
use crate::tasks::environment::{EnvironmentProbe, ProbeServices};
use crate::tasks::finalizer::ExecutionFinalizer;
use crate::tasks::foreground::{ForegroundServices, ForegroundTaskController, Hooks};
use perry_brain::perrys::memory_files::MemoryFiles;
use perry_brain::perrys::perry_store::PerryStore;
use perry_brain::tools::integration_tools::IntegrationBackend;
use perry_guide::memory_store::MemoryRecord;
use uuid::Uuid;

pub struct Core {
    pub brain: BrainController,
    pub task_coordinator: Arc<perry_guide::task_coordinator::TaskCoordinator>,
    pub agent: AgentCoordinator,
    pub foreground: ForegroundTaskController,
    pub overlay: Rc<crate::overlay_cell::SharedOverlay>,
    pub memory: Arc<MemoryStore>,
    pub transcripts: Arc<Mutex<TranscriptStore>>,
    pub activity_log: Arc<Mutex<ActivityLog>>,
    pub intent_cards: Rc<IntentCardPresenter>,
    pub lease: Arc<ForegroundWorkerLease>,
    pub skills: Arc<AppSkillLibrary>,
    pub notifier: Arc<SystemNotifier>,
    pub host: Arc<PerryToolHost>,
    pub approver: Approver,
    pub observations: Arc<AgentObservationStore>,
    pub browser: Arc<BrowserLane>,
    pub threads: Arc<ThreadStore>,
    pub perrys: Option<Arc<PerryStore>>,
    pub oauth: Arc<OAuthCoordinator>,
    pub integration_client: Arc<RemoteIntegrationClient>,
    pub integration_permissions: RemoteIntegrationPermissionStore,
    pub integration_backend: Arc<AppIntegrationBackend>,
    pub learned: Option<mpsc::UnboundedReceiver<Learned>>,
    pub probe: Rc<EnvironmentProbe>,
    pub local: LocalBrain,
    pub spatial: Rc<RefCell<Option<crate::shortcuts::spatial_selection::SpatialSelectionController>>>,
}

/// What the conversation learner reports back to the main actor.
pub enum Learned {
    Remembered(Uuid, Vec<MemoryRecord>),
    Titled,
}

struct ConfirmationAsk {
    request: ConfirmationRequest,
    cancel: CancellationToken,
    reply: oneshot::Sender<bool>,
}

/// `InteractiveConfirmer`: the routine path's approval card, asked on the main actor.
struct NotchConfirmer {
    sender: mpsc::UnboundedSender<ConfirmationAsk>,
}

impl Confirmer for NotchConfirmer {
    fn request_confirmation<'a>(
        &'a self,
        request: &'a ConfirmationRequest,
        cancel: CancellationToken,
    ) -> perry_runtimes::BoxFuture<'a, bool> {
        let (reply, answer) = oneshot::channel();
        let sent = self.sender.send(ConfirmationAsk { request: request.clone(), cancel, reply }).is_ok();
        Box::pin(async move { sent && answer.await.unwrap_or(false) })
    }
}

fn confirmation_card(request: &ConfirmationRequest) -> IntentCard {
    let mut card =
        IntentCard::new(&request.action_summary, request.tier, request.target_summary.clone().unwrap_or_default());
    card.required_phrase = request.required_text.clone();
    card.approve_label = Some("Approve".into());
    card
}

async fn serve_confirmations(cards: Rc<IntentCardPresenter>, mut asks: mpsc::UnboundedReceiver<ConfirmationAsk>) {
    while let Some(ask) = asks.recv().await {
        let cards = cards.clone();
        tokio::task::spawn_local(async move {
            let approved = cards.present(ask.request.id, &confirmation_card(&ask.request), None, &ask.cancel).await;
            let _ = ask.reply.send(approved);
        });
    }
}

fn provider_source(brain: &BrainController, model: Option<Arc<dyn ModelProvider>>) -> ProviderSource {
    if let Some(model) = model {
        return Rc::new(move |_| futures::future::ready(Ok(model.clone())).boxed_local());
    }
    let brain = brain.clone();
    Rc::new(move |requirement| {
        let brain = brain.clone();
        async move { brain.route(requirement).await.map(|decision| decision.provider) }.boxed_local()
    })
}

fn memory_context(memory: Arc<MemoryStore>, support: Option<std::path::PathBuf>) -> MemoryContext {
    Rc::new(move |question| {
        let configuration = memory.current_configuration();
        let profile = support.as_ref().map(|support| MemoryFiles::new(support.join("memory")).prompt_block());
        let records = memory.prompt_context(None, question.as_deref(), 12);
        let text =
            [profile, records].into_iter().flatten().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n\n");
        futures::future::ready((configuration.enabled, (!text.is_empty()).then_some(text))).boxed_local()
    })
}

fn prompt_environment(
    permissions: Arc<dyn perry_platform::permissions::PermissionProbe>,
    backend: Arc<AppIntegrationBackend>,
) -> PromptEnvironmentSource {
    Rc::new(move || {
        let snapshot = perry_core::permission_probe::PermissionSnapshot::probe(permissions.as_ref());
        let backend = backend.clone();
        async move {
            let apps = backend.services().await.unwrap_or_default();
            PromptEnvironment {
                accessibility: snapshot.accessibility,
                screen_recording: snapshot.screen_recording.is_usable(),
                connected_apps: apps.into_iter().filter(|app| app.connected).map(|app| app.name).collect(),
            }
        }
        .boxed_local()
    })
}

#[derive(Default)]
struct LazyEmbedder(std::sync::OnceLock<Arc<dyn perry_platform::embedding::TextEmbedder>>);

impl perry_platform::embedding::TextEmbedder for LazyEmbedder {
    fn distance(&self, left: &str, right: &str) -> Option<f64> {
        self.0.get_or_init(perry_platform::embedding::default_embedder).distance(left, right)
    }
}

pub struct CoreParts<'a> {
    pub platform: &'a Platform,
    pub config: &'a EngineConfig,
    pub shell: Rc<dyn Shell>,
    pub session: Rc<RefCell<SessionController>>,
    pub notch: NotchPresentation,
    pub hooks: Hooks,
    /// The Perry tools' "open settings", sent from any thread to the main actor.
    pub open_settings: Option<perry_brain::tools::perry_tools::OpenSettings>,
}

pub fn build(parts: CoreParts<'_>) -> Core {
    let CoreParts { platform, config, shell, session, notch, hooks, open_settings } = parts;
    let support = config.support_directory.clone();
    let threads = Arc::new(ThreadStore::new(
        support.clone().unwrap_or_else(|| config.temporary_directory.clone()).join("Threads"),
    ));
    let perrys = support.as_ref().map(|support| Arc::new(PerryStore::new(support.join("perrys"))));
    let integration_keys = KeychainStore::new("dev.perry.integrations", platform.secrets.clone());
    let integration_permissions = RemoteIntegrationPermissionStore::new(platform.defaults.clone());
    let oauth = Arc::new(OAuthCoordinator::new(
        OAuthCredentialStore::new(integration_keys.clone()),
        platform.voice.auth.clone(),
        platform.urls.clone(),
    ));
    let integration_client =
        Arc::new(RemoteIntegrationClient::new(integration_keys, None, integration_permissions.clone()));
    let integration_backend = Arc::new(AppIntegrationBackend {
        client: integration_client.clone(),
        oauth: oauth.clone(),
        permission_store: integration_permissions.clone(),
        calendar: Arc::new(SystemCalendar::new(platform.calendar.clone())),
    });
    let keychain = KeychainStore::new("dev.perry.keys", platform.secrets.clone());
    let mut options = BrainOptions::new(platform.defaults.clone(), keychain);
    options.support_directory = support.clone();
    options.on_device_model = config.overrides.on_device_model.clone();
    options.resources = config.resources_directory.clone();
    options.helper = config
        .resources_directory
        .as_deref()
        .and_then(Path::parent)
        .map(|host| host.join(if cfg!(windows) { "perry-mcp.exe" } else { "perry-mcp" }))
        .filter(|helper| perry_platform::child_process::is_executable_file(helper));
    options.code_identity = Some(Arc::new(perry_platform::code_identity::SystemCodeIdentity));
    options.codex_installer = support
        .as_deref()
        .and_then(|data| crate::brain::runtime_install::RuntimeInstaller::codex(data, ModelDownloader::default()));
    let urls = platform.urls.clone();
    options.open_authentication_url = Arc::new(move |url| urls.open(url.as_str()).is_ok());
    let brain = BrainController::new(options);
    if let Some(directory) = support.clone() {
        brain.set_redaction_vaults(Some(Arc::new(perry_brain::privacy::redacting_provider::RedactionVaults::new(
            Arc::new(move || {
                let profile = MemoryFiles::new(directory.join("memory")).profile_field("Name");
                let spoken = perry_brain::talk::pronunciation::PronunciationStore::new(Some(&directory)).entries();
                profile.into_iter().chain(spoken.into_iter().map(|entry| entry.written)).collect()
            }),
        ))));
    }

    let overlay = crate::overlay_cell::SharedOverlay::shared();
    let (overlay_sink, mut overlay_edits) = mpsc::unbounded_channel::<OverlayEdit>();
    let edits_overlay = overlay.clone();
    tokio::task::spawn_local(async move {
        while let Some(edit) = overlay_edits.recv().await {
            draw::apply(&mut edits_overlay.borrow_mut(), edit);
        }
    });

    let lease = Arc::new(ForegroundWorkerLease::default());
    let observations = Arc::new(AgentObservationStore::default());
    let codec: Arc<dyn perry_platform::image_codec::ImageCodec> = Arc::new(RustImageCodec);
    let skills = Arc::new(AppSkillLibrary::new(support.clone(), platform.defaults.clone()));
    let browser = Arc::new(BrowserLane::new(ChromeDevTools::discovering(), Some(platform.workspace.clone())));
    let local_storage = support.clone().unwrap_or_else(|| config.temporary_directory.join("Perry"));
    let local = LocalBrain::with_source(
        LocalBrain::find_engine(config.resources_directory.as_deref(), &local_storage, ModelDownloader::default()),
        ModelDownloader::default(),
        local_storage.join("Models"),
        local_storage.join("bench.json"),
        platform.defaults.clone(),
    );
    let bundled = local.clone();
    brain.set_bundled_local(Arc::new(move || bundled.provider()));
    let clicker = Arc::new(local.clicker());
    let locate: LocateTarget = Arc::new(move |description, screenshot, window_size, accepts| {
        let clicker = clicker.clone();
        Box::pin(async move { clicker.locate(&description, &screenshot, window_size, Some(accepts)).await })
    });
    let tools = match config.overrides.tools.clone() {
        Some(tools) => PerryToolHost::new(tools),
        None => tool_host::make(AppToolHostParts {
            overlay: overlay_sink.clone(),
            workers: platform.workers.clone(),
            lease: lease.clone(),
            observations: observations.clone(),
            permissions: platform.permissions.clone(),
            workspace: platform.workspace.clone(),
            clipboard: platform.clipboard.clone(),
            accessibility: platform.accessibility.clone(),
            pdf: platform.pdf.clone(),
            codec: codec.clone(),
            skills: Some(skills.clone()),
            browser: browser.clone(),
            browser_opener: Some({
                let workspace = platform.workspace.clone();
                Arc::new(move |app: &perry_platform::workspace::AppRef, url: &str| workspace.open_url_in(app, url))
            }),
            launcher: Some(crate::agent::tools::app::installed_app_launcher(
                platform.workspace.clone(),
                crate::onboarding::installed_apps,
            )),
            support_directory: support.clone(),
            integration_backend: integration_backend.clone(),
            perry_store: perrys.as_deref().cloned(),
            locate: Some(locate),
            open_settings: open_settings.clone(),
        }),
    };

    let intent_cards = Rc::new(IntentCardPresenter::new(&notch, platform.workspace.clone(), shell));
    let (approver, approvals) = Approver::channel();
    tokio::task::spawn_local(serve(Rc::new(ToolApprovalPresenter::new(intent_cards.clone())), approvals));
    let (confirm_sender, confirmations) = mpsc::unbounded_channel();
    tokio::task::spawn_local(serve_confirmations(intent_cards.clone(), confirmations));

    let host = Arc::new(tools);
    let memory = Arc::new(MemoryStore::with_services(
        support.as_deref(),
        MemoryConfiguration::default(),
        Arc::new(perry_platform::StdFileSystem),
        Arc::new(LazyEmbedder::default()),
    ));
    let (learned_sender, learned) = mpsc::unbounded_channel();
    let learner = {
        let complete_brain = brain.clone();
        let remembered = learned_sender.clone();
        ConversationLearner::new(
            Arc::new(move |prompt| {
                let brain = complete_brain.clone();
                Box::pin(async move { brain.complete_on_device(&prompt).await })
            }),
            threads.clone(),
            memory.clone(),
            Arc::new(move |id, records| {
                let _ = remembered.send(Learned::Remembered(id, records));
            }),
            Arc::new(move || {
                let _ = learned_sender.send(Learned::Titled);
            }),
        )
    };
    let mut builder = AgentCoordinator::builder(
        provider_source(&brain, config.overrides.model_provider.clone()),
        host.clone(),
        threads.clone(),
        Arc::new(ToolConsentStore::new(support.clone())),
    )
    .approver(approver.clone())
    .observations(observations.clone())
    .workers(platform.workers.clone(), lease.clone())
    .browser(browser.clone())
    .memory_context(memory_context(memory.clone(), support.clone()))
    .prompt_environment(prompt_environment(platform.permissions.clone(), integration_backend.clone()))
    .on_turn_completed(Rc::new(move |id, question, answer| drop(learner.turn_completed(id, question, answer))));
    if let Some(perrys) = &perrys {
        builder = builder.perrys(perrys.clone());
    }
    if let Some(support) = &support {
        builder = builder.support_directory(support.clone());
    }
    let agent = builder.build();

    let transcripts = Arc::new(Mutex::new(TranscriptStore::new(support.as_deref())));
    let activity_log = Arc::new(Mutex::new(ActivityLog::new(support.as_deref())));
    let notifier = Arc::new(SystemNotifier::new(platform.notifier.clone()));
    let spatial: Rc<RefCell<Option<crate::shortcuts::spatial_selection::SpatialSelectionController>>> =
        Rc::new(RefCell::new(None));
    let spatial_reader = spatial.clone();
    let probe = Rc::new(EnvironmentProbe::new(ProbeServices {
        permissions: platform.permissions.clone(),
        workspace: platform.workspace.clone(),
        memory: memory.clone(),
        skills: skills.clone(),
        screen_health: config.overrides.screen_health.clone().unwrap_or_else(|| {
            Rc::new(|| {
                async { ScreenDriverHealth { ready: true, summary: "Screen control is ready.".into() } }.boxed_local()
            })
        }),
        integration_context: Rc::new(|| async { "No remote integrations are connected.".to_owned() }.boxed_local()),
        spatial_selection: Rc::new(move || spatial_reader.borrow().as_ref().and_then(|spatial| spatial.selection())),
        permission_snapshot_loader: config.overrides.permission_snapshot_loader.clone(),
        screen_context_loader: config.overrides.screen_context_loader.clone(),
    }));
    let observe_routine = crate::guide::tree_reader::routine_observer();
    let confirmer: Arc<dyn Confirmer> = Arc::new(NotchConfirmer { sender: confirm_sender });
    let task_coordinator =
        Arc::new(perry_guide::task_coordinator::TaskCoordinator::new(3, config.support_directory.as_deref()));
    let foreground = ForegroundTaskController::new(
        ForegroundServices {
            session: session.clone(),
            workers: platform.workers.clone(),
            probe: probe.clone(),
            remote_integrations: Some(crate::integrations::writes::RemoteIntegrationActionRuntime::new(
                integration_client.clone(),
                integration_permissions.clone(),
            )),
            activity_log: activity_log.clone(),
            finalizer: ExecutionFinalizer::new(transcripts.clone(), memory.clone(), notifier.clone()),
            overlay: overlay.clone(),
            notch,
            workspace_coordinator: Some(task_coordinator.clone()),
            worker_lease: lease.clone(),
            workspace_root: {
                let (defaults, home) = (platform.defaults.clone(), config.home_directory.clone());
                Arc::new(move || crate::preferences::workspace_scope_root(&*defaults, &home))
            },
            observe_routine,
            run_coding_task: None,
            supervisor_runtime: tokio::runtime::Handle::current(),
            finalization_barrier: None,
            confirmer: Some(confirmer),
            ask_user: None,
            typed_verifier: None,
        },
        hooks,
        agent.clone(),
    );
    Core {
        task_coordinator,
        local,
        probe,
        spatial,
        brain,
        agent,
        foreground,
        overlay,
        memory,
        transcripts,
        activity_log,
        intent_cards,
        lease,
        skills,
        notifier,
        host,
        approver,
        observations,
        browser,
        threads,
        perrys,
        oauth,
        integration_client,
        integration_permissions,
        integration_backend,
        learned: Some(learned),
    }
}
