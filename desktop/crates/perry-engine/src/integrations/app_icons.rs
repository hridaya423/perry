//! `BrandCatalog` (`IconViews.swift:173-197`): the mark each integration shows, and the installed
//! apps whose own icon it prefers, per system. Windows entries are executable file names or
//! AppUserModelIDs, matched without case; Linux entries are desktop entry IDs. Entries no system
//! ships under a known name are left out (plan section 6.3).

use perry_guide::app_identity::AppIdentity;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    Native,
    Rounded,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrandEntry {
    pub id: &'static str,
    pub apps: &'static [AppIdentity],
    pub asset: Option<&'static str>,
    pub tile: Tile,
}

impl BrandEntry {
    /// The installed-app identifiers to try on the system this build runs on, in order.
    pub fn installed_app_ids(&self) -> Vec<&'static str> {
        let mut ids = Vec::new();
        for id in self.apps.iter().filter_map(AppIdentity::current) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }
}

const fn app(macos: &'static str, windows: Option<&'static str>, linux: Option<&'static str>) -> AppIdentity {
    AppIdentity { macos, windows, linux }
}

pub const ENTRIES: [BrandEntry; 11] = [
    BrandEntry {
        id: "notion",
        apps: &[app("notion.id", Some("Notion.exe"), None)],
        asset: Some("brand-notion"),
        tile: Tile::Native,
    },
    BrandEntry {
        id: "slack",
        apps: &[app("com.tinyspeck.slackmacgap", Some("slack.exe"), Some("slack.desktop"))],
        asset: Some("brand-slack"),
        tile: Tile::Light,
    },
    BrandEntry {
        id: "linear",
        apps: &[app("com.linear", Some("Linear.exe"), None)],
        asset: Some("brand-linear"),
        tile: Tile::Rounded,
    },
    BrandEntry {
        id: "github",
        apps: &[app("com.github.GitHubClient", Some("GitHubDesktop.exe"), None)],
        asset: Some("brand-github"),
        tile: Tile::Dark,
    },
    BrandEntry {
        id: "google-drive",
        apps: &[app("com.google.drivefs", Some("GoogleDriveFS.exe"), None)],
        asset: Some("brand-google-drive"),
        tile: Tile::Native,
    },
    BrandEntry { id: "google-calendar", apps: &[], asset: Some("brand-google-calendar"), tile: Tile::Native },
    BrandEntry { id: "google-gmail", apps: &[], asset: Some("brand-google-gmail"), tile: Tile::Native },
    BrandEntry {
        id: "microsoft",
        apps: &[
            app("com.microsoft.Outlook", Some("OUTLOOK.EXE"), None),
            app(
                "com.microsoft.Outlook",
                Some("Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows"),
                None,
            ),
        ],
        asset: Some("brand-microsoft"),
        tile: Tile::Native,
    },
    BrandEntry { id: "apple-calendar", apps: &[app("com.apple.iCal", None, None)], asset: None, tile: Tile::Native },
    BrandEntry {
        id: "chatgpt",
        apps: &[app("com.openai.chat", Some("ChatGPT.exe"), None), app("com.openai.codex", None, None)],
        asset: None,
        tile: Tile::Native,
    },
    BrandEntry {
        id: "claude",
        apps: &[app("com.anthropic.claudefordesktop", Some("claude.exe"), None)],
        asset: None,
        tile: Tile::Native,
    },
];

pub fn entry(id: &str) -> Option<&'static BrandEntry> {
    ENTRIES.iter().find(|entry| entry.id == id)
}

/// The installed-app identifiers to look up for a brand mark, in order: the brand's apps, then `app_id`.
pub fn icon_candidates(id: &str, app_id: Option<&str>) -> Vec<String> {
    let mut candidates: Vec<String> =
        entry(id).map(BrandEntry::installed_app_ids).unwrap_or_default().into_iter().map(str::to_owned).collect();
    candidates.extend(app_id.map(str::to_owned));
    candidates
}
