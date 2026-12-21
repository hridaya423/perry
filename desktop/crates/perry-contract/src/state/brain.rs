//! The `brain` slice: `BrainController`, `LocalBrain` and `KokoroInstaller`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// `BrainController.ModelChoice`, by raw value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
pub enum ModelChoice {
    #[default]
    #[serde(rename = "chatGPT")]
    ChatGpt,
    #[serde(rename = "claudeCode")]
    ClaudeCode,
    #[serde(rename = "acp")]
    Acp,
    #[serde(rename = "direct")]
    Direct,
    #[serde(rename = "local")]
    Local,
}

/// `CodexAccountStatus`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Account {
    SignedIn {
        email: String,
        plan: String,
    },
    SignedOut,
    #[default]
    Unknown,
}

/// `LocalModel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LocalModelRow {
    pub id: String,
    pub server: String,
    pub base_url: String,
    pub name: String,
    pub revision: Option<String>,
}

/// `ModelCapabilityProbe.Check`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CapabilityCheck {
    Passed,
    Failed { message: String },
    NotRun,
}

/// `ModelCapabilityProbe.Result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CapabilityResult {
    pub text: CapabilityCheck,
    pub vision: CapabilityCheck,
    pub tools: CapabilityCheck,
}

/// `BrainController.LocalCheckState` and `ProfileCheckState`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModelCheck {
    Checking,
    Checked { model: String, result: CapabilityResult },
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct KeyedCheck {
    pub id: String,
    pub check: ModelCheck,
}

/// `ModelProfile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ModelProfileRow {
    pub id: String,
    pub preset_id: String,
    pub base_url: String,
    pub model: String,
    pub fast_model: Option<String>,
    pub key_account: String,
    /// `BrainController.hasCredential`: a key is stored for `key_account`. Read from the secret
    /// store when the Brain page refreshes; true until then. Ignored on `add_profile`.
    #[serde(default)]
    pub has_key: bool,
}

/// `AcpAgent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AcpAgentRow {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub arguments: Vec<String>,
    #[serde(default)]
    pub environment: std::collections::BTreeMap<String, String>,
}

/// `SetupState`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SetupState {
    Ready { detail: String },
    NeedsSignIn,
    NotInstalled,
    Unchecked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ChoiceSetup {
    pub choice: ModelChoice,
    pub state: SetupState,
}

/// `LocalBrain.Phase`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LocalPhase {
    #[default]
    NotSetUp,
    Downloading {
        received: i64,
        total: i64,
    },
    Ready,
    Failed {
        message: String,
    },
}

/// Connect ChatGPT's Codex download on Windows and Linux, before sign-in starts. The Mac bundles
/// Codex and never shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CodexDownload {
    Downloading {
        received: i64,
        total: i64,
    },
    Unpacking,
    /// Codex's first start, until the sign-in page opens.
    Starting,
}

/// `KokoroInstaller`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct KokoroState {
    pub downloading: bool,
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct BrainSlice {
    pub selected_model: ModelChoice,
    pub is_signing_in: bool,
    pub sign_in_error: Option<String>,
    pub account: Account,
    pub local_models: Vec<LocalModelRow>,
    pub local_checks: Vec<KeyedCheck>,
    pub active_explanation: String,
    pub profiles: Vec<ModelProfileRow>,
    pub active_profile_id: Option<String>,
    pub profile_checks: Vec<KeyedCheck>,
    pub acp_agent: Option<AcpAgentRow>,
    pub setup_states: Vec<ChoiceSetup>,
    pub local_phase: LocalPhase,
    pub kokoro: KokoroState,
    /// `LocalBrainView.machineLine`.
    #[serde(default)]
    pub machine_line: String,
    /// `LocalModelList`'s rows, from `LocalBrain.offers(profile:)`.
    #[serde(default)]
    pub local_offers: Vec<LocalOfferRow>,
    /// The chosen offer's id (`LocalBrainView.rung`), downloaded by `SetUpLocalBrain`.
    #[serde(default)]
    pub local_chosen: Option<String>,
    /// Why the last API key could not be saved or removed, for the profile form; `None` after a
    /// change that worked. Plain text naming this system's secret store.
    #[serde(default)]
    pub profile_error: Option<String>,
    /// `CloudBrainList.installedAgents`: the known agents whose program is found, then the saved
    /// agent when it is installed and not one of them.
    #[serde(default)]
    pub installed_agents: Vec<AcpAgentRow>,
    /// The profile form's "Load list" (`ModelProfilesSection.loadModels`).
    #[serde(default)]
    pub profile_models: ProfileModelsState,
    /// `AcpAgentSection`'s "More coding agents".
    #[serde(default)]
    pub acp_registry: AcpRegistryState,
    /// `BrainSettingsPage`'s "Coding agents" card and Advanced rows: every coding agent Perry
    /// looked for, read on `RefreshSetupStates`.
    #[serde(default)]
    pub runtime_commands: Vec<RuntimeCommandRow>,
    /// `RuntimeSetupSnapshot.summary`, the card's footer; empty until the first look.
    #[serde(default)]
    pub runtime_summary: String,
    /// The Codex download Connect ChatGPT runs before sign-in; `None` once sign-in starts.
    #[serde(default)]
    pub codex_download: Option<CodexDownload>,
}

/// One `RuntimeSetupRecord`: its status, whether it is ready, whether it signs in inside Perry
/// and is not signed in yet, and `signInCommand.shellText` and `signOutCommand.shellText`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct RuntimeCommandRow {
    pub name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub sign_in_here: bool,
    pub sign_in: Option<String>,
    pub sign_out: Option<String>,
}

/// The answer to `list_profile_models`, with the request it answers so a form that moved to
/// another service can ignore it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct ProfileModelsState {
    pub preset_id: String,
    pub base_url: String,
    pub loading: bool,
    pub models: Vec<String>,
    pub error: Option<String>,
}

/// `AcpRegistryEntry.Availability`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AcpAvailabilityRow {
    Ready { agent: AcpAgentRow },
    Download,
    Unavailable { reason: String },
}

/// One `AcpRegistryList` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AcpRegistryRow {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub availability: AcpAvailabilityRow,
}

/// `AcpAgentSection`'s `registry`, `loadingRegistry`, `registryError` and `AcpRegistryList`'s
/// `installing`. `entries` is `None` until the list has been loaded.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct AcpRegistryState {
    pub entries: Option<Vec<AcpRegistryRow>>,
    pub loading: bool,
    pub installing: Option<String>,
    pub error: Option<String>,
}

/// One `LocalModelList` row.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct LocalOfferRow {
    pub id: String,
    pub title: String,
    pub model: String,
    pub detail: String,
    pub download: String,
    pub blocked: bool,
    pub best_for_this_machine: bool,
}
