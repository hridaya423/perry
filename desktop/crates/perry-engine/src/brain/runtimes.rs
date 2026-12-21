//! `RuntimeCatalog`, `RuntimeInventory` and `RuntimeSetup`: which coding agents Perry can hand
//! work to, whether each is genuine and signed in, and the bundled runtime pins per system.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use futures::future::BoxFuture;
use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_contract::state::brain::{ModelChoice, SetupState};
use perry_drivers::verify;
use perry_platform::child_process::is_executable_file;
use perry_platform::code_identity::CodeIdentity;
use perry_runtimes::byok_agent_endpoint::ByokAgentEndpoint;
use perry_runtimes::cli_runtime::{self, CliRuntime};
use perry_runtimes::codex_runtime::CodexRuntime;
use perry_runtimes::direct_ai_provider::DirectAiProvider;
use perry_runtimes::errors::CliUnavailableError;
use perry_runtimes::runtime_status::{RuntimeAuthenticationStatus, RuntimeInstallationStatus};
use perry_runtimes::{CancellationToken, RuntimeError};

pub const BYOK_VISION_KEYCHAIN_ACCOUNT: &str = "byok.vision";

/// Every `BrainController.ModelChoice`, in declaration order.
pub const MODEL_CHOICES: [ModelChoice; 5] =
    [ModelChoice::ChatGpt, ModelChoice::ClaudeCode, ModelChoice::Acp, ModelChoice::Direct, ModelChoice::Local];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfiguredDirectRuntime {
    pub endpoint: ByokAgentEndpoint,
    pub credential: String,
}

pub type DirectProviderReader = Arc<dyn Fn() -> Result<Option<ConfiguredDirectRuntime>, BrainError> + Send + Sync>;
pub type Locate = Arc<dyn Fn() -> Result<PathBuf, BrainError> + Send + Sync>;
pub type Verify =
    Arc<dyn Fn(PathBuf) -> BoxFuture<'static, Result<RuntimeInstallationStatus, BrainError>> + Send + Sync>;
pub type Authenticate =
    Arc<dyn Fn(PathBuf) -> BoxFuture<'static, Result<RuntimeAuthenticationStatus, BrainError>> + Send + Sync>;
pub type SetupLoader = Arc<dyn Fn() -> BoxFuture<'static, Result<RuntimeSetupSnapshot, BrainError>> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeAuthenticationCommand {
    pub executable: PathBuf,
    pub arguments: Vec<String>,
    pub environment: BTreeMap<String, String>,
}

impl RuntimeAuthenticationCommand {
    pub fn new(executable: impl Into<PathBuf>, arguments: Vec<String>, environment: BTreeMap<String, String>) -> Self {
        Self { executable: executable.into(), arguments, environment }
    }

    /// The command as a user pastes it into a terminal: POSIX `sh` on Linux and macOS, PowerShell
    /// on Windows, where `/usr/bin/env` and `sh` quoting do not exist.
    pub fn shell_text(&self) -> String {
        if cfg!(windows) { self.powershell_text() } else { self.posix_text() }
    }

    pub fn posix_text(&self) -> String {
        let mut command = Vec::new();
        if !self.environment.is_empty() {
            command.push("/usr/bin/env".to_owned());
            command.extend(self.environment.iter().map(|(key, value)| format!("{key}={value}")));
        }
        command.push(self.executable.to_string_lossy().into_owned());
        command.extend(self.arguments.iter().cloned());
        command.iter().map(|part| format!("'{}'", part.replace('\'', "'\\''"))).collect::<Vec<_>>().join(" ")
    }

