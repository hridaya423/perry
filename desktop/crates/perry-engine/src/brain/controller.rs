//! `BrainController`: which brain answers, its sign-in and checks, and the router every request
//! goes through. Also the brain rows Settings and onboarding offer (`CloudBrainList`, `BrainBeat`).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use futures::FutureExt;
use futures::StreamExt;
use futures::future::{BoxFuture, Shared};
use perry_brain::brain_model_defaults::{BrainModelDefaults, catalog};
use perry_brain::cancel::{self, CancelToken};
use perry_brain::codex::account::{CodexAccountStatus, CodexLoginEvent};
use perry_brain::codex::process::{CodexAppServerConfiguration, CodexAppServerProcess};
use perry_brain::codex::provider::CodexAppServerProvider;
use perry_brain::error::BrainError;
use perry_brain::http::{HttpDataLoading, HttpLineStreaming};
use perry_brain::mcp::scope::McpScopeHost;
use perry_brain::model_types::{
    ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError,
    ModelProviderErrorKind, ModelRequest, ModelStopReason, ModelTier, ProviderId,
};
use perry_brain::privacy::redacting_provider::RedactionVaults;
use perry_brain::prompt::prompt_assembler::PromptAssembler;
use perry_brain::providers::acp_agent::{AcpAgent, AcpAgentProvider};
use perry_brain::providers::acp_registry::{AcpRegistry, AcpRegistryEntry, Availability};
use perry_brain::providers::apple_foundation_model::AppleFoundationModelProvider;
use perry_brain::providers::claude_code::ClaudeCodeProvider;
use perry_brain::providers::http_model_provider::{HttpModelProvider, HttpModelProviderOptions};
use perry_brain::providers::provider_preset::{ProviderPreset, Wire};
use perry_brain::router::local_server_discovery::{LocalModel, LocalServerDiscovery};
use perry_brain::router::model_capability_probe::{Check, ModelCapabilityProbe, ProbeResult};
use perry_brain::router::provider_router::{ProviderRouter, RouteDecision, RouteRequirement};
use perry_contract::state::brain::{
    Account, AcpAgentRow, AcpAvailabilityRow, AcpRegistryRow, AcpRegistryState, BrainSlice, CapabilityCheck,
    CapabilityResult, ChoiceSetup, CodexDownload, KeyedCheck, LocalModelRow, ModelCheck, ModelChoice, ModelProfileRow,
    ProfileModelsState, SetupState,
};
use perry_core::Date;
use perry_guide::app_skill_library::AppSkillLibrary;
use perry_guide::guide_plan::GuideError;
use perry_guide::runtime_ladder::RuntimeGuidePlanner;
use perry_platform::code_identity::{CodeIdentity, ExpectedIdentity};
use perry_platform::defaults::Defaults;
use perry_platform::image_codec::{Image, ImageCodec, RustImageCodec};
use perry_platform::on_device_model::OnDeviceModel;

use crate::brain::local::on_device::LocalBrainModel;
use url::Url;

use super::local::provider::LocalEngineProvider;
use super::profiles::{ModelProfile, ModelProfileStore};
use super::runtime_install::RuntimeInstaller;
use super::runtimes::{MODEL_CHOICES, RuntimeCatalog, codex_executable, resolved};
use crate::preferences;
use perry_runtimes::runtime_status::RuntimeAuthenticationStatus;

pub type ReadCredential = Arc<dyn Fn(&str) -> Result<Option<String>, BrainError> + Send + Sync>;
pub type SaveCredential = Arc<dyn Fn(&str, &str) -> Result<(), BrainError> + Send + Sync>;
pub type DeleteCredential = Arc<dyn Fn(&str) -> Result<(), BrainError> + Send + Sync>;
pub type DiscoverLocalModels = Arc<dyn Fn() -> BoxFuture<'static, Vec<LocalModel>> + Send + Sync>;
pub type CodexFactory = Arc<dyn Fn() -> Option<CodexAppServerProvider> + Send + Sync>;
const CODEX_MISSING: &str = "Perry’s bundled ChatGPT connection is missing. Reinstall Perry to restore it.";

pub type OpenUrl = Arc<dyn Fn(&Url) -> bool + Send + Sync>;
pub type BundledLocal = Arc<dyn Fn() -> Option<LocalEngineProvider> + Send + Sync>;
pub type LocateClaude = Arc<dyn Fn() -> Result<PathBuf, BrainError> + Send + Sync>;
pub type TrustClaude = Arc<dyn Fn(&Path) -> bool + Send + Sync>;
pub type Completion = Box<dyn FnOnce(bool) + Send>;

pub fn choice_raw(choice: ModelChoice) -> &'static str {
    match choice {
        ModelChoice::ChatGpt => "chatGPT",
        ModelChoice::ClaudeCode => "claudeCode",
        ModelChoice::Acp => "acp",
        ModelChoice::Direct => "direct",
        ModelChoice::Local => "local",
    }
}

pub fn choice_title(choice: ModelChoice) -> &'static str {
    match choice {
        ModelChoice::ChatGpt => "ChatGPT",
        ModelChoice::ClaudeCode => "Claude Code",
        ModelChoice::Acp => "Coding agent",
        ModelChoice::Direct => "API key",
        ModelChoice::Local if cfg!(target_os = "macos") => "On this Mac",
        ModelChoice::Local => "On this computer",
    }
}

