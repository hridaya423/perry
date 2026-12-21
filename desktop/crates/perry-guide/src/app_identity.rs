//! Per-system table for the guide skills the macOS app keys by bundle identifier. The protected-app
//! list lives in `perry_core::protected_apps`, behind `TrustGuard::default()`.
//!
//! macOS keeps its bundle identifiers. Windows identifies an app by its executable file name and
//! Linux by its desktop entry ID, so each table lists only the direct equivalents that ship under a
//! known name. Apple apps and apps without a stable Windows or Linux name have no entry.

/// One app across the three systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppIdentity {
    pub macos: &'static str,
    pub windows: Option<&'static str>,
    pub linux: Option<&'static str>,
}

impl AppIdentity {
    /// The identifier on the system this build runs on.
    pub fn current(&self) -> Option<&'static str> {
        if cfg!(windows) {
            self.windows
        } else if cfg!(target_os = "linux") {
            self.linux
        } else {
            Some(self.macos)
        }
    }
}

const fn app(macos: &'static str, windows: Option<&'static str>, linux: Option<&'static str>) -> AppIdentity {
    AppIdentity { macos, windows, linux }
}

/// Apps with a bundled guide skill. Keys match `skills-manifest.json`.
pub const SKILL_APPS: [AppIdentity; 22] = [
    app("com.apple.finder", None, None),
    app("com.apple.Preview", None, None),
    app("com.apple.systempreferences", None, None),
    app("com.apple.Notes", None, None),
    app("com.apple.Safari", None, None),
    app("com.apple.mail", None, None),
    app("com.apple.iCal", None, None),
    app("com.apple.TextEdit", None, None),
    app("com.apple.Terminal", None, None),
    app("com.apple.Xcode", None, None),
    app("com.google.Chrome", Some("chrome.exe"), Some("google-chrome.desktop")),
    app("com.microsoft.VSCode", Some("Code.exe"), Some("code.desktop")),
    app("com.apple.MobileSMS", None, None),
    app("com.apple.Photos", None, None),
    app("com.figma.Desktop", Some("Figma.exe"), None),
    app("com.blackmagic-design.DaVinciResolve", Some("Resolve.exe"), Some("com.blackmagicdesign.resolve.desktop")),
    app("com.microsoft.Excel", Some("EXCEL.EXE"), None),
    app("notion.id", Some("Notion.exe"), None),
    app("com.tinyspeck.slackmacgap", Some("slack.exe"), Some("slack.desktop")),
    app("com.apple.iWork.Keynote", None, None),
    app("com.apple.FinalCut", None, None),
    app("com.apple.logic10", None, None),
];

/// The macOS bundle identifier of the app this system calls `app_id`, matched without case on
/// Windows, where file names ignore case.
pub fn macos_bundle_id(table: &[AppIdentity], app_id: &str) -> Option<&'static str> {
    table.iter().find_map(|entry| {
        let current = entry.current()?;
        let matches = if cfg!(windows) { current.eq_ignore_ascii_case(app_id) } else { current == app_id };
        matches.then_some(entry.macos)
    })
}
