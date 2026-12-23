use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use perry_guide::ax_models::AXSnapshot;
use perry_platform::code_identity::{CodeIdentity, ExpectedIdentity};

/// `ScreenTargetHint`: the window a request is about, as far as it is known.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScreenTargetHint {
    pub bundle_id: Option<String>,
    pub process_id: Option<i32>,
    pub window_id: Option<i64>,
    pub window_title: Option<String>,
}

/// `ScreenWindowTarget`: one resolved window.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenWindowTarget {
    pub bundle_id: String,
    pub process_id: i32,
    pub window_id: i64,
    pub connection_generation: u64,
    pub session_id: String,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub z_index: Option<i64>,
    pub is_on_screen: bool,
    pub is_on_current_space: bool,
}

impl ScreenWindowTarget {
    pub fn hint(&self) -> ScreenTargetHint {
        ScreenTargetHint {
            bundle_id: Some(self.bundle_id.clone()),
            process_id: Some(self.process_id),
            window_id: Some(self.window_id),
            window_title: Some(self.title.clone()),
        }
    }
}

/// `ScreenElementDetail`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenElementDetail {
    pub value: Option<String>,
}

/// `ScreenCapturedWindow`.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenCapturedWindow {
    pub target: ScreenWindowTarget,
    pub screenshot_data: Vec<u8>,
    pub screenshot_mime_type: String,
    pub accessibility_snapshot: Option<String>,
    pub accessibility_snapshot_model: Option<AXSnapshot>,
    pub snapshot_id: Option<String>,
    pub element_details: BTreeMap<String, ScreenElementDetail>,
    pub tree_complete: bool,
}

/// `ScreenDriverHealth`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenDriverHealth {
    pub ready: bool,
    pub summary: String,
}

/// `ScreenWorkerScope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenWorkerScope {
    Background,
    Foreground,
    Guide,
    Dictation,
    Health,
}

impl ScreenWorkerScope {
    pub fn capacity(self) -> usize {
        if self == Self::Background { 3 } else { 1 }
    }
}

/// `BackgroundTaskResource`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BackgroundTaskResource {
    Application(String),
    Workspace(String),
    Integration(String),
}

/// `ScreenWorkerError`, plus what a worker call can fail with on its way through the service:
/// a driver error, or the caller's cancellation (Swift's `CancellationError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenWorkerError {
    AdmissionClosed,
    CapacityReached,
    ResourceBusy,
    Retired,
    OperationDidNotStop,
    MaintenanceInsideWorker,
    Driver(ScreenDriverError),
    Cancelled,
}

impl std::fmt::Display for ScreenWorkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::AdmissionClosed => {
                "Perry is shutting down and can’t start screen control. Open Perry again to retry."
            }
            Self::CapacityReached => {
                "Perry is already running as many tasks as it can. Wait for one to finish, or stop one."
            }
            Self::ResourceBusy => "Another task is using that app. Wait for it to finish, or stop it.",
            Self::Retired => "Screen control for this task already ended. Start the task again.",
            Self::OperationDidNotStop => "Screen control didn’t stop when asked. Quit and reopen Perry.",
            Self::MaintenanceInsideWorker => {
                "Perry can’t restart screen control while a task is using it. Stop the task, then try again."
            }
            Self::Driver(error) => return error.fmt(f),
            Self::Cancelled => "The task was stopped.",
        })
    }
}

impl std::error::Error for ScreenWorkerError {}

impl From<ScreenDriverError> for ScreenWorkerError {
    fn from(error: ScreenDriverError) -> Self {
        Self::Driver(error)
    }
}

impl From<DriverError> for ScreenWorkerError {
    fn from(error: DriverError) -> Self {
        match error {
            DriverError::Screen(error) => Self::Driver(error),
            DriverError::Cancelled => Self::Cancelled,
        }
    }
}

/// What a driver client call fails with: a `ScreenDriverError`, or Swift's `CancellationError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverError {
    Screen(ScreenDriverError),
    Cancelled,
}

