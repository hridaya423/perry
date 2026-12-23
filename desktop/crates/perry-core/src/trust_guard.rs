use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{protected_apps, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrustTier {
    Green,
    Yellow,
    Orange,
    Red,
}

impl TrustTier {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Green => "green",
            Self::Yellow => "yellow",
            Self::Orange => "orange",
            Self::Red => "red",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionKind {
    MovePointer,
    HighlightElement,
    ReadWindow,
    TypeText,
    ClickControl,
    CreateFile,
    RenameFile,
    SendEmailOrMessage,
    MoveToTrash,
    OverwriteFile,
    EmptyTrash,
    MakePurchase,
    AccessCredentials,
    RunShellCommand,
}

impl ActionKind {
    pub const ALL: [ActionKind; 14] = [
        Self::MovePointer,
        Self::HighlightElement,
        Self::ReadWindow,
        Self::TypeText,
        Self::ClickControl,
        Self::CreateFile,
        Self::RenameFile,
        Self::SendEmailOrMessage,
        Self::MoveToTrash,
        Self::OverwriteFile,
        Self::EmptyTrash,
        Self::MakePurchase,
        Self::AccessCredentials,
        Self::RunShellCommand,
    ];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::MovePointer => "movePointer",
            Self::HighlightElement => "highlightElement",
            Self::ReadWindow => "readWindow",
            Self::TypeText => "typeText",
            Self::ClickControl => "clickControl",
            Self::CreateFile => "createFile",
            Self::RenameFile => "renameFile",
            Self::SendEmailOrMessage => "sendEmailOrMessage",
            Self::MoveToTrash => "moveToTrash",
            Self::OverwriteFile => "overwriteFile",
            Self::EmptyTrash => "emptyTrash",
            Self::MakePurchase => "makePurchase",
            Self::AccessCredentials => "accessCredentials",
            Self::RunShellCommand => "runShellCommand",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionDescriptor {
    pub kind: ActionKind,
    pub target_app_bundle_id: Option<String>,
    pub summary: String,
    pub shell_executable_path: Option<String>,
    pub path_inside_workspace: bool,
    pub target_path: Option<String>,
}

impl ActionDescriptor {
    pub fn new(kind: ActionKind, summary: impl Into<String>) -> Self {
        Self {
            kind,
            target_app_bundle_id: None,
            summary: summary.into(),
            shell_executable_path: None,
            path_inside_workspace: false,
            target_path: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowContext {
    pub app_bundle_id: String,
    pub title: String,
}

impl WindowContext {
    pub fn new(app_bundle_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self { app_bundle_id: app_bundle_id.into(), title: title.into() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardDecision {
    AllowAutonomous { tier: TrustTier },
    RequireConfirmation { tier: TrustTier, reason: String },
    Deny { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustGuard {
    pub blocked_bundle_ids: HashSet<String>,
    pub sensitive_title_keywords: HashSet<String>,
}

pub const DEFAULT_BLOCKED_BUNDLE_IDS: [&str; 7] = [
    "com.apple.KeychainAccess",
    "com.agilebits.onepassword-osx",
    "com.agilebits.onepassword7",
    "com.lastpass.LastPass",
    "com.bitwarden.desktop",
    "com.dashlane.dashlanephonehome",
    "com.keepersecurity.KeeperDesktop",
];

pub const DEFAULT_SENSITIVE_TITLE_KEYWORDS: [&str; 7] =
    ["checkout", "payment", "billing", "bank", "sign in", "log in", "password"];

impl Default for TrustGuard {
    /// Swift's `TrustGuard()`: the macOS defaults plus the protected apps and window titles of the
    /// system this build runs on (`protected_apps`).
    fn default() -> Self {
        Self::new(
            DEFAULT_BLOCKED_BUNDLE_IDS.into_iter().chain(protected_apps::current_protected_app_ids()),
            DEFAULT_SENSITIVE_TITLE_KEYWORDS
                .into_iter()
                .chain(protected_apps::current_protected_titles().iter().copied()),
        )
    }
}

impl TrustGuard {
    pub fn new<B, K>(blocked_bundle_ids: B, sensitive_title_keywords: K) -> Self
    where
        B: IntoIterator,
        B::Item: AsRef<str>,
        K: IntoIterator,
        K::Item: AsRef<str>,
    {
        Self {
            blocked_bundle_ids: blocked_bundle_ids.into_iter().map(|id| id.as_ref().to_lowercase()).collect(),
            sensitive_title_keywords: sensitive_title_keywords
                .into_iter()
                .map(|keyword| keyword.as_ref().to_lowercase())
                .collect(),
        }
    }

    pub fn classify(&self, action: &ActionDescriptor) -> TrustTier {
        match action.kind {
            ActionKind::MovePointer | ActionKind::HighlightElement | ActionKind::ReadWindow => TrustTier::Green,
            ActionKind::TypeText | ActionKind::ClickControl | ActionKind::CreateFile | ActionKind::RenameFile => {
                TrustTier::Yellow
            }
            ActionKind::SendEmailOrMessage | ActionKind::MoveToTrash | ActionKind::OverwriteFile => TrustTier::Orange,
            ActionKind::EmptyTrash | ActionKind::MakePurchase | ActionKind::AccessCredentials => TrustTier::Red,
            ActionKind::RunShellCommand if action.path_inside_workspace => TrustTier::Yellow,
            ActionKind::RunShellCommand => TrustTier::Red,
        }
    }

    pub fn is_window_blocked(&self, window: Option<&WindowContext>) -> bool {
        let Some(window) = window else { return false };
        let app_id = protected_apps::normalized_app_id(&window.app_bundle_id);
        if self.blocked_bundle_ids.contains(&app_id)
            || self
                .blocked_bundle_ids
                .iter()
                .any(|entry| entry.strip_suffix('*').is_some_and(|prefix| app_id.starts_with(prefix)))
        {
            return true;
        }
        let title = window.title.to_lowercase();
        self.sensitive_title_keywords.iter().any(|keyword| text::contains(&title, keyword))
    }

    pub fn decide(&self, action: &ActionDescriptor, target_window: Option<&WindowContext>) -> GuardDecision {
        if self.is_window_blocked(target_window) {
            return GuardDecision::Deny { reason: "target window is on the blocked list".into() };
        }
        match self.classify(action) {
            tier @ (TrustTier::Green | TrustTier::Yellow) => GuardDecision::AllowAutonomous { tier },
            tier @ TrustTier::Orange => {
                GuardDecision::RequireConfirmation { tier, reason: "irreversible action needs one confirmation".into() }
            }
            tier @ TrustTier::Red => GuardDecision::RequireConfirmation {
                tier,
                reason: "high-risk action requires explicit approval".into(),
            },
        }
    }
}