fn choice_from_raw(raw: &str) -> Option<ModelChoice> {
    MODEL_CHOICES.into_iter().find(|choice| choice_raw(*choice) == raw)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalCheckState {
    Checking,
    Checked(LocalModel, ProbeResult),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileCheckState {
    Checking,
    Checked { model: String, result: ProbeResult },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub id: Option<&'static str>,
    pub title: &'static str,
}

pub const CLAUDE_CODE_MODELS: [ModelOption; 4] = [
    ModelOption { id: None, title: "Automatic" },
    ModelOption { id: Some("claude-haiku-5-5"), title: "Haiku 5.5" },
    ModelOption { id: Some("claude-sonnet-5-5"), title: "Sonnet 5.5" },
    ModelOption { id: Some("claude-opus-5-5"), title: "Opus 5.5" },
];

/// `BrainController.chatGPTModels`: Automatic, then the catalog's fast and deep models.
pub fn chat_gpt_models() -> Vec<(Option<String>, String)> {
    let codex = catalog::codex();
    vec![(None, "Automatic".into()), (Some(codex.fast.clone()), codex.fast), (Some(codex.deep.clone()), codex.deep)]
}

pub fn models(chosen: Option<String>, otherwise: BrainModelDefaults) -> BrainModelDefaults {
    chosen.map_or(otherwise, |model| BrainModelDefaults::new(model.clone(), model))
}

/// The Authenticode signer of Anthropic's Windows builds. Linux binaries carry no signature;
/// there Claude Code must match the SHA-256 Anthropic publishes for its version.
pub const ANTHROPIC_WINDOWS_SIGNER: &str = "Anthropic, PBC";

/// `RuntimeExecutableVerifier.isSignedByAnthropic`.
pub fn is_signed_by_anthropic(identity: Option<&dyn CodeIdentity>, executable: &Path) -> bool {
    if cfg!(target_os = "linux") {
        return perry_platform::claude_release::ClaudeReleases::system().verify_cached(&resolved(executable)).is_ok();
    }
    let Some(identity) = identity else { return false };
    if !cfg!(windows) {
        return false;
    }
    identity
        .verify(
            &resolved(executable),
            &ExpectedIdentity { signer: Some(ANTHROPIC_WINDOWS_SIGNER.into()), sha256: None },
        )
        .is_ok()
}

/// The resolved Claude Code file and its stamp, which changes when the file is replaced or
/// written to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ClaudeCheck {
    executable: Option<PathBuf>,
    stamp: Option<(u64, [i64; 6])>,
}

impl ClaudeCheck {
    fn of(executable: Option<PathBuf>) -> Self {
        let stamp = executable
            .as_deref()
            .and_then(|path| std::fs::metadata(path).ok())
            .map(|metadata| (metadata.len(), file_marker(&metadata)));
        Self { executable, stamp }
    }
}

#[cfg(unix)]
fn file_marker(metadata: &std::fs::Metadata) -> [i64; 6] {
    use std::os::unix::fs::MetadataExt;
    [
        metadata.dev() as i64,
        metadata.ino() as i64,
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec(),
    ]
}

#[cfg(windows)]
fn file_marker(metadata: &std::fs::Metadata) -> [i64; 6] {
    use std::os::windows::fs::MetadataExt;
    [metadata.creation_time() as i64, metadata.last_write_time() as i64, i64::from(metadata.file_attributes()), 0, 0, 0]
}

#[cfg(not(any(unix, windows)))]
fn file_marker(_: &std::fs::Metadata) -> [i64; 6] {
    [0; 6]
}

#[derive(Clone)]
struct Job {
    token: CancelToken,
    done: Shared<BoxFuture<'static, ()>>,
}

impl Job {
    fn spawn(future: impl std::future::Future<Output = ()> + Send + 'static) -> Self {
        let token = CancelToken::new();
        let scoped = token.clone();
        let handle = tokio::spawn(async move { scoped.scope(future).await });
        Self {
            token,
            done: async move {
                let _ = handle.await;
            }
            .boxed()
            .shared(),
        }
    }

    fn cancel(&self) {
        self.token.cancel();
    }

    async fn join(&self) {
        self.done.clone().await;
    }
}

#[derive(Clone, PartialEq)]
struct RoutingConfiguration {
    profile: Option<ModelProfile>,
    profile_key: Option<String>,
    profile_capabilities: Option<ModelCapabilities>,
    acp_agent: Option<AcpAgent>,
    local_models: Vec<LocalModel>,
    bundled_local_id: Option<ProviderId>,
    local_capabilities: Vec<(ProviderId, ModelCapabilities)>,
    apple_available: bool,
    preference: Vec<ProviderId>,
}

enum Lazy<T> {
    Unset,
    Set(Option<T>),
}

struct State {
    selected_model: ModelChoice,
    is_signing_in: bool,
    sign_in_error: Option<String>,
    profile_error: Option<String>,
    account: CodexAccountStatus,
    local_models: Vec<LocalModel>,
    local_checks: HashMap<ProviderId, LocalCheckState>,
    active_explanation: String,
    profiles: Vec<ModelProfile>,
    active_profile_id: Option<String>,
    profile_checks: HashMap<String, ProfileCheckState>,
    acp_agent: Option<AcpAgent>,
    setup_states: HashMap<ModelChoice, SetupState>,
    runtime_commands: Vec<perry_contract::state::brain::RuntimeCommandRow>,
    runtime_summary: String,
    setup_refresh: u64,
    discovery_id: u64,
    codex: Lazy<CodexAppServerProvider>,
    claude_code: Lazy<ClaudeCodeProvider>,
    claude_code_checked: Option<ClaudeCheck>,
    accepts_setup: bool,
    setup_generation: uuid::Uuid,
    login_cleanup_task: Option<Job>,
    login_task: Option<Job>,
    login_attempt: Option<uuid::Uuid>,
    login_id: Option<String>,
    cached_routing: Option<(RoutingConfiguration, Arc<ProviderRouter>)>,
    local_check_tasks: HashMap<ProviderId, Job>,
    profile_check_tasks: HashMap<String, Job>,
    tool_scopes: Option<Arc<dyn McpScopeHost>>,
    redaction_vaults: Option<Arc<RedactionVaults>>,
    bundled_local: BundledLocal,
    profile_keys: HashMap<String, bool>,
    profile_models: ProfileModelsState,
    models_generation: u64,
    registry_entries: Vec<AcpRegistryEntry>,
    acp_registry: AcpRegistryState,
}

/// What `BrainController` needs from the rest of the app. `new` fills in the shipped default
/// for each; tests and the composition root replace what they need.
#[derive(Clone)]
pub struct BrainOptions {
    pub read_credential: ReadCredential,
    pub save_credential: SaveCredential,
    pub delete_credential: DeleteCredential,
    pub transport: Arc<dyn HttpLineStreaming>,
    pub data_loader: Arc<dyn HttpDataLoading>,
    pub acp_search_paths: Vec<String>,
    pub defaults: Arc<dyn Defaults>,
    pub discover_local_models: Option<DiscoverLocalModels>,
    pub codex_factory: Option<CodexFactory>,
    pub open_authentication_url: OpenUrl,
    /// The system language model; `None` answers on-device requests with the bundled local brain.
    pub on_device_model: Option<Arc<dyn OnDeviceModel>>,
    pub code_identity: Option<Arc<dyn CodeIdentity>>,
    pub image_codec: Arc<dyn ImageCodec>,
    pub locate_claude: LocateClaude,
    /// `Bundle.main.url(forAuxiliaryExecutable: "perry-mcp")`.
    pub helper: Option<PathBuf>,
    /// Perry's resources (holds `CodexRuntime`) and its private support folder.
    pub resources: Option<PathBuf>,
    pub support_directory: Option<PathBuf>,
    /// Downloads the pinned Codex when ChatGPT is set up and no Codex is found.
    pub codex_installer: Option<RuntimeInstaller>,
    /// Whether a resolved Claude Code file is Anthropic's; `None` uses `is_signed_by_anthropic`
    /// with `code_identity`.
    pub trust_claude: Option<TrustClaude>,
}

impl BrainOptions {
    pub fn new(defaults: Arc<dyn Defaults>, keychain: perry_core::keychain_store::KeychainStore) -> Self {
        let read = keychain.clone();
        let save = keychain.clone();
        let delete = keychain;
        Self {
            read_credential: Arc::new(move |account| {
                read.read_checked(account).map_err(|error| BrainError::other(error.to_string()))
            }),
            save_credential: Arc::new(move |key, account| {
                save.save(key, account)
                    .map_err(|error| BrainError::other(crate::brain::profiles::api_key_failure(error, true)))
            }),
            delete_credential: Arc::new(move |account| {
                delete
                    .delete_checked(account)
                    .map_err(|error| BrainError::other(crate::brain::profiles::api_key_failure(error, false)))
            }),
            transport: Arc::new(perry_brain::http::ReqwestLineStreaming::shared()),
            data_loader: Arc::new(perry_brain::http::ReqwestLineStreaming::shared()),
            acp_search_paths: AcpAgent::search_paths(),
            defaults,
            discover_local_models: None,
            codex_factory: None,
            open_authentication_url: Arc::new(|_| false),
            on_device_model: None,
            code_identity: None,
            image_codec: Arc::new(RustImageCodec),
            locate_claude: Arc::new(|| {
                perry_runtimes::cli_runtime::standard_locator().map_err(|error| BrainError::other(error.to_string()))
            }),
            helper: None,
            resources: None,
            support_directory: None,
            codex_installer: None,
            trust_claude: None,
        }
    }
}

struct Inner {
    options: BrainOptions,
    on_device: Arc<dyn OnDeviceModel>,
    on_device_is_local: bool,
    codex_factory: CodexFactory,
    trust_claude: TrustClaude,
    codex_download: tokio::sync::watch::Sender<Option<CodexDownload>>,
    state: Mutex<State>,
}

#[derive(Clone)]
pub struct BrainController {
    inner: Arc<Inner>,
}

fn saved_choice(defaults: &dyn Defaults) -> ModelChoice {
    match defaults.object(preferences::MODEL_CHOICE.key) {
        None => ModelChoice::ChatGpt,
        Some(value) => value.as_str().and_then(choice_from_raw).unwrap_or(ModelChoice::Local),
    }
}

fn not_configured(provider: &str, message: &str) -> BrainError {
    BrainError::Provider(ModelProviderError::new(ModelProviderErrorKind::NotConfigured, provider, message))
}

impl BrainController {
    pub fn new(options: BrainOptions) -> Self {
        let codex_factory = options.codex_factory.clone().unwrap_or_else(|| {
            let defaults = options.defaults.clone();
            let resources = options.resources.clone();
            let support = options.support_directory.clone();
            Arc::new(move || Self::make_codex_provider(defaults.clone(), resources.as_deref(), support.as_deref()))
        });
        let trust_claude = options.trust_claude.clone().unwrap_or_else(|| {
            let identity = options.code_identity.clone();
            Arc::new(move |executable: &Path| is_signed_by_anthropic(identity.as_deref(), executable))
        });
        let defaults = options.defaults.clone();
        let store = ModelProfileStore::new(defaults.as_ref());
        let profiles = store.load();
        let active_profile_id = store.active_id();
        let acp_agent = preferences::ACP_AGENT
            .get(defaults.as_ref())
            .and_then(|value| serde_json::from_value::<AcpAgent>(value).ok());
        let state = State {
            selected_model: saved_choice(defaults.as_ref()),
            is_signing_in: false,
            sign_in_error: None,
            profile_error: None,
            account: CodexAccountStatus::Unknown,
            local_models: Vec::new(),
            local_checks: HashMap::new(),
            active_explanation: String::new(),
            profiles,
            active_profile_id,
            profile_checks: HashMap::new(),
            acp_agent,
            setup_states: MODEL_CHOICES.into_iter().map(|choice| (choice, SetupState::Unchecked)).collect(),
            setup_refresh: 0,
            discovery_id: 0,
            runtime_commands: Vec::new(),
            runtime_summary: String::new(),
            codex: Lazy::Unset,
            claude_code: Lazy::Unset,
            claude_code_checked: None,
            accepts_setup: true,
            setup_generation: uuid::Uuid::new_v4(),
            login_cleanup_task: None,
            login_task: None,
            login_attempt: None,
            login_id: None,
            cached_routing: None,
            local_check_tasks: HashMap::new(),
            profile_check_tasks: HashMap::new(),
            tool_scopes: None,
            redaction_vaults: None,
            bundled_local: Arc::new(|| None),
            profile_keys: HashMap::new(),
            profile_models: ProfileModelsState::default(),
            models_generation: 0,
            registry_entries: Vec::new(),
            acp_registry: AcpRegistryState::default(),
        };
        let inner = Arc::new_cyclic(|weak: &std::sync::Weak<Inner>| {
            let weak = weak.clone();
            let (on_device, on_device_is_local): (Arc<dyn OnDeviceModel>, bool) = match options.on_device_model.clone()
            {
                Some(model) => (model, false),
                None => (
                    Arc::new(LocalBrainModel::new(Arc::new(move || {
                        weak.upgrade().and_then(|inner| Self { inner }.bundled_local())
                    }))),
                    true,
                ),
            };
            Inner {
                options,
                on_device,
                on_device_is_local,
                codex_factory,
                trust_claude,
                codex_download: tokio::sync::watch::Sender::new(None),
                state: Mutex::new(state),
            }
        });
        Self { inner }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn defaults(&self) -> &dyn Defaults {
        self.inner.options.defaults.as_ref()
    }

    fn weak(&self) -> Weak<Inner> {
        Arc::downgrade(&self.inner)
    }

    fn upgrade(weak: &Weak<Inner>) -> Option<BrainController> {
        weak.upgrade().map(|inner| BrainController { inner })
    }

    fn codex_locked(&self, state: &mut State) -> Option<CodexAppServerProvider> {
        if let Lazy::Unset = state.codex {
            state.codex = Lazy::Set((self.inner.codex_factory)());
        }
        match &state.codex {
            Lazy::Set(codex) => codex.clone(),
            Lazy::Unset => None,
        }
    }

    fn codex(&self) -> Option<CodexAppServerProvider> {
        let mut state = self.state();
        self.codex_locked(&mut state)
    }

    /// Claude Code when the file it resolves to is Anthropic's. The check (a signature on Windows,
    /// a 365 MB hash on Linux) runs without the state lock and again only when the file changes,
    /// or on Linux while it is untrusted, since its published checksum may arrive later. A result
    /// for a file that changed during the check is dropped.
    fn claude_code(&self) -> Option<ClaudeCodeProvider> {
        let check = ClaudeCheck::of((self.inner.options.locate_claude)().ok().map(|path| resolved(&path)));
        if let Some(provider) = self.checked_claude_code(&check) {
            return provider;
        }
        let trusted = check.executable.as_deref().is_some_and(|executable| (self.inner.trust_claude)(executable));
        let mut state = self.state();
        if ClaudeCheck::of(check.executable.clone()) != check {
            return None;
        }
        let provider = check.executable.clone().filter(|_| trusted).map(|executable| {
            Self::claude_code_provider(
                executable,
                state.tool_scopes.clone(),
                self.inner.options.defaults.clone(),
                self.inner.options.helper.clone(),
            )
        });
        let was_trusted = matches!(&state.claude_code, Lazy::Set(Some(_)));
        if state.claude_code_checked.as_ref() != Some(&check) || was_trusted != provider.is_some() {
            state.cached_routing = None;
        }
        state.claude_code = Lazy::Set(provider.clone());
        state.claude_code_checked = Some(check);
        provider
    }

    fn checked_claude_code(&self, check: &ClaudeCheck) -> Option<Option<ClaudeCodeProvider>> {
        let state = self.state();
        let Lazy::Set(provider) = &state.claude_code else { return None };
        let settled = provider.is_some() || !cfg!(target_os = "linux");
        (settled && state.claude_code_checked.as_ref() == Some(check)).then(|| provider.clone())
    }

    pub fn model_choice(&self) -> ModelChoice {
        self.state().selected_model
    }

    pub fn set_model_choice(&self, choice: ModelChoice) {
        let mut state = self.state();
        self.set_model_choice_locked(&mut state, choice);
    }

    fn set_model_choice_locked(&self, state: &mut State, choice: ModelChoice) {
        if !state.accepts_setup {
            return;
        }
        state.selected_model = choice;
        if choice != ModelChoice::ClaudeCode {
            Self::drop_spare(state);
        }
        preferences::MODEL_CHOICE.set(self.defaults(), choice_raw(choice).to_owned());
    }

    fn drop_spare(state: &State) {
        if let Lazy::Set(Some(claude_code)) = &state.claude_code {
            claude_code.drop_spare();
        }
    }

    pub fn is_signing_in(&self) -> bool {
        self.state().is_signing_in
    }

    pub fn sign_in_error(&self) -> Option<String> {
        self.state().sign_in_error.clone()
    }

    pub fn account(&self) -> CodexAccountStatus {
        self.state().account.clone()
    }

    pub fn local_models(&self) -> Vec<LocalModel> {
        self.state().local_models.clone()
    }

    pub fn local_check(&self, id: &ProviderId) -> Option<LocalCheckState> {
        self.state().local_checks.get(id).cloned()
    }

    pub fn active_explanation(&self) -> String {
        self.state().active_explanation.clone()
    }

    pub fn profiles(&self) -> Vec<ModelProfile> {
        self.state().profiles.clone()
    }

    pub fn active_profile_id(&self) -> Option<String> {
        self.state().active_profile_id.clone()
    }

    pub fn profile_check(&self, id: &str) -> Option<ProfileCheckState> {
        self.state().profile_checks.get(id).cloned()
    }

    pub fn acp_agent(&self) -> Option<AcpAgent> {
        self.state().acp_agent.clone()
    }

    pub fn setup_states(&self) -> HashMap<ModelChoice, SetupState> {
        self.state().setup_states.clone()
    }

    pub fn set_tool_scopes(&self, scopes: Option<Arc<dyn McpScopeHost>>) {
        let mut state = self.state();
        state.tool_scopes = scopes;
        state.claude_code = Lazy::Unset;
        state.claude_code_checked = None;
        state.cached_routing = None;
    }

    pub fn set_redaction_vaults(&self, vaults: Option<Arc<RedactionVaults>>) {
        self.state().redaction_vaults = vaults;
    }

    pub fn set_bundled_local(&self, bundled: BundledLocal) {
        self.state().bundled_local = bundled;
    }

    fn bundled_local(&self) -> Option<LocalEngineProvider> {
        let bundled = self.state().bundled_local.clone();
        bundled()
    }

    pub fn set_acp_agent(&self, agent: AcpAgent) {
        let mut state = self.state();
        if !state.accepts_setup {
            return;
        }
        let Ok(value) = serde_json::to_value(&agent) else { return };
        preferences::ACP_AGENT.set(self.defaults(), Some(value));
        state.acp_agent = Some(agent);
        self.set_model_choice_locked(&mut state, ModelChoice::Acp);
    }

    fn acp_executable(agent: &AcpAgent) -> Option<PathBuf> {
        agent.executable(&AcpAgent::search_paths())
    }

    pub fn acp_agent_available(&self) -> bool {
        self.state().acp_agent.as_ref().and_then(Self::acp_executable).is_some()
    }

    pub fn has_saved_choice(&self) -> bool {
        self.defaults()
            .object(preferences::MODEL_CHOICE.key)
            .and_then(|value| value.as_str().map(str::to_owned))
            .is_some()
    }

    pub fn claude_code_available(&self) -> bool {
        self.claude_code().is_some()
    }

    pub fn claude_code_model(&self) -> Option<String> {
        preferences::CLAUDE_CODE_MODEL.get(self.defaults())
    }

    pub fn set_claude_code_model(&self, model: Option<String>) {
        preferences::CLAUDE_CODE_MODEL.set(self.defaults(), model);
    }

    pub fn chat_gpt_model(&self) -> Option<String> {
        preferences::CHAT_GPT_MODEL.get(self.defaults())
    }

    pub fn set_chat_gpt_model(&self, model: Option<String>) {
        preferences::CHAT_GPT_MODEL.set(self.defaults(), model);
    }

    /// Looks for the coding agents and shows what it found, unless a newer look started or
    /// setup stopped meanwhile: a slow sign-in check must not replace a fresher answer.
    pub async fn refresh_setup_states(&self, catalog: &RuntimeCatalog) {
        let started = {
            let mut state = self.state();
            state.setup_refresh += 1;
            (state.setup_refresh, state.setup_generation)
        };
        let snapshot = catalog.current_setup().await;
        let acp_installed = self.acp_agent_available();
        let mut state = self.state();
        if !state.accepts_setup || started != (state.setup_refresh, state.setup_generation) {
            return;
        }
        let email = match &state.account {
            CodexAccountStatus::SignedIn { email, .. } => Some(email.clone()),
            _ => None,
        };
        state.setup_states = snapshot.setup_states(email.as_deref(), acp_installed);
        let downloadable = self.inner.options.codex_installer.is_some()
            && codex_executable(
                self.inner.options.support_directory.as_deref(),
                self.inner.options.resources.as_deref(),
            )
            .is_err();
        if downloadable
            && matches!(
                state.setup_states.get(&ModelChoice::ChatGpt),
                Some(SetupState::NotInstalled | SetupState::Unchecked)
            )
        {
            state.setup_states.insert(ModelChoice::ChatGpt, SetupState::NeedsSignIn);
        }
        state.runtime_commands = snapshot
            .records
            .iter()
            .map(|record| perry_contract::state::brain::RuntimeCommandRow {
                name: record.name.clone(),
                status: record.status.clone(),
                ready: record.is_ready,
                sign_in_here: record.authenticates_in_app
                    && record.authentication != Some(RuntimeAuthenticationStatus::Authenticated),
                sign_in: record.sign_in_command.as_ref().map(|command| command.shell_text()),
                sign_out: record.sign_out_command.as_ref().map(|command| command.shell_text()),
            })
            .collect();
        state.runtime_summary = snapshot.summary.clone();
    }

    /// `RuntimeCatalog` (`App/RuntimeCatalog.swift`): the active profile's endpoint and key, and
    /// the coding agents Perry looks for, with Codex's private folder under `support_directory`.
    pub fn runtime_catalog(&self, support_directory: Option<&Path>, resources: PathBuf) -> RuntimeCatalog {
        let read = self.inner.options.read_credential.clone();
        let profile = self.active_profile();
        let read_direct_provider: super::runtimes::DirectProviderReader = Arc::new(move || {
            let Some(profile) = profile.clone() else { return Ok(None) };
            Ok(read(&profile.key_account)?.filter(|key| !key.is_empty()).map(|credential| {
                super::runtimes::ConfiguredDirectRuntime {
                    endpoint: perry_runtimes::byok_agent_endpoint::ByokAgentEndpoint::new(
                        profile.base_url,
                        profile.model,
                    ),
                    credential,
                }
            }))
        });
        let command_line_providers = super::runtimes::RuntimeCliDefinition::production(
            RuntimeCatalog::codex_runtime_home(support_directory),
            resources,
            self.inner.options.code_identity.clone(),
            support_directory.map(Path::to_path_buf),
        );
        RuntimeCatalog {
            setup_loader: None,
            inspector: super::runtimes::RuntimeInventoryInspector::new(read_direct_provider, command_line_providers),
        }
    }

    pub fn active_profile(&self) -> Option<ModelProfile> {
        Self::active_profile_locked(&self.state())
    }

    fn active_profile_locked(state: &State) -> Option<ModelProfile> {
        state
            .profiles
            .iter()
            .find(|profile| Some(&profile.id) == state.active_profile_id.as_ref())
            .or(state.profiles.first())
            .cloned()
    }

    pub fn reload_profiles(&self) {
        let store = ModelProfileStore::new(self.defaults());
        let profiles = store.load();
        let active = store.active_id();
        let mut state = self.state();
        state.profiles = profiles;
        state.active_profile_id = active;
        state.profile_keys.clear();
    }

    pub fn add_profile(&self, profile: ModelProfile, key: Option<&str>) -> Result<(), BrainError> {
        if !self.state().accepts_setup {
            return Ok(());
        }
        if let Some(key) = key.map(perry_core::text::trim).filter(|key| !key.is_empty())
            && let Err(error) = (self.inner.options.save_credential)(key, &profile.key_account)
        {
            self.state().profile_error = Some(error.to_string());
            return Err(error);
        }
        let id = profile.id.clone();
        {
            let mut state = self.state();
            state.profile_error = None;
            if key.is_some_and(|key| !perry_core::text::trim(key).is_empty()) {
                state.profile_keys.insert(profile.id.clone(), true);
            } else {
                state.profile_keys.remove(&profile.id);
            }
            state.profiles.retain(|existing| existing.id != profile.id);
            state.profiles.push(profile);
            ModelProfileStore::new(self.defaults()).save(&state.profiles);
        }
        self.set_active_profile(&id);
        Ok(())
    }

    pub fn remove_profile(&self, profile: &ModelProfile) -> Result<(), BrainError> {
        let shared = {
            let state = self.state();
            if !state.accepts_setup {
                return Ok(());
            }
            state.profiles.iter().any(|other| other.id != profile.id && other.key_account == profile.key_account)
        };
        if !shared && let Err(error) = (self.inner.options.delete_credential)(&profile.key_account) {
            self.state().profile_error = Some(error.to_string());
            return Err(error);
        }
        let mut state = self.state();
        state.profile_error = None;
        state.profiles.retain(|existing| existing.id != profile.id);
        let store = ModelProfileStore::new(self.defaults());
        store.save(&state.profiles);
        state.profile_checks.remove(&profile.id);
        state.profile_keys.remove(&profile.id);
        if state.active_profile_id.as_ref() == Some(&profile.id) {
            let first = state.profiles.first().map(|profile| profile.id.clone());
            store.set_active_id(first.clone());
            state.active_profile_id = first;
        }
        Ok(())
    }

    pub fn set_active_profile(&self, id: &str) {
        let mut state = self.state();
        if !state.accepts_setup || !state.profiles.iter().any(|profile| profile.id == id) {
            return;
        }
        ModelProfileStore::new(self.defaults()).set_active_id(Some(id.to_owned()));
        state.active_profile_id = Some(id.to_owned());
        self.set_model_choice_locked(&mut state, ModelChoice::Direct);
    }

    pub fn has_credential(&self, profile: &ModelProfile) -> bool {
        (self.inner.options.read_credential)(&profile.key_account).ok().flatten().is_some_and(|key| !key.is_empty())
    }

    pub fn refresh_profile_keys(&self) {
        let profiles = self.profiles();
        let keys = profiles.iter().map(|profile| (profile.id.clone(), self.has_credential(profile))).collect();
        self.state().profile_keys = keys;
    }

    pub async fn list_profile_models(&self, preset_id: &str, base_url: &str, key: &str) {
        let generation = {
            let mut state = self.state();
            if !state.accepts_setup {
                return;
            }
            state.models_generation += 1;
            state.profile_models = ProfileModelsState {
                preset_id: preset_id.to_owned(),
                base_url: base_url.to_owned(),
                loading: true,
                models: Vec::new(),
                error: None,
            };
            state.models_generation
        };
        let fetched = match Self::safe_endpoint(base_url) {
            None => None,
            Some(url) => {
                let preset = ProviderPreset::preset(preset_id).cloned().unwrap_or_else(ProviderPreset::custom);
                let loader = self.inner.options.data_loader.clone();
                let key = key.to_owned();
                tokio::spawn(async move { preset.list_models_with(loader.as_ref(), &url, Some(&key)).await })
                    .await
                    .ok()
                    .and_then(Result::ok)
            }
        };
        let mut state = self.state();
        if state.models_generation != generation {
            return;
        }
        state.profile_models.loading = false;
        match fetched {
            Some(models) if models.is_empty() => {
                state.profile_models.error = Some("The service sent no list. Type a brain ID instead.".into());
            }
            Some(models) => state.profile_models.models = models,
            None => state.profile_models.error = Some("Couldn’t load the list. Type a brain ID instead.".into()),
        }
    }

    fn safe_endpoint(text: &str) -> Option<Url> {
        let url = Url::parse(text.trim()).ok()?;
        url.host_str()?;
        perry_core::network_endpoint_policy::require_safe(url.as_str()).ok()?;
        Some(url)
    }

    pub async fn load_acp_registry(&self) {
        {
            let mut state = self.state();
            if !state.accepts_setup || state.acp_registry.loading {
                return;
            }
            state.acp_registry.loading = true;
            state.acp_registry.error = None;
        }
        let loader = self.inner.options.data_loader.clone();
        let fetched = tokio::spawn(async move { AcpRegistry::fetch(loader.as_ref()).await }).await;
        let mut state = self.state();
        state.acp_registry.loading = false;
        match fetched {
            Ok(Ok(entries)) => {
                state.acp_registry.entries = Some(self.registry_rows(&entries));
                state.registry_entries = entries;
            }
            _ => state.acp_registry.error = Some("Couldn’t load the list. Try again.".into()),
        }
    }

    pub async fn install_acp_agent(&self, id: &str) {
        let (entry, download) = {
            let mut state = self.state();
            if !state.accepts_setup || state.acp_registry.installing.is_some() {
                return;
            }
            let Some(entry) = state.registry_entries.iter().find(|entry| entry.id == id).cloned() else { return };
            let Availability::Download { archive, sha256, command, arguments, environment } =
                entry.availability(|tool| self.registry_launcher(tool))
            else {
                return;
            };
            let Some(root) = self.inner.options.support_directory.as_ref().map(|root| root.join("AcpAgents")) else {
                state.acp_registry.error = Some(format!("Couldn’t install {}. Try again.", entry.name));
                return;
            };
            state.acp_registry.installing = Some(id.to_owned());
            state.acp_registry.error = None;
            (entry, (archive, sha256, command, arguments, environment, root))
        };
        let loader = self.inner.options.data_loader.clone();
        let name = entry.name.clone();
        let installed = tokio::spawn(async move {
            let (archive, sha256, command, arguments, environment, root) = download;
            AcpRegistry::install(&entry, &archive, &sha256, &command, arguments, environment, &root, loader.as_ref())
                .await
        })
        .await;
        self.state().acp_registry.installing = None;
        match installed {
            Ok(Ok(agent)) => self.set_acp_agent(agent),
            _ => self.state().acp_registry.error = Some(format!("Couldn’t install {name}. Try again.")),
        }
    }

    fn registry_launcher(&self, tool: &str) -> Option<PathBuf> {
        AcpAgent::new(tool, tool, Vec::new()).executable(&self.inner.options.acp_search_paths)
    }

    fn registry_rows(&self, entries: &[AcpRegistryEntry]) -> Vec<AcpRegistryRow> {
        entries
            .iter()
            .map(|entry| AcpRegistryRow {
                id: entry.id.clone(),
                name: entry.name.clone(),
                summary: entry.summary.clone(),
                availability: match entry.availability(|tool| self.registry_launcher(tool)) {
                    Availability::Ready(agent) => AcpAvailabilityRow::Ready { agent: agent_row(&agent) },
                    Availability::Download { .. } => AcpAvailabilityRow::Download,
                    Availability::Unavailable(reason) => AcpAvailabilityRow::Unavailable { reason },
                },
            })
            .collect()
    }

    pub fn check_profile(&self, profile: &ModelProfile) {
        let mut state = self.state();
        if !state.accepts_setup || state.profile_check_tasks.contains_key(&profile.id) {
            return;
        }
        state.profile_checks.insert(profile.id.clone(), ProfileCheckState::Checking);
        let weak = self.weak();
        let profile = profile.clone();
        let id = profile.id.clone();
        let job = Job::spawn(async move {
            let Some(brain) = Self::upgrade(&weak) else { return };
            let outcome = async {
                let key = (brain.inner.options.read_credential)(&profile.key_account)?;
                brain
                    .state()
                    .profile_keys
                    .insert(profile.id.clone(), key.as_deref().is_some_and(|key| !key.is_empty()));
                let url = profile.url().ok_or_else(|| BrainError::other("unsupported URL"))?;
                let provider = profile.preset().make_provider(
                    profile.provider_id(),
                    profile.display_name(),
                    url,
                    key,
                    profile.models(),
                    ModelCapabilities::STREAMING | ModelCapabilities::VISION | ModelCapabilities::TOOLS,
                    brain.inner.options.transport.clone(),
                );
                let result = brain.probe(provider).await?;
                cancel::check()?;
                Ok::<_, BrainError>(result)
            }
            .await;
            let mut state = brain.state();
            state.profile_check_tasks.remove(&profile.id);
            match outcome {
                Ok(result) => {
                    if state.profiles.contains(&profile) {
                        state.profile_checks.insert(
                            profile.id.clone(),
                            ProfileCheckState::Checked { model: profile.model.clone(), result },
                        );
                    } else {
                        state.profile_checks.remove(&profile.id);
                    }
                }
                Err(BrainError::Cancelled) => {
                    state.profile_checks.remove(&profile.id);
                }
                Err(error) => {
                    state.profile_checks.insert(profile.id.clone(), ProfileCheckState::Failed(error.to_string()));
                }
            }
        });
        state.profile_check_tasks.insert(id, job);
    }

    async fn probe(&self, provider: Arc<dyn ModelProvider>) -> Result<ProbeResult, BrainError> {
        let (png, digits) = self.probe_image()?;
        ModelCapabilityProbe::new(provider, Duration::from_secs(60)).run(&png, &digits).await
    }

    /// A white 640 by 180 picture with six random black digits, as the Mac draws with AppKit.
    fn probe_image(&self) -> Result<(Vec<u8>, String), BrainError> {
        let value = (uuid::Uuid::new_v4().as_u128() % 900_000) as u32 + 100_000;
        let digits = value.to_string();
        let png = self
            .inner
            .options
            .image_codec
            .encode_png(&digit_image(&digits))
            .ok_or_else(|| BrainError::other("The file couldn’t be saved."))?;
        Ok((png, digits))
    }

    pub async fn refresh(&self) {
        self.refresh_with(|| {}).await;
    }

    pub(crate) async fn refresh_with(&self, publish: impl FnOnce()) {
        let id = {
            let mut state = self.state();
            if !state.accepts_setup {
                return;
            }
            state.discovery_id += 1;
            (state.discovery_id, state.setup_generation)
        };
        let current = |state: &State| {
            state.accepts_setup && (state.discovery_id, state.setup_generation) == id && !cancel::is_cancelled()
        };
        let discovered = if let Some(discover) = &self.inner.options.discover_local_models {
            discover().await
        } else {
            LocalServerDiscovery::default()
                .discover_with(|models| {
                    let mut state = self.state();
                    if current(&state) && state.local_models.is_empty() && !models.is_empty() {
                        state.local_models = models.to_vec();
                        drop(state);
                        publish();
                    }
                })
                .await
        };
        let codex = {
            let mut state = self.state();
            if !current(&state) {
                return;
            }
            state.local_models = discovered;
            let models = state.local_models.clone();
            state.local_checks.retain(|id, check| {
                if !models.iter().any(|model| model.id() == *id) {
                    return false;
                }
                if let LocalCheckState::Checked(model, _) = check {
                    return models.contains(model);
                }
                true
            });
            if state.selected_model != ModelChoice::ChatGpt {
                return;
            }
            self.codex_locked(&mut state)
        };
        let status = match codex {
            Some(codex) => codex.account.status().await,
            None => CodexAccountStatus::Unknown,
        };
        let mut state = self.state();
        if !current(&state) {
            return;
        }
        state.account = status;
    }

    pub fn check_local_model(&self, model: &LocalModel) {
        let mut state = self.state();
        if !state.accepts_setup
            || !state.local_models.contains(model)
            || state.local_check_tasks.contains_key(&model.id())
        {
            return;
        }
        state.local_checks.insert(model.id(), LocalCheckState::Checking);
        let weak = self.weak();
        let model = model.clone();
        let id = model.id();
        let job = Job::spawn(async move {
            let Some(brain) = Self::upgrade(&weak) else { return };
            let provider = brain.local_provider(
                &model,
                ModelCapabilities::STREAMING | ModelCapabilities::VISION | ModelCapabilities::TOOLS,
            );
            let outcome = async {
                let result = brain.probe(provider).await?;
                cancel::check()?;
                Ok::<_, BrainError>(result)
            }
            .await;
            let mut state = brain.state();
            state.local_check_tasks.remove(&model.id());
            match outcome {
                Ok(result) => {
                    if state.local_models.contains(&model) {
                        state.local_checks.insert(model.id(), LocalCheckState::Checked(model.clone(), result));
                    } else {
                        state.local_checks.remove(&model.id());
                    }
                }
                Err(BrainError::Cancelled) => {
                    state.local_checks.remove(&model.id());
                }
                Err(error) => {
                    state.local_checks.insert(model.id(), LocalCheckState::Failed(error.to_string()));
                }
            }
        });
        state.local_check_tasks.insert(id, job);
    }

    pub fn cancel_local_check(&self, model: &LocalModel) {
        if let Some(job) = self.state().local_check_tasks.get(&model.id()) {
            job.cancel();
        }
    }

    pub fn close_admission(&self) {
        {
            let mut state = self.state();
            state.accepts_setup = false;
            state.setup_generation = uuid::Uuid::new_v4();
            Self::drop_spare(&state);
        }
        self.cancel_sign_in();
        let state = self.state();
        for job in state.local_check_tasks.values().chain(state.profile_check_tasks.values()) {
            job.cancel();
        }
    }

    pub fn reload_preferences(&self) {
        self.state().selected_model = saved_choice(self.defaults());
        self.reload_profiles();
    }

    fn apple(&self) -> AppleFoundationModelProvider {
        AppleFoundationModelProvider::new(self.inner.on_device.clone())
    }

    pub fn on_device_route_available(&self) -> bool {
        if self.bundled_local().is_some() || self.apple().is_available() {
            return true;
        }
        self.state()
            .local_checks
            .values()
            .any(|check| matches!(check, LocalCheckState::Checked(_, result) if result.text == Check::Passed))
    }

    pub fn local_task_capable(&self) -> bool {
        self.bundled_local().is_some()
            || self.state().local_checks.values().any(|check| {
                matches!(check, LocalCheckState::Checked(_, result)
                    if result.text == Check::Passed && result.capabilities().contains(ModelCapabilities::TOOLS))
            })
    }

    pub fn reopen_admission(&self) {
        let mut state = self.state();
        if matches!(state.codex, Lazy::Set(None)) {
            state.codex = Lazy::Set((self.inner.codex_factory)());
        }
        state.accepts_setup = true;
    }

    pub async fn stop_setup(&self) {
        self.close_admission();
        let (jobs, codex) = {
            let mut state = self.state();
            let jobs: Vec<Job> =
                state.local_check_tasks.values().chain(state.profile_check_tasks.values()).cloned().collect();
            (jobs, self.codex_locked(&mut state))
        };
        if let Some(codex) = codex {
            codex.shutdown().await;
        }
        let cleanup = self.state().login_cleanup_task.clone();
        if let Some(cleanup) = cleanup {
            cleanup.join().await;
        }
        self.state().login_cleanup_task = None;
        for job in jobs {
            job.join().await;
        }
        let mut state = self.state();
        state.codex = Lazy::Set(None);
        state.cached_routing = None;
        state.account = CodexAccountStatus::Unknown;
        state.local_models.clear();
        state.local_checks.clear();
        state.profile_checks.clear();
        state.sign_in_error = None;
        state.active_explanation.clear();
    }

    pub fn router(
        &self,
        preference: &[ProviderId],
        scope: Option<ModelChoice>,
    ) -> Result<Arc<ProviderRouter>, BrainError> {
        let (profile, acp_agent, local_models, local_checks, profile_capabilities) = {
            let state = self.state();
            if !state.accepts_setup {
                return Err(BrainError::Cancelled);
            }
            let uses_direct = scope.is_none() || scope == Some(ModelChoice::Direct);
            let profile = if uses_direct { Self::active_profile_locked(&state) } else { None };
            let profile_capabilities =
                profile.as_ref().and_then(|profile| match state.profile_checks.get(&profile.id) {
                    Some(ProfileCheckState::Checked { model, result })
                        if *model == profile.model && result.text == Check::Passed =>
                    {
                        Some(result.capabilities())
                    }
                    _ => None,
                });
            let acp_agent =
                if scope.is_none() || scope == Some(ModelChoice::Acp) { state.acp_agent.clone() } else { None };
            (profile, acp_agent, state.local_models.clone(), state.local_checks.clone(), profile_capabilities)
        };
        let bundled = self.bundled_local();
        let profile_key = match &profile {
            Some(profile) => (self.inner.options.read_credential)(&profile.key_account)?,
            None => None,
        };
        let mut local_capabilities: Vec<(ProviderId, ModelCapabilities)> = local_checks
            .iter()
            .filter_map(|(id, check)| match check {
                LocalCheckState::Checked(_, result) if result.text == Check::Passed => {
                    Some((id.clone(), result.capabilities()))
                }
                _ => None,
            })
            .collect();
        local_capabilities.sort_by(|a, b| a.0.cmp(&b.0));
        let configuration = RoutingConfiguration {
            profile,
            profile_key,
            profile_capabilities,
            acp_agent,
            local_models,
            bundled_local_id: bundled.as_ref().map(|provider| provider.id()),
            local_capabilities,
            apple_available: !self.inner.on_device_is_local && self.apple().is_available(),
            preference: preference.to_vec(),
        };
        if let Some((cached, router)) = &self.state().cached_routing
            && *cached == configuration
        {
            return Ok(router.clone());
        }
        let mut providers: Vec<Arc<dyn ModelProvider>> = Vec::new();
        if let Some(bundled) = bundled {
            providers.push(Arc::new(bundled));
        }
        providers.extend(self.providers(&configuration));
        let router = Arc::new(ProviderRouter::new(providers, preference.to_vec(), Arc::new(Date::now)));
        self.state().cached_routing = Some((configuration, router.clone()));
        Ok(router)
    }

    pub async fn route(&self, requirement: RouteRequirement) -> Result<RouteDecision, BrainError> {
        let choice = self.model_choice();
        let mut requirement = requirement;
        match choice {
            ModelChoice::ChatGpt => {
                if self.account() == CodexAccountStatus::SignedOut {
                    return Err(not_configured(ProviderId::CODEX, PromptAssembler::NO_BRAIN_ANSWER));
                }
                requirement.provider_id = Some(ProviderId::new(ProviderId::CODEX));
            }
            ModelChoice::Acp => {
                let agent = self.acp_agent().filter(|agent| Self::acp_executable(agent).is_some());
                let Some(agent) = agent else {
                    return Err(not_configured("settings", "Choose an installed coding agent in Settings > Brain."));
                };
                requirement.provider_id = Some(ProviderId::new(format!("acp.{}", agent.id)));
            }
            ModelChoice::ClaudeCode => {
                if !self.claude_code_available() {
                    return Err(not_configured(
                        ProviderId::CLAUDE_CODE,
                        "Install Claude Code and sign in with `claude`, then choose it again in Settings.",
                    ));
                }
                requirement.provider_id = Some(ProviderId::new(ProviderId::CLAUDE_CODE));
            }
            ModelChoice::Direct => {
                let Some(profile) = self.active_profile() else {
                    return Err(not_configured("settings", "Add your API key and choose a brain in Settings > Brain."));
                };
                requirement.provider_id = Some(profile.provider_id());
            }
            ModelChoice::Local => {
                requirement.provider_id = None;
                requirement.capabilities.insert(ModelCapabilities::LOCAL);
            }
        }
        let decision = match self.router(&[], Some(choice))?.route(&requirement) {
            Err(_)
                if choice == ModelChoice::ChatGpt && !matches!(self.account(), CodexAccountStatus::SignedIn { .. }) =>
            {
                return Err(not_configured(ProviderId::CODEX, PromptAssembler::NO_BRAIN_ANSWER));
            }
            routed => routed?,
        };
        let vaults = {
            let mut state = self.state();
            state.active_explanation = decision.explanation.clone();
            state.redaction_vaults.clone()
        };
        match vaults {
            Some(vaults) if preferences::HIDE_PERSONAL_DETAILS.get(self.defaults()) => {
                Ok(decision.hiding_personal_details(&vaults))
            }
            _ => Ok(decision),
        }
    }

    pub async fn complete_on_device(&self, prompt: &str) -> Result<String, BrainError> {
        let apple = self.apple();
        if apple.is_available() {
            return apple.respond(prompt, None).await;
        }
        self.complete_text(prompt).await
    }

    pub async fn complete_text(&self, prompt: &str) -> Result<String, BrainError> {
        let decision = self.route(RouteRequirement::new(ModelCapabilities::NONE, ModelTier::Fast, None)).await?;
        let mut events =
            decision.provider.stream(ModelRequest::new(vec![ModelMessage::user_text(prompt)]).tier(ModelTier::Fast));
        let mut text = String::new();
        while let Some(event) = events.next().await {
            let event = event?;
            cancel::check()?;
            if let ModelEvent::TextDelta(delta) = event {
                text += &delta;
            }
        }
        cancel::check()?;
        let trimmed = perry_core::text::trim(&text);
        if trimmed.is_empty() {
            return Err(BrainError::Provider(ModelProviderError::new(
                ModelProviderErrorKind::Malformed,
                decision.provider.id(),
                "The brain sent an empty answer. Try again.",
            )));
        }
        Ok(trimmed.to_owned())
    }

    /// `makeGuidePlanner`. `prepare_request` may add conversation context to each request.
    pub fn make_guide_planner(
        &self,
        storage_directory: Option<PathBuf>,
        prepare_request: Option<PrepareRequest>,
    ) -> RuntimeGuidePlanner {
        self.make_guide_planner_with(storage_directory, prepare_request, None)
    }

    /// The guide planner, answering through `provider` instead of the brain's route when one is given.
    pub fn make_guide_planner_with(
        &self,
        storage_directory: Option<PathBuf>,
        prepare_request: Option<PrepareRequest>,
        provider: Option<Arc<dyn ModelProvider>>,
    ) -> RuntimeGuidePlanner {
        let weak = self.weak();
        let complete = Arc::new(move |prompt: String, screenshot: Option<(Vec<u8>, String)>| {
            let weak = weak.clone();
            let prepare_request = prepare_request.clone();
            let provider = provider.clone();
            Box::pin(async move {
                let Some(brain) = Self::upgrade(&weak) else {
                    return Err(GuideError::other(BrainError::Provider(ModelProviderError::new(
                        ModelProviderErrorKind::Unavailable,
                        "guide",
                        "Perry is shutting down.",
                    ))));
                };
                brain.guide_complete(prompt, screenshot, prepare_request, provider).await.map_err(|error| match error {
                    BrainError::Cancelled => GuideError::Cancelled,
                    other => GuideError::other(other),
                })
            }) as BoxFuture<'static, Result<String, GuideError>>
        });
        let library = AppSkillLibrary::new(storage_directory, self.inner.options.defaults.clone());
        RuntimeGuidePlanner::new(complete, library)
    }

    async fn guide_complete(
        &self,
        prompt: String,
        screenshot: Option<(Vec<u8>, String)>,
        prepare_request: Option<PrepareRequest>,
        provider: Option<Arc<dyn ModelProvider>>,
    ) -> Result<String, BrainError> {
        cancel::check()?;
        let selected = match provider {
            Some(provider) => provider,
            None => {
                self.route(RouteRequirement::new(
                    ModelCapabilities::VISION | ModelCapabilities::STREAMING,
                    ModelTier::Deep,
                    None,
                ))
                .await?
                .provider
            }
        };
        let mut parts = vec![ModelContentPart::text(prompt)];
        if let Some((data, mime_type)) = screenshot {
            parts.push(ModelContentPart::image(data, mime_type));
        }
        let capacity = selected.context_window(ModelTier::Deep).await?;
        cancel::check()?;
        let mut request = ModelRequest::new(vec![ModelMessage::User(parts)])
            .system("Return the requested Guide JSON only. Guide explains actions for the user to perform; do not perform actions or call tools.")
            .tier(ModelTier::Deep)
            .max_output_tokens(2048);
        if let Some(prepare) = prepare_request {
            request = prepare(selected.clone(), request).await?;
        }
        let request = request.reserving_output(capacity)?;
        let mut events = selected.stream(request);
        let mut text = String::new();
        let mut completed = false;
        let malformed = |message: &str| {
            BrainError::Provider(ModelProviderError::new(ModelProviderErrorKind::Malformed, selected.id(), message))
        };
        while let Some(event) = events.next().await {
            let event = event?;
            cancel::check()?;
            match event {
                ModelEvent::TextDelta(delta) => {
                    text += &delta;
                    if text.len() > 65_536 {
                        return Err(malformed("The guide answer was too long. Try a more specific question."));
                    }
                }
                ModelEvent::Done(ModelStopReason::EndTurn) => completed = true,
                ModelEvent::Done(_) | ModelEvent::ToolCall(_) => {
                    return Err(malformed("The brain didn’t finish the guide. Try again."));
                }
                ModelEvent::Usage { .. } => {}
            }
        }
        cancel::check()?;
        if !completed {
            return Err(malformed("The Guide response ended before completion. Try again."));
        }
        Ok(text)
    }

    pub fn sign_in_with_chat_gpt(&self, on_completion: Completion) {
        let mut state = self.state();
        if !state.accepts_setup || state.is_signing_in {
            return;
        }
        let codex = self.codex_locked(&mut state);
        let installer = self.inner.options.codex_installer.clone();
        if codex.is_none() && installer.is_none() {
            state.sign_in_error = Some(CODEX_MISSING.into());
            drop(state);
            on_completion(false);
            return;
        }
        state.is_signing_in = true;
        state.sign_in_error = None;
        let attempt = uuid::Uuid::new_v4();
        state.login_attempt = Some(attempt);
        let previous_cleanup = state.login_cleanup_task.clone();
        let weak = self.weak();
        state.login_task = Some(Job::spawn(async move {
            let Some(brain) = Self::upgrade(&weak) else { return };
            let codex = match (codex, installer) {
                (Some(codex), _) => Some(codex),
                (None, Some(installer)) => brain.install_codex(installer, attempt).await,
                (None, None) => None,
            };
            match codex {
                Some(codex) => brain.sign_in_body(codex, attempt, previous_cleanup, on_completion).await,
                None => on_completion(false),
            }
            let mut state = brain.state();
            if state.login_attempt == Some(attempt) {
                state.is_signing_in = false;
                state.login_task = None;
                state.login_id = None;
                brain.inner.codex_download.send_replace(None);
            }
        }));
    }

    /// Downloads the pinned Codex, then makes the ChatGPT provider from it.
    async fn install_codex(&self, installer: RuntimeInstaller, attempt: uuid::Uuid) -> Option<CodexAppServerProvider> {
        let download = &self.inner.codex_download;
        // A cancelled or replaced attempt must not put progress back after it was cleared.
        let publish = |next: CodexDownload| {
            let state = self.state();
            if state.login_attempt != Some(attempt) {
                return;
            }
            download.send_if_modified(|current| {
                let step = |stage: &CodexDownload| match stage {
                    CodexDownload::Downloading { received, total } if *total > 0 => received * 100 / total,
                    CodexDownload::Downloading { .. } => -1,
                    CodexDownload::Unpacking | CodexDownload::Starting => 100,
                };
                let changed = current.as_ref().map(step) != Some(step(&next));
                if changed {
                    *current = Some(next);
                }
                changed
            });
        };
        publish(CodexDownload::Downloading { received: 0, total: 0 });
        let installed = tokio::select! {
            installed = installer.install(|received, total| {
                publish(if total > 0 && received >= total {
                    CodexDownload::Unpacking
                } else {
                    CodexDownload::Downloading { received, total }
                });
            }) => installed,
            _ = cancel::cancelled() => return None,
        };
        let mut state = self.state();
        if state.login_attempt != Some(attempt) {
            return None;
        }
        download.send_replace(installed.is_ok().then_some(CodexDownload::Starting));
        match installed {
            Ok(_) => {
                state.codex = Lazy::Unset;
                state.cached_routing = None;
                let codex = self.codex_locked(&mut state);
                if codex.is_none() {
                    state.sign_in_error = Some(CODEX_MISSING.into());
                }
                codex
            }
            Err(error) => {
                state.sign_in_error =
                    Some(format!("{} Choose Connect ChatGPT to try again.", error.message("ChatGPT connection")));
                None
            }
        }
    }

    async fn sign_in_body(
        &self,
        codex: CodexAppServerProvider,
        attempt: uuid::Uuid,
        previous_cleanup: Option<Job>,
        on_completion: Completion,
    ) {
        let mut completion = Some(on_completion);
        let mut complete = |ok: bool| {
            if let Some(completion) = completion.take() {
                completion(ok);
            }
        };
        let current = |brain: &Self| brain.state().login_attempt == Some(attempt);
        let result: Result<(), BrainError> = async {
            if let Some(cleanup) = previous_cleanup {
                cleanup.join().await;
            }
            cancel::check()?;
            if !current(self) {
                return Ok(());
            }
            let mut events = codex.account.login_events().await?;
            let session = codex.account.sign_in().await?;
            if !current(self) || cancel::is_cancelled() {
                codex.account.cancel_sign_in(&session.id).await?;
                return Ok(());
            }
            self.state().login_id = Some(session.id.clone());
            self.inner.codex_download.send_replace(None);
            if !(self.inner.options.open_authentication_url)(&session.url) {
                codex.account.cancel_sign_in(&session.id).await?;
                return Err(BrainError::Provider(ModelProviderError::new(
                    ModelProviderErrorKind::Unavailable,
                    ProviderId::CODEX,
                    "Couldn’t open your browser. Try again.",
                )));
            }
            loop {
                let event = tokio::select! {
                    event = events.next() => event,
                    _ = cancel::cancelled() => None,
                };
                let Some(event) = event else { break };
                cancel::check()?;
                let Ok(CodexLoginEvent::Completed { success, login_id, error }) = event else { continue };
                if login_id.as_deref() != Some(session.id.as_str()) {
                    continue;
                }
                if !success {
                    self.state().sign_in_error =
                        Some(error.unwrap_or_else(|| "Sign-in wasn’t completed. Try again when you’re ready.".into()));
                    complete(false);
                    return Ok(());
                }
                self.refresh().await;
                if !current(self) || cancel::is_cancelled() {
                    return Ok(());
                }
                if matches!(self.account(), CodexAccountStatus::SignedIn { .. }) {
                    complete(true);
                } else {
                    self.state().sign_in_error =
                        Some("Sign-in completed, but Perry couldn’t verify the account. Try again.".into());
                    complete(false);
                }
                return Ok(());
            }
            if !current(self) {
                return Ok(());
            }
            self.state().sign_in_error = Some("The sign-in connection closed. Try again.".into());
            complete(false);
            Ok(())
        }
        .await;
        match result {
            Ok(()) => {}
            Err(BrainError::Cancelled) => {
                if current(self) {
                    complete(false);
                }
            }
            Err(error) => {
                if current(self) {
                    self.state().sign_in_error = Some(error.to_string());
                    complete(false);
                }
            }
        }
    }

    /// Changes to the Codex download Connect ChatGPT runs before sign-in.
    pub fn subscribe_codex_download(&self) -> tokio::sync::watch::Receiver<Option<CodexDownload>> {
        self.inner.codex_download.subscribe()
    }

    /// Waits for the sign-in started last to end, so its outcome can be shown.
    pub async fn sign_in_settled(&self) {
        let task = self.state().login_task.clone();
        if let Some(task) = task {
            task.join().await;
        }
    }

    pub fn cancel_sign_in(&self) {
        let mut state = self.state();
        state.login_attempt = None;
        self.inner.codex_download.send_replace(None);
        let cancelled_login = state.login_task.take();
        if let Some(login) = &cancelled_login {
            login.cancel();
        }
        let previous_cleanup = state.login_cleanup_task.clone();
        let cancelled_id = state.login_id.take();
        let provider = if cancelled_id.is_some() { self.codex_locked(&mut state) } else { None };
        let generation = state.setup_generation;
        let weak = self.weak();
        state.login_cleanup_task = Some(Job::spawn(async move {
            if let Some(cleanup) = previous_cleanup {
                cleanup.join().await;
            }
            if let (Some(id), Some(provider)) = (cancelled_id, provider)
                && let Err(error) = provider.account.cancel_sign_in(&id).await
                && let Some(brain) = Self::upgrade(&weak)
            {
                let mut state = brain.state();
                if state.accepts_setup && state.setup_generation == generation && state.login_attempt.is_none() {
                    state.sign_in_error =
                        Some(format!("Couldn’t cancel the browser sign-in. Close its browser tab. {error}"));
                }
            }
            if let Some(login) = cancelled_login {
                login.join().await;
            }
        }));
        state.is_signing_in = false;
    }

    pub async fn sign_out(&self) {
        let generation = {
            let state = self.state();
            if !state.accepts_setup {
                return;
            }
            state.setup_generation
        };
        self.cancel_sign_in();
        let cleanup = self.state().login_cleanup_task.clone();
        if let Some(cleanup) = cleanup {
            cleanup.join().await;
        }
        let still = |brain: &Self| {
            let state = brain.state();
            state.accepts_setup && state.setup_generation == generation
        };
        if !still(self) {
            return;
        }
        if let Some(codex) = self.codex()
            && let Err(error) = codex.account.sign_out().await
        {
            if !still(self) {
                return;
            }
            self.state().sign_in_error = Some(error.to_string());
        }
        if !still(self) {
            return;
        }
        self.refresh().await;
    }

    fn providers(&self, configuration: &RoutingConfiguration) -> Vec<Arc<dyn ModelProvider>> {
        let mut result: Vec<Arc<dyn ModelProvider>> = Vec::new();
        let claude_code = self.claude_code();
        let (codex, scopes) = {
            let mut state = self.state();
            (self.codex_locked(&mut state), state.tool_scopes.clone())
        };
        if let Some(codex) = codex {
            result.push(Arc::new(codex));
        }
        if let Some(claude_code) = claude_code {
            result.push(Arc::new(claude_code));
        }
        if let Some(agent) = &configuration.acp_agent
            && let Some(executable) = Self::acp_executable(agent)
        {
            result.push(Arc::new(AcpAgentProvider::new(agent, executable, self.inner.options.helper.clone(), scopes)));
        }
        if let Some(profile) = &configuration.profile {
            let key = configuration.profile_key.as_deref().map(perry_core::text::trim).map(str::to_owned);
            let preset = profile.preset();
            if (!preset.key_required || key.as_ref().is_some_and(|key| !key.is_empty()))
                && let Some(url) = profile.url()
            {
                result.push(
                    preset.make_provider(
                        profile.provider_id(),
                        profile.display_name(),
                        url,
                        key,
                        profile.models(),
                        configuration.profile_capabilities.unwrap_or(
                            ModelCapabilities::VISION | ModelCapabilities::TOOLS | ModelCapabilities::STREAMING,
                        ),
                        self.inner.options.transport.clone(),
                    ),
                );
            }
        }
        for model in &configuration.local_models {
            let Some((_, capabilities)) = configuration.local_capabilities.iter().find(|(id, _)| *id == model.id())
            else {
                continue;
            };
            result.push(self.local_provider(model, *capabilities));
        }
        if configuration.apple_available {
            result.push(Arc::new(self.apple()));
        }
        result
    }

    fn local_provider(&self, model: &LocalModel, capabilities: ModelCapabilities) -> Arc<dyn ModelProvider> {
        let discovered = model.clone();
        let options = HttpModelProviderOptions {
            capabilities,
            transport: self.inner.options.transport.clone(),
            ..Default::default()
        }
        .context_window(move |_| {
            let model = discovered.clone();
            async move { LocalServerDiscovery::new(Duration::from_secs(2), None).loaded_context_window(&model).await }
        });
        Arc::new(HttpModelProvider::new(
            Wire::OpenAiChat,
            model.id(),
            format!("{} (on this {})", model.name, perry_core::machine::COMPUTER),
            model.base_url.clone(),
            BrainModelDefaults::new(model.name.clone(), model.name.clone()),
            options,
        ))
    }

    /// `makeClaudeCodeProvider`: Claude Code only when it is installed and signed by Anthropic.
    pub fn make_claude_code_provider(
        scopes: Option<Arc<dyn McpScopeHost>>,
        defaults: Arc<dyn Defaults>,
        locate: &LocateClaude,
        identity: Option<&dyn CodeIdentity>,
        helper: Option<PathBuf>,
    ) -> Option<ClaudeCodeProvider> {
        let executable = resolved(&locate().ok()?);
        if !is_signed_by_anthropic(identity, &executable) {
            return None;
        }
        Some(Self::claude_code_provider(executable, scopes, defaults, helper))
    }

    fn claude_code_provider(
        executable: PathBuf,
        scopes: Option<Arc<dyn McpScopeHost>>,
        defaults: Arc<dyn Defaults>,
        helper: Option<PathBuf>,
    ) -> ClaudeCodeProvider {
        ClaudeCodeProvider::with_models(
            executable,
            helper,
            scopes,
            Arc::new(move || {
                if cfg!(debug_assertions)
                    && let Ok(model) = std::env::var("PERRY_CLAUDE_CODE_MODEL")
                {
                    return BrainModelDefaults::new(model.clone(), model);
                }
                models(preferences::CLAUDE_CODE_MODEL.get(defaults.as_ref()), catalog::claude_code())
            }),
        )
    }

    fn make_codex_provider(
        defaults: Arc<dyn Defaults>,
        resources: Option<&Path>,
        support: Option<&Path>,
    ) -> Option<CodexAppServerProvider> {
        let binary = codex_executable(support, resources).ok()?;
        let home = RuntimeCatalog::codex_runtime_home(support)?;
        let mut configuration =
            CodexAppServerConfiguration::new(binary, home.clone(), std::env::temp_dir().join("perry-brain-cwd"));
        configuration.stderr_log = Some(home.join("app-server-stderr.log"));
        Some(CodexAppServerProvider::with(
            CodexAppServerProcess::new(configuration),
            Arc::new(move || Some(models(preferences::CHAT_GPT_MODEL.get(defaults.as_ref()), catalog::codex()))),
            true,
        ))
    }

    /// The `brain` slice, without `local_phase` and `kokoro`, which `LocalBrain` and the Kokoro
    /// installer own.
    pub fn slice(&self) -> BrainSlice {
        let state = self.state();
        let check = |check: &Check| match check {
            Check::Passed => CapabilityCheck::Passed,
            Check::Failed(message) => CapabilityCheck::Failed { message: message.clone() },
            Check::NotRun => CapabilityCheck::NotRun,
        };
        let result = |result: &ProbeResult| CapabilityResult {
            text: check(&result.text),
            vision: check(&result.vision),
            tools: check(&result.tools),
        };
        let mut local_checks: Vec<KeyedCheck> = state
            .local_checks
            .iter()
            .map(|(id, state)| KeyedCheck {
                id: id.0.clone(),
                check: match state {
                    LocalCheckState::Checking => ModelCheck::Checking,
                    LocalCheckState::Checked(model, probe) => {
                        ModelCheck::Checked { model: model.name.clone(), result: result(probe) }
                    }
                    LocalCheckState::Failed(message) => ModelCheck::Failed { message: message.clone() },
                },
            })
            .collect();
        local_checks.sort_by(|a, b| a.id.cmp(&b.id));
        let mut profile_checks: Vec<KeyedCheck> = state
            .profile_checks
            .iter()
            .map(|(id, state)| KeyedCheck {
                id: id.clone(),
                check: match state {
                    ProfileCheckState::Checking => ModelCheck::Checking,
                    ProfileCheckState::Checked { model, result: probe } => {
                        ModelCheck::Checked { model: model.clone(), result: result(probe) }
                    }
                    ProfileCheckState::Failed(message) => ModelCheck::Failed { message: message.clone() },
                },
            })
            .collect();
        profile_checks.sort_by(|a, b| a.id.cmp(&b.id));
        BrainSlice {
            selected_model: state.selected_model,
            is_signing_in: state.is_signing_in,
            sign_in_error: state.sign_in_error.clone(),
            profile_error: state.profile_error.clone(),
            account: match &state.account {
                CodexAccountStatus::SignedIn { email, plan } => {
                    Account::SignedIn { email: email.clone(), plan: plan.clone() }
                }
                CodexAccountStatus::SignedOut => Account::SignedOut,
                CodexAccountStatus::Unknown => Account::Unknown,
            },
            local_models: state
                .local_models
                .iter()
                .map(|model| LocalModelRow {
                    id: model.id().0,
                    server: model.server.raw_value().into(),
                    base_url: model.base_url.to_string(),
                    name: model.name.clone(),
                    revision: model.revision.clone(),
                })
                .collect(),
            local_checks,
            active_explanation: state.active_explanation.clone(),
            profiles: state
                .profiles
                .iter()
                .map(|profile| ModelProfileRow {
                    id: profile.id.clone(),
                    preset_id: profile.preset_id.clone(),
                    base_url: profile.base_url.clone(),
                    model: profile.model.clone(),
                    fast_model: profile.fast_model.clone(),
                    key_account: profile.key_account.clone(),
                    has_key: state.profile_keys.get(&profile.id).copied().unwrap_or(true),
                })
                .collect(),
            active_profile_id: state.active_profile_id.clone(),
            profile_checks,
            acp_agent: state.acp_agent.as_ref().map(agent_row),
            installed_agents: cloud_brain_list::installed_agents_in(
                state.acp_agent.as_ref(),
                &self.inner.options.acp_search_paths,
            )
            .iter()
            .map(agent_row)
            .collect(),
            profile_models: state.profile_models.clone(),
            acp_registry: state.acp_registry.clone(),
            runtime_commands: state.runtime_commands.clone(),
            runtime_summary: state.runtime_summary.clone(),
            codex_download: self.inner.codex_download.borrow().clone(),
            setup_states: MODEL_CHOICES
                .into_iter()
                .map(|choice| ChoiceSetup {
                    choice,
                    state: state.setup_states.get(&choice).cloned().unwrap_or(SetupState::Unchecked),
                })
                .collect(),
            ..Default::default()
        }
    }
}

fn agent_row(agent: &AcpAgent) -> AcpAgentRow {
    AcpAgentRow {
        id: agent.id.clone(),
        name: agent.name.clone(),
        command: agent.command.clone(),
        arguments: agent.arguments.clone(),
        environment: agent.environment.clone(),
    }
}

pub type PrepareRequest = Arc<
    dyn Fn(Arc<dyn ModelProvider>, ModelRequest) -> BoxFuture<'static, Result<ModelRequest, BrainError>> + Send + Sync,
>;

const DIGIT_FONT: [[u8; 7]; 10] = [
    [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
    [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
    [0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110],
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
    [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
];

/// Black digits on white, 640 by 180, in the 500 by 120 box where the Mac draws them.
pub fn digit_image(digits: &str) -> Image {
    let (width, height) = (640u32, 180u32);
    let mut rgba = vec![255u8; (width * height * 4) as usize];
    let scale = 12u32;
    let advance = 6 * scale + scale / 2;
    let top = 30 + (120 - 7 * scale) / 2;
    for (index, digit) in digits.chars().filter_map(|c| c.to_digit(10)).enumerate() {
        let left = 80 + index as u32 * advance;
        for (row, bits) in DIGIT_FONT[digit as usize].iter().enumerate() {
            for column in 0..5u32 {
                if bits & (0b10000 >> column) == 0 {
                    continue;
                }
                for y in 0..scale {
                    for x in 0..scale {
                        let px = left + column * scale + x;
                        let py = top + row as u32 * scale + y;
                        if px < width && py < height {
                            let offset = ((py * width + px) * 4) as usize;
                            rgba[offset..offset + 3].copy_from_slice(&[0, 0, 0]);
                        }
                    }
                }
            }
        }
    }
    Image { width, height, rgba }
}

/// `CloudBrainList.Row`.
#[derive(Debug, Clone)]
pub enum CloudBrainRow {
    ChatGpt,
    ClaudeCode,
    Agent(AcpAgent),
    ApiKey,
}

impl PartialEq for CloudBrainRow {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::ChatGpt, Self::ChatGpt) | (Self::ClaudeCode, Self::ClaudeCode) | (Self::ApiKey, Self::ApiKey) => {
                true
            }
            (Self::Agent(left), Self::Agent(right)) => left.id == right.id,
            _ => false,
        }
    }
}

impl CloudBrainRow {
    pub fn choice(&self) -> ModelChoice {
        match self {
            Self::ChatGpt => ModelChoice::ChatGpt,
            Self::ClaudeCode => ModelChoice::ClaudeCode,
            Self::Agent(_) => ModelChoice::Acp,
            Self::ApiKey => ModelChoice::Direct,
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::ChatGpt => "ChatGPT".into(),
            Self::ClaudeCode => "Claude Code".into(),
            Self::Agent(agent) => agent.name.clone(),
            Self::ApiKey => "API key".into(),
        }
    }

    pub fn capability(&self) -> String {
        match self {
            Self::ChatGpt => "Needs internet. Uses your ChatGPT plan.".into(),
            Self::ClaudeCode => "Needs internet. Uses your Claude plan.".into(),
            Self::Agent(agent) => format!("Needs internet. Runs through {}.", agent.name),
            Self::ApiKey => "Needs internet. The service behind your key bills you.".into(),
        }
    }
}

/// `CloudBrainList`.
pub mod cloud_brain_list {
    use super::*;

    pub fn rows(claude_code_installed: bool, agents: &[AcpAgent]) -> Vec<CloudBrainRow> {
        let mut rows = vec![CloudBrainRow::ChatGpt];
        if claude_code_installed {
            rows.push(CloudBrainRow::ClaudeCode);
        }
        rows.extend(agents.iter().cloned().map(CloudBrainRow::Agent));
        rows.push(CloudBrainRow::ApiKey);
        rows
    }

    pub fn installed_agents(saved: Option<&AcpAgent>) -> Vec<AcpAgent> {
        installed_agents_in(saved, &AcpAgent::search_paths())
    }

    pub fn installed_agents_in(saved: Option<&AcpAgent>, paths: &[String]) -> Vec<AcpAgent> {
        let known: Vec<AcpAgent> =
            AcpAgent::known().into_iter().filter(|agent| agent.executable(paths).is_some()).collect();
        let ids: BTreeSet<&str> = known.iter().map(|agent| agent.id.as_str()).collect();
        match saved {
            Some(saved) if saved.executable(paths).is_some() && !ids.contains(saved.id.as_str()) => {
                let mut agents = known.clone();
                agents.push(saved.clone());
                agents
            }
            _ => known,
        }
    }

    pub fn preselected(
        saved: Option<ModelChoice>,
        saved_agent: Option<&AcpAgent>,
        rows: &[CloudBrainRow],
        states: &HashMap<ModelChoice, SetupState>,
        has_profile: bool,
    ) -> Option<CloudBrainRow> {
        if let Some(saved) = saved {
            match saved {
                ModelChoice::Acp => {
                    if let Some(found) = rows.iter().find(|row| {
                        matches!(row, CloudBrainRow::Agent(agent) if Some(&agent.id) == saved_agent.map(|a| &a.id))
                    }) {
                        return Some(found.clone());
                    }
                }
                ModelChoice::Local => return None,
                other => {
                    if let Some(found) = rows.iter().find(|row| row.choice() == other) {
                        return Some(found.clone());
                    }
                }
            }
        }
        rows.iter()
            .find(|row| {
                if **row == CloudBrainRow::ApiKey {
                    return has_profile;
                }
                matches!(states.get(&row.choice()), Some(SetupState::Ready { .. }))
            })
            .cloned()
    }
}

/// `BrainBeat`: which route onboarding highlights first.
pub mod brain_beat {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Route {
        Cloud,
        Local,
    }

    pub fn initial_route(saved: Option<ModelChoice>, cloud_ready: bool, local_ready: bool) -> Route {
        if saved == Some(ModelChoice::Local) && local_ready {
            return Route::Local;
        }
        if cloud_ready || !local_ready { Route::Cloud } else { Route::Local }
    }

    pub fn is_ready(row: &CloudBrainRow, states: &HashMap<ModelChoice, SetupState>, has_profile: bool) -> bool {
        if *row == CloudBrainRow::ApiKey {
            return has_profile;
        }
        matches!(states.get(&row.choice()), Some(SetupState::Ready { .. }))
    }
}