    pub fn powershell_text(&self) -> String {
        let quote = |value: &str| format!("'{}'", value.replace('\'', "''"));
        let mut text = String::new();
        for (key, value) in &self.environment {
            text += &format!("$env:{key}={}; ", quote(value));
        }
        text += "& ";
        let mut parts = vec![quote(&self.executable.to_string_lossy())];
        parts.extend(self.arguments.iter().map(|argument| quote(argument)));
        text + &parts.join(" ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeReadiness {
    pub is_ready: bool,
    pub message: String,
    pub authentication: Option<RuntimeAuthenticationStatus>,
}

type CommandPair = (Option<RuntimeAuthenticationCommand>, Option<RuntimeAuthenticationCommand>);

impl RuntimeReadiness {
    pub fn new(is_ready: bool, message: impl Into<String>) -> Self {
        Self { is_ready, message: message.into(), authentication: None }
    }

    pub fn commands(
        &self,
        executable: &Path,
        sign_in: &[String],
        sign_out: &[String],
        environment: &BTreeMap<String, String>,
    ) -> CommandPair {
        let Some(authentication) = &self.authentication else { return (None, None) };
        let command = |arguments: &[String]| {
            RuntimeAuthenticationCommand::new(executable, arguments.to_vec(), environment.clone())
        };
        if *authentication == RuntimeAuthenticationStatus::Authenticated {
            return (None, Some(command(sign_out)));
        }
        (
            Some(command(sign_in)),
            (*authentication == RuntimeAuthenticationStatus::Configured).then(|| command(sign_out)),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeSetupRecord {
    pub id: String,
    pub name: String,
    pub status: String,
    pub is_ready: bool,
    pub authentication: Option<RuntimeAuthenticationStatus>,
    pub sign_in_command: Option<RuntimeAuthenticationCommand>,
    pub sign_out_command: Option<RuntimeAuthenticationCommand>,
    pub authenticates_in_app: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeSetupSnapshot {
    pub summary: String,
    pub records: Vec<RuntimeSetupRecord>,
    /// Whether Perry finished looking. A finished look with no record for an agent means it is
    /// not installed; a look that failed or was stopped leaves every agent unchecked.
    pub looked: bool,
}

impl RuntimeSetupSnapshot {
    pub fn setup_states(&self, chat_gpt_email: Option<&str>, acp_installed: bool) -> HashMap<ModelChoice, SetupState> {
        HashMap::from([
            (ModelChoice::ChatGpt, self.state("cli.codex", chat_gpt_email.unwrap_or("Signed in with ChatGPT"))),
            (ModelChoice::ClaudeCode, self.state("cli.claude-code", "Signed in with Claude Code")),
            (
                ModelChoice::Acp,
                if acp_installed { SetupState::Ready { detail: "Installed".into() } } else { SetupState::NotInstalled },
            ),
            (ModelChoice::Direct, SetupState::Unchecked),
            (ModelChoice::Local, SetupState::Unchecked),
        ])
    }

    fn state(&self, id: &str, ready_detail: &str) -> SetupState {
        if !self.looked {
            return SetupState::Unchecked;
        }
        let Some(record) = self.records.iter().find(|record| record.id == id) else {
            return SetupState::NotInstalled;
        };
        match &record.authentication {
            None => SetupState::NotInstalled,
            Some(RuntimeAuthenticationStatus::Authenticated) => SetupState::Ready { detail: ready_detail.into() },
            Some(RuntimeAuthenticationStatus::Missing | RuntimeAuthenticationStatus::Invalid { .. }) => {
                SetupState::NeedsSignIn
            }
            Some(
                RuntimeAuthenticationStatus::NotRequired
                | RuntimeAuthenticationStatus::Configured
                | RuntimeAuthenticationStatus::Unknown { .. },
            ) => SetupState::Unchecked,
        }
    }
}

/// The Codex Perry runs: the pinned build it downloaded into `data`, else the one bundled in
/// `resources`. Never one found on `PATH`.
pub fn codex_executable(data: Option<&Path>, resources: Option<&Path>) -> Result<PathBuf, CliUnavailableError> {
    let mut searched_paths = Vec::new();
    if let Some(data) = data {
        let program = super::runtime_install::codex_program(data);
        if is_executable_file(&program) {
            return Ok(program);
        }
        searched_paths.push(program.to_string_lossy().into_owned());
    }
    if let Some(resources) = resources {
        match CodexRuntime::bundled_locator(resources) {
            Ok(program) => return Ok(program),
            Err(error) => searched_paths.extend(error.searched_paths),
        }
    }
    Err(CliUnavailableError { searched_paths })
}

/// `resolvingSymlinksInPath().standardizedFileURL`: the real path when it exists, else the path
/// with `.` and `..` removed. Windows' `\\?\` prefix is dropped so paths stay as users write them.
pub fn resolved(path: &Path) -> PathBuf {
    if let Ok(real) = std::fs::canonicalize(path) {
        let text = real.to_string_lossy();
        return match text.strip_prefix(r"\\?\") {
            Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
            _ => real,
        };
    }
    let mut standardized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                standardized.pop();
            }
            other => standardized.push(other),
        }
    }
    standardized
}

#[derive(Clone)]
pub struct RuntimeCliDefinition {
    pub name: String,
    pub uses_provider_authentication: bool,
    pub unverified_message: String,
    pub locate: Locate,
    pub verify: Verify,
    pub authenticate: Authenticate,
    pub id: String,
    pub sign_in_arguments: Vec<String>,
    pub sign_out_arguments: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub authenticates_in_app: bool,
}

enum Inspection {
    Verified { version: String, authentication: RuntimeAuthenticationStatus },
    Rejected,
}

impl RuntimeCliDefinition {
    pub async fn inspect(&self) -> Result<Option<RuntimeSetupRecord>, BrainError> {
        cancel::check()?;
        let executable = match (self.locate)() {
            Ok(path) => resolved(&path),
            Err(BrainError::Cancelled) => return Err(BrainError::Cancelled),
            Err(_) => {
                cancel::check()?;
                return Ok(None);
            }
        };
        let installation = match (self.verify)(executable.clone()).await {
            Ok(status) => status,
            Err(BrainError::Cancelled) => return Err(BrainError::Cancelled),
            Err(_) => RuntimeInstallationStatus::Unverified {
                reason: format!("{} installation inspection failed", self.name),
            },
        };
        cancel::check()?;
        let inspection = match installation {
            RuntimeInstallationStatus::Verified(identity)
                if identity.version.as_ref().is_some_and(|v| !v.is_empty()) =>
            {
                let authentication = match (self.authenticate)(executable.clone()).await {
                    Ok(status) => status,
                    Err(BrainError::Cancelled) => return Err(BrainError::Cancelled),
                    Err(_) => {
                        RuntimeAuthenticationStatus::unknown(format!("{} authentication inspection failed", self.name))
                    }
                };
                cancel::check()?;
                Inspection::Verified { version: identity.version.unwrap_or_default(), authentication }
            }
            _ => Inspection::Rejected,
        };
        let readiness = self.readiness(inspection);
        let (sign_in, sign_out) = if self.authenticates_in_app {
            (None, None)
        } else {
            readiness.commands(&executable, &self.sign_in_arguments, &self.sign_out_arguments, &self.environment)
        };
        cancel::check()?;
        Ok(Some(RuntimeSetupRecord {
            id: self.id.clone(),
            name: self.name.clone(),
            status: readiness.message,
            is_ready: readiness.is_ready,
            authentication: readiness.authentication,
            sign_in_command: sign_in,
            sign_out_command: sign_out,
            authenticates_in_app: self.authenticates_in_app,
        }))
    }

    fn readiness(&self, inspection: Inspection) -> RuntimeReadiness {
        let Inspection::Verified { version, authentication } = inspection else {
            return RuntimeReadiness::new(false, self.unverified_message.clone());
        };
        let label = format!("{} {version}", self.name);
        let provider = self.uses_provider_authentication;
        let sign_in = if provider { "provider sign-in" } else { "sign-in" };
        let (message, ready) = match &authentication {
            RuntimeAuthenticationStatus::Configured => {
                (format!("{label} has sign-in details I couldn’t confirm."), false)
            }
            RuntimeAuthenticationStatus::Authenticated => (
                if provider {
                    format!("{label} is verified and has a signed-in provider.")
                } else {
                    format!("{label} is verified and signed in.")
                },
                true,
            ),
            RuntimeAuthenticationStatus::Missing => {
                (format!("{label} is verified but needs {}{sign_in}.", if provider { "a " } else { "" }), false)
            }
            RuntimeAuthenticationStatus::Invalid { .. } => {
                (format!("{label} is verified, but its {sign_in} has expired."), false)
            }
            RuntimeAuthenticationStatus::Unknown { .. } => {
                (format!("{label} is confirmed, but I couldn’t confirm {sign_in}."), false)
            }
            RuntimeAuthenticationStatus::NotRequired => (format!("{label} is verified."), true),
        };
        RuntimeReadiness { is_ready: ready, message, authentication: Some(authentication) }
    }

    /// The two coding agents Perry looks for, verified by `RuntimeExecutableVerifier`
    /// (`perry_drivers::verify`): Codex against this system's pinned build, Claude Code by its
    /// signer through `code_identity`. Codex is the one downloaded into `data`, else the one
    /// bundled in `resources` (`codex_executable`).
    pub fn production(
        codex_runtime_home: Option<PathBuf>,
        resources: PathBuf,
        code_identity: Option<Arc<dyn CodeIdentity>>,
        data: Option<PathBuf>,
    ) -> Vec<RuntimeCliDefinition> {
        let codex_home = codex_runtime_home.clone();
        let auth_home = codex_runtime_home.clone();
        vec![
            RuntimeCliDefinition {
                name: "Bundled Codex".into(),
                uses_provider_authentication: false,
                unverified_message: if codex_runtime_home.is_none() {
                    "I can’t reach Codex’s private data folder. Check storage and folder permissions, then check again."
                        .into()
                } else {
                    "I couldn’t confirm the Codex that came with Perry. Reinstall Perry before running open-ended tasks.".into()
                },
                locate: Arc::new(move || {
                    codex_executable(data.as_deref(), Some(&resources))
                        .map_err(|error| BrainError::other(error.to_string()))
                }),
                verify: Arc::new(move |executable| {
                    if codex_home.is_none() {
                        return Box::pin(async {
                            Ok(RuntimeInstallationStatus::Unverified {
                                reason: "Codex’s private folder isn’t available".into(),
                            })
                        });
                    }
                    Box::pin(async move { verify::codex(&executable, codex_binary_sha256()).await })
                }),
                authenticate: Arc::new(move |executable| {
                    let home = auth_home.clone();
                    Box::pin(linked(move |token| async move {
                        CodexRuntime::authentication_status(&executable, home.as_deref(), &token).await
                    }))
                }),
                id: "cli.codex".into(),
                sign_in_arguments: vec!["login".into(), "--device-auth".into()],
                sign_out_arguments: vec!["logout".into()],
                environment: codex_runtime_home
                    .map(|home| BTreeMap::from([("CODEX_HOME".to_owned(), home.to_string_lossy().into_owned())]))
                    .unwrap_or_default(),
                authenticates_in_app: true,
            },
            RuntimeCliDefinition {
                name: "Claude Code".into(),
                uses_provider_authentication: false,
                unverified_message:
                    "Claude Code is installed, but I couldn’t confirm it’s Anthropic software, so I’ll not use it."
                        .into(),
                locate: Arc::new(|| {
                    cli_runtime::standard_locator().map_err(|error| BrainError::other(error.to_string()))
                }),
                verify: Arc::new(move |executable| {
                    let code_identity = code_identity.clone();
                    Box::pin(async move { verify::claude(&executable, code_identity.as_deref()).await })
                }),
                authenticate: Arc::new(|executable| {
                    Box::pin(linked(move |token| async move {
                        CliRuntime::authentication_status(&executable, &token).await
                    }))
                }),
                id: "cli.claude-code".into(),
                sign_in_arguments: vec!["auth".into(), "login".into()],
                sign_out_arguments: vec!["auth".into(), "logout".into()],
                environment: BTreeMap::new(),
                authenticates_in_app: false,
            },
        ]
    }
}

/// Runs a perry-runtimes call with a token the current task's cancellation also cancels.
async fn linked<T, F, Fut>(run: F) -> Result<T, BrainError>
where
    F: FnOnce(CancellationToken) -> Fut,
    Fut: std::future::Future<Output = Result<T, RuntimeError>>,
{
    let token = CancellationToken::new();
    let call = run(token.clone());
    let mut call = std::pin::pin!(call);
    let result = tokio::select! {
        biased;
        result = &mut call => result,
        _ = cancel::cancelled() => {
            token.cancel();
            call.await
        }
    };
    match result {
        Ok(value) => Ok(value),
        Err(RuntimeError::Cancelled) => Err(BrainError::Cancelled),
        Err(error) => Err(BrainError::other(error.to_string())),
    }
}

#[derive(Clone)]
pub struct RuntimeInventoryInspector {
    pub read_direct_provider: DirectProviderReader,
    pub command_line_providers: Vec<RuntimeCliDefinition>,
}

impl RuntimeInventoryInspector {
    pub fn new(read_direct_provider: DirectProviderReader, command_line_providers: Vec<RuntimeCliDefinition>) -> Self {
        Self { read_direct_provider, command_line_providers }
    }

    pub async fn inspect(&self) -> Result<RuntimeSetupSnapshot, BrainError> {
        cancel::check()?;
        let mut records = Vec::new();
        let mut direct_summary = None;
        let mut credential_failure = None;
        match (self.read_direct_provider)() {
            Ok(Some(configured)) if !configured.credential.is_empty() => {
                let host = url::Url::parse(&configured.endpoint.base_url)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_owned));
                direct_summary = Some(match host.as_deref().and_then(DirectAiProvider::from_official_host) {
                    Some(kind) => format!("{} key saved. I check it when a task starts.", kind.display_name()),
                    None => "Custom key saved. I check it when a task starts.".to_owned(),
                });
            }
            Ok(_) => {}
            Err(BrainError::Cancelled) => return Err(BrainError::Cancelled),
            Err(_) => {
                credential_failure =
                    Some(format!("I couldn’t read your API key from the {}.", perry_core::machine::CREDENTIAL_STORE))
            }
        }
        for definition in &self.command_line_providers {
            cancel::check()?;
            if let Some(record) = definition.inspect().await? {
                records.push(record);
            }
        }
        cancel::check()?;
        let summary = credential_failure.or(direct_summary).or_else(|| records.first().map(|r| r.status.clone()));
        Ok(RuntimeSetupSnapshot {
            summary: summary.unwrap_or_else(|| {
                "Perry handles open-ended work on its own. Install Codex to hand off coding tasks.".into()
            }),
            records,
            looked: true,
        })
    }
}

/// `RuntimeCatalog`: the inventory the Brain settings and onboarding show.
#[derive(Clone)]
pub struct RuntimeCatalog {
    pub setup_loader: Option<SetupLoader>,
    pub inspector: RuntimeInventoryInspector,
}

impl RuntimeCatalog {
    /// `RuntimeCatalog.codexRuntimeHome`: Codex's private data folder inside Perry's support folder.
    pub fn codex_runtime_home(support_directory: Option<&Path>) -> Option<PathBuf> {
        support_directory.map(|directory| directory.join("CodexRuntime"))
    }