impl From<ScreenDriverError> for DriverError {
    fn from(error: ScreenDriverError) -> Self {
        Self::Screen(error)
    }
}

impl std::fmt::Display for DriverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Screen(error) => error.fmt(f),
            Self::Cancelled => f.write_str("The task was stopped."),
        }
    }
}

impl std::error::Error for DriverError {}

/// `ScreenDriverError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenDriverError {
    Unavailable,
    ProcessExited,
    RequestTimedOut,
    ProtocolFailure(String),
    ToolRejected(String),
    NoTargetWindow,
    NoScreenshot,
    TargetNotFound,
    StaleTarget,
    TargetSessionMismatch,
    ProtectedTarget,
    UnsupportedAction,
    TerminationUnconfirmed,
    TargetMismatch,
    ActionUnanswered,
    AppBusy,
    WindowNotInFront,
}

#[cfg(target_os = "macos")]
const UNAVAILABLE: &str =
    "Screen control couldn’t start. Check that Accessibility and Screen Recording are on for Perry in System Settings.";
#[cfg(windows)]
const UNAVAILABLE: &str =
    "Screen control couldn’t start. Open Perry from your desktop, not as administrator, then try again.";
#[cfg(all(unix, not(target_os = "macos")))]
const UNAVAILABLE: &str =
    "Screen control couldn’t start. Check that accessibility (AT-SPI) is on in your desktop settings.";

#[cfg(target_os = "macos")]
const NO_SCREENSHOT: &str = "I couldn’t capture that window. Check that Screen Recording is on for Perry.";
#[cfg(not(target_os = "macos"))]
const NO_SCREENSHOT: &str = "I couldn’t capture that window. Bring it on screen, then try again.";

impl ScreenDriverError {
    pub fn error_description(&self) -> String {
        match self {
            Self::Unavailable => UNAVAILABLE.into(),
            Self::ProcessExited => "Screen control stopped before it finished. Try again.".into(),
            Self::RequestTimedOut => "Screen control took too long to answer. Try again.".into(),
            Self::ProtocolFailure(_) => "Screen control sent an answer I couldn’t read. Try again.".into(),
            Self::ToolRejected(detail) if detail.is_empty() => "Screen control refused that action.".into(),
            Self::ToolRejected(detail) => detail.clone(),
            Self::NoTargetWindow => "I couldn’t tell which window to use. Click the window, then try again.".into(),
            Self::NoScreenshot => NO_SCREENSHOT.into(),
            Self::TargetNotFound => "I couldn’t find that control in the window anymore.".into(),
            Self::TargetSessionMismatch => {
                "That control is from an earlier look at the screen. I need to look again.".into()
            }
            Self::StaleTarget => "That control changed since I last looked. I need to look again.".into(),
            Self::ProtectedTarget => "I won’t look at or use a window that holds sensitive information.".into(),
            Self::UnsupportedAction => "I can’t do that in this window.".into(),
            Self::TerminationUnconfirmed => "I couldn’t confirm that screen control stopped.".into(),
            Self::TargetMismatch => {
                "The window changed since I made the plan, so I stopped instead of acting on the wrong window.".into()
            }
            Self::ActionUnanswered => "The app didn’t answer in time, so screen control restarted. The action may or may not have happened: look at the window again before the next step.".into(),
            Self::AppBusy => "The app took too long to answer, so I didn’t act. Try again.".into(),
            Self::WindowNotInFront => "Keys only reach the window in front, so I didn’t press them. Bring that window forward, then try again.".into(),
        }
    }

    pub fn is_stale_target(&self) -> bool {
        match self {
            Self::StaleTarget => true,
            Self::ToolRejected(detail) | Self::ProtocolFailure(detail) => {
                let normalized = detail.to_lowercase();
                normalized.contains("stale") || normalized.contains("snapshot")
            }
            _ => false,
        }
    }

    pub fn is_target_fact(&self) -> bool {
        matches!(
            self,
            Self::TargetMismatch
                | Self::TargetNotFound
                | Self::StaleTarget
                | Self::NoTargetWindow
                | Self::ProtectedTarget
                | Self::UnsupportedAction
                | Self::ToolRejected(_)
                | Self::AppBusy
                | Self::WindowNotInFront
        )
    }

    pub fn is_respawnable_read_failure(&self) -> bool {
        matches!(self, Self::ProcessExited | Self::RequestTimedOut)
    }
}

impl std::fmt::Display for ScreenDriverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.error_description())
    }
}

impl std::error::Error for ScreenDriverError {}

/// `ScreenCodeIdentity`. On macOS `Signed` is an Apple Developer ID signature (identifier and
/// team). On Windows it is an Authenticode signature: the identifier is the executable's file
/// stem and the team is the signer's subject. Linux binaries are never signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenCodeIdentity {
    Signed { identifier: String, team_identifier: String },
    UnsignedOrAdHoc,
}

impl ScreenCodeIdentity {
    pub fn read(path: &Path, reader: &dyn CodeIdentity) -> Option<ScreenCodeIdentity> {
        let resolved = resolved_path(path);
        let identity = reader.identity(&resolved).ok()?;
        let team_identifier = identity.signer.filter(|signer| !signer.is_empty())?;
        let identifier = resolved.file_stem()?.to_string_lossy().into_owned();
        Some(Self::Signed { identifier, team_identifier })
    }

    pub fn is_bundled(path: &Path, host: &Path) -> bool {
        let resolved: Vec<_> = resolved_path(path).components().map(|c| c.as_os_str().to_owned()).collect();
        let host: Vec<_> = resolved_path(host).components().map(|c| c.as_os_str().to_owned()).collect();
        resolved.len() > host.len() && resolved.starts_with(&host)
    }
}

/// One upstream release build of a bundled driver for one system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverPin {
    /// `std::env::consts::OS`.
    pub os: &'static str,
    /// `std::env::consts::ARCH`.
    pub arch: &'static str,
    pub version: &'static str,
    pub asset: &'static str,
    pub url: &'static str,
    pub archive_sha256: &'static str,
    /// The Authenticode signer the driver must carry, where the upstream build is signed.
    pub signer: Option<&'static str>,
    /// The driver inside the archive, and its SHA-256.
    pub binary: (&'static str, &'static str),
    /// A helper the driver starts from its own folder, and its SHA-256.
    pub helper: Option<(&'static str, &'static str)>,
}

impl DriverPin {
    pub fn for_this_system(pins: &'static [DriverPin]) -> Option<&'static DriverPin> {
        pins.iter().find(|pin| pin.os == std::env::consts::OS && pin.arch == std::env::consts::ARCH)
    }

    pub fn expected_identity(&self) -> ExpectedIdentity {
        ExpectedIdentity { signer: self.signer.map(str::to_owned), sha256: Some(self.binary.1.to_owned()) }
    }

    pub fn helper_name(&self) -> Option<&'static str> {
        self.helper.and_then(|(path, _)| path.rsplit('/').next())
    }

    /// Whether `executable` is this build: the driver's signer and SHA-256, and the helper beside
    /// it, which must be present, by its SHA-256.
    pub fn verify(&self, executable: &Path, code_identity: &dyn CodeIdentity) -> bool {
        let executable = resolved_path(executable);
        code_identity.verify(&executable, &self.expected_identity()).is_ok()
            && self.helper.is_none_or(|(_, sha256)| {
                let helper = resolved_path(&executable.with_file_name(self.helper_name().unwrap_or_default()));
                code_identity.verify(&helper, &ExpectedIdentity { signer: None, sha256: Some(sha256.into()) }).is_ok()
            })
    }
}

/// `resolvingSymlinksInPath().standardizedFileURL`: the real path of the longest existing
/// prefix, with the rest normalized lexically. Windows paths lose the verbatim prefix.
pub fn resolved_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    let mut existing = normalized.as_path();
    let mut rest = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            let mut real = strip_verbatim(real);
            for part in rest.iter().rev() {
                real.push(part);
            }
            return real;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                existing = parent;
            }
            _ => return normalized,
        }
    }
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path,
    }
}