    pub async fn current_setup(&self) -> RuntimeSetupSnapshot {
        let result = match &self.setup_loader {
            Some(loader) => loader().await,
            None => self.inspector.inspect().await,
        };
        match result {
            Ok(snapshot) => snapshot,
            Err(BrainError::Cancelled) => RuntimeSetupSnapshot {
                summary: "I stopped looking for coding agents.".into(),
                records: Vec::new(),
                looked: false,
            },
            Err(_) => RuntimeSetupSnapshot {
                summary: "I couldn’t look for coding agents. Choose Check again.".into(),
                records: Vec::new(),
                looked: false,
            },
        }
    }
}

/// One downloadable build of a bundled runtime for one system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimePin {
    /// `std::env::consts::OS`.
    pub os: &'static str,
    /// `std::env::consts::ARCH`.
    pub arch: &'static str,
    pub asset: &'static str,
    pub url: &'static str,
    pub archive_sha256: &'static str,
    /// The executable's path inside the archive, and its SHA-256.
    pub binary: Option<(&'static str, &'static str)>,
}

impl RuntimePin {
    pub fn for_this_system(pins: &'static [RuntimePin]) -> Option<&'static RuntimePin> {
        pins.iter().find(|pin| pin.os == std::env::consts::OS && pin.arch == std::env::consts::ARCH)
    }
}

/// Codex 0.158.0 (`scripts/codex-runtime.lock`), one build per system. Archive digests match
/// GitHub's published asset digests; binary digests were taken from the extracted archives.
pub const CODEX_RUNTIME_VERSION: &str = "0.158.0";
pub const CODEX_RUNTIME_PINS: &[RuntimePin] = &[
    RuntimePin {
        os: "macos",
        arch: "aarch64",
        asset: "codex-aarch64-apple-darwin.tar.gz",
        url: "https://github.com/openai/codex/releases/download/rust-v0.158.0/codex-aarch64-apple-darwin.tar.gz",
        archive_sha256: "341c4a08f9ce1935b3007376dc2a3d50a0a89112930e9a474ae61367218f6e8a",
        binary: Some((
            "codex-aarch64-apple-darwin",
            "788a818fbb9596869c7a487554507cb8bdca17584b8671112b23f9e225ba35c8",
        )),
    },
    RuntimePin {
        os: "windows",
        arch: "x86_64",
        asset: "codex-x86_64-pc-windows-msvc.exe.tar.gz",
        url: "https://github.com/openai/codex/releases/download/rust-v0.158.0/codex-x86_64-pc-windows-msvc.exe.tar.gz",
        archive_sha256: "d9013202bf3a88b14a0a33758f360a91848e09e997b7aa8f6e58a18347094131",
        binary: Some((
            "codex-x86_64-pc-windows-msvc.exe",
            "af02050cc0c95f5aeb714af2c1077e635c58e9896c13c89d75099cf5b96477be",
        )),
    },
    RuntimePin {
        os: "windows",
        arch: "aarch64",
        asset: "codex-aarch64-pc-windows-msvc.exe.tar.gz",
        url: "https://github.com/openai/codex/releases/download/rust-v0.158.0/codex-aarch64-pc-windows-msvc.exe.tar.gz",
        archive_sha256: "dc3c5dfe7ec1ae7f7059bff16650d1340944a0c133506deabf4663331d10f0a9",
        binary: Some((
            "codex-aarch64-pc-windows-msvc.exe",
            "53f7b0f6c962d073ffae6075dc0459a9c3ef2e7013728d1d9dbe72ed92739ea0",
        )),
    },
    RuntimePin {
        os: "linux",
        arch: "x86_64",
        asset: "codex-x86_64-unknown-linux-musl.tar.gz",
        url: "https://github.com/openai/codex/releases/download/rust-v0.158.0/codex-x86_64-unknown-linux-musl.tar.gz",
        archive_sha256: "af9f5aa6e6662accf9d707cef0d9ca083880a173a9c2b6c22947edb7830e5778",
        binary: Some((
            "codex-x86_64-unknown-linux-musl",
            "167c0148a849d2444f1b5a7fb5f8bb2de1de5ae13a2a504b833fc765980f5cd9",
        )),
    },
    RuntimePin {
        os: "linux",
        arch: "aarch64",
        asset: "codex-aarch64-unknown-linux-musl.tar.gz",
        url: "https://github.com/openai/codex/releases/download/rust-v0.158.0/codex-aarch64-unknown-linux-musl.tar.gz",
        archive_sha256: "91e3fafe5ff845a8f685a05d04919146fb30fdc9245af1a42a2f7f239959e90c",
        binary: Some((
            "codex-aarch64-unknown-linux-musl",
            "0059c73b149a1433b634e26ad8a715e02717a9920665a9cc5676941db03c45cd",
        )),
    },
];

/// The Codex binary this system must carry, or `None` where no build is pinned.
pub fn codex_binary_sha256() -> Option<&'static str> {
    RuntimePin::for_this_system(CODEX_RUNTIME_PINS).and_then(|pin| pin.binary).map(|(_, sha256)| sha256)
}
