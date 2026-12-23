//! `AppSkillLibrary.swift`: per-app guide notes, bundled and user-written.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use perry_platform::FileSystem;
use perry_platform::defaults::{Defaults, JsonFileDefaults, MemoryDefaults};
use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

const MANIFEST: &str = include_str!("../resources/skills-manifest.json");

const RESOURCES: [(&str, &str); 22] = [
    ("com.apple.finder.md", include_str!("../resources/com.apple.finder.md")),
    ("com.apple.Preview.md", include_str!("../resources/com.apple.Preview.md")),
    ("com.apple.systempreferences.md", include_str!("../resources/com.apple.systempreferences.md")),
    ("com.apple.Notes.md", include_str!("../resources/com.apple.Notes.md")),
    ("com.apple.Safari.md", include_str!("../resources/com.apple.Safari.md")),
    ("com.apple.mail.md", include_str!("../resources/com.apple.mail.md")),
    ("com.apple.iCal.md", include_str!("../resources/com.apple.iCal.md")),
    ("com.apple.TextEdit.md", include_str!("../resources/com.apple.TextEdit.md")),
    ("com.apple.Terminal.md", include_str!("../resources/com.apple.Terminal.md")),
    ("com.apple.Xcode.md", include_str!("../resources/com.apple.Xcode.md")),
    ("com.google.Chrome.md", include_str!("../resources/com.google.Chrome.md")),
    ("com.microsoft.VSCode.md", include_str!("../resources/com.microsoft.VSCode.md")),
    ("com.apple.MobileSMS.md", include_str!("../resources/com.apple.MobileSMS.md")),
    ("com.apple.Photos.md", include_str!("../resources/com.apple.Photos.md")),
    ("com.figma.Desktop.md", include_str!("../resources/com.figma.Desktop.md")),
    ("com.blackmagic-design.DaVinciResolve.md", include_str!("../resources/com.blackmagic-design.DaVinciResolve.md")),
    ("com.microsoft.Excel.md", include_str!("../resources/com.microsoft.Excel.md")),
    ("notion.id.md", include_str!("../resources/notion.id.md")),
    ("com.tinyspeck.slackmacgap.md", include_str!("../resources/com.tinyspeck.slackmacgap.md")),
    ("com.apple.iWork.Keynote.md", include_str!("../resources/com.apple.iWork.Keynote.md")),
    ("com.apple.FinalCut.md", include_str!("../resources/com.apple.FinalCut.md")),
    ("com.apple.logic10.md", include_str!("../resources/com.apple.logic10.md")),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppSkillSource {
    Bundled,
    User,
}

impl AppSkillSource {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Bundled => "bundled",
            Self::User => "user",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSkill {
    pub id: String,
    pub bundle_id: String,
    pub display_name: String,
    pub body: String,
    pub source: AppSkillSource,
}

impl AppSkill {
    pub fn new(bundle_id: &str, body: &str, source: AppSkillSource, display_name: Option<&str>) -> Self {
        let display_name = display_name
            .map(str::to_owned)
            .or_else(|| bundle_id.split('.').rfind(|part| !part.is_empty()).map(str::to_owned))
            .unwrap_or_else(|| bundle_id.to_owned());
        Self { id: bundle_id.to_owned(), bundle_id: bundle_id.to_owned(), display_name, body: body.to_owned(), source }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppSkillError {
    InvalidBundleId,
    StorageUnavailable,
    EmptySkill,
    SkillTooLarge,
    /// The file write failed.
    WriteFailed,
}

impl std::fmt::Display for AppSkillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

impl std::error::Error for AppSkillError {}

struct BundledEntry {
    body: String,
    display_name: String,
}

/// Guide notes per app. On Windows and Linux an app's own identifier also finds the skill bundled
/// for its macOS twin, through `app_identity::SKILL_APPS`.
#[derive(Clone)]
pub struct AppSkillLibrary {
    bundled_skills: Arc<BTreeMap<String, BundledEntry>>,
    storage_directory: Option<PathBuf>,
    defaults: Arc<dyn Defaults>,
}

impl Default for AppSkillLibrary {
    fn default() -> Self {
        Self::new(None, standard_defaults())
    }
}

fn standard_defaults() -> Arc<dyn Defaults> {
    match JsonFileDefaults::user_path() {
        Some(path) => Arc::new(JsonFileDefaults::new(path, Arc::new(perry_platform::StdFileSystem))),
        None => Arc::new(MemoryDefaults::default()),
    }
}

const DISABLED_SKILLS_KEY: &str = "perry.skills.disabled";

impl AppSkillLibrary {
    pub const MAXIMUM_SKILL_BYTES: usize = 64 * 1024;

    pub fn new(storage_directory: Option<PathBuf>, defaults: Arc<dyn Defaults>) -> Self {
        Self { bundled_skills: Arc::new(load_bundled_skills()), storage_directory, defaults }
    }

    pub fn with_storage(storage_directory: impl Into<PathBuf>) -> Self {
        Self::new(Some(storage_directory.into()), standard_defaults())
    }

    pub fn skill(&self, bundle_id: Option<&str>) -> Option<AppSkill> {
        let bundle_id = normalized_bundle_id(bundle_id)?;
        if let Some(directory) = &self.storage_directory
            && let Some(body) = read_user_skill(&file_url(bundle_id, directory))
        {
            return Some(AppSkill::new(bundle_id, &body, AppSkillSource::User, None));
        }
        let key = if self.bundled_skills.contains_key(bundle_id) {
            bundle_id
        } else {
            crate::app_identity::macos_bundle_id(&crate::app_identity::SKILL_APPS, bundle_id)?
        };
        let entry = self.bundled_skills.get(key)?;
        Some(AppSkill::new(bundle_id, &entry.body, AppSkillSource::Bundled, Some(&entry.display_name)))
    }

    pub fn prompt_context(&self, bundle_id: Option<&str>) -> Option<String> {
        let normalized = normalized_bundle_id(bundle_id)?;
        if !self.is_enabled(normalized) {
            return None;
        }
        self.skill(Some(normalized)).map(|skill| skill.body)
    }

    pub fn all_skills(&self) -> Vec<AppSkill> {
        let user_skills = self.storage_directory.as_deref().map(load_user_skills).unwrap_or_default();
        let bundle_ids: BTreeSet<&String> = self.bundled_skills.keys().chain(user_skills.keys()).collect();
        bundle_ids.into_iter().filter_map(|bundle_id| self.skill(Some(bundle_id))).collect()
    }

    /// `all_skills()` under the app identifiers this system uses: a bundled skill is listed for
    /// its app's Windows or Linux twin, and one for an app with no twin here is left out.
    pub fn listed_skills(&self) -> Vec<AppSkill> {
        let user_skills = self.storage_directory.as_deref().map(load_user_skills).unwrap_or_default();
        let bundled = self.bundled_skills.keys().filter_map(|key| {
            if cfg!(target_os = "macos") {
                return Some(key.as_str());
            }
            crate::app_identity::SKILL_APPS.iter().find(|app| app.macos == key).and_then(|app| app.current())
        });
        let app_ids: BTreeSet<&str> = bundled.chain(user_skills.keys().map(String::as_str)).collect();
        app_ids.into_iter().filter_map(|app_id| self.skill(Some(app_id))).collect()
    }

    pub fn is_enabled(&self, bundle_id: &str) -> bool {
        let Some(normalized) = normalized_bundle_id(Some(bundle_id)) else { return false };
        !self.disabled().contains(normalized)
    }

    pub fn set_enabled(&self, enabled: bool, bundle_id: &str) {
        let Some(normalized) = normalized_bundle_id(Some(bundle_id)) else { return };
        let mut disabled = self.disabled();
        if enabled {
            disabled.remove(normalized);
        } else {
            disabled.insert(normalized.to_owned());
        }
        self.defaults.set_string_array(DISABLED_SKILLS_KEY, disabled.into_iter().collect());
    }

    fn disabled(&self) -> BTreeSet<String> {
        self.defaults.string_array(DISABLED_SKILLS_KEY).unwrap_or_default().into_iter().collect()
    }

    pub fn save(&self, body: &str, bundle_id: &str) -> Result<(), AppSkillError> {
        let normalized = normalized_bundle_id(Some(bundle_id)).ok_or(AppSkillError::InvalidBundleId)?;
        let storage_directory = self.storage_directory.as_ref().ok_or(AppSkillError::StorageUnavailable)?;
        let trimmed = perry_core::text::trim(body);
        if trimmed.is_empty() {
            return Err(AppSkillError::EmptySkill);
        }
        if trimmed.len() > Self::MAXIMUM_SKILL_BYTES {
            return Err(AppSkillError::SkillTooLarge);
        }
        let files = perry_platform::StdFileSystem;
        files.create_dir_all(&storage_directory.join("AppSkills")).map_err(|_| AppSkillError::WriteFailed)?;
        files
            .write_atomic(&file_url(normalized, storage_directory), trimmed.as_bytes())
            .map_err(|_| AppSkillError::WriteFailed)
    }
}

fn file_url(bundle_id: &str, directory: &Path) -> PathBuf {
    directory.join("AppSkills").join(format!("{bundle_id}.md"))
}

/// `normalizedBundleID`: trimmed, nonempty, only letters, numbers, `.`, `-` and `_`.
fn normalized_bundle_id(bundle_id: Option<&str>) -> Option<&str> {
    let value = perry_core::text::trim(bundle_id?);
    let valid = !value.is_empty()
        && value.graphemes(true).all(|character| {
            matches!(character, "." | "-" | "_")
                || character.chars().next().is_some_and(|first| first.is_alphabetic() || first.is_numeric())
        });
    valid.then_some(value)
}

fn load_bundled_skills() -> BTreeMap<String, BundledEntry> {
    let mut result = BTreeMap::new();
    let Ok(manifest) = serde_json::from_str::<Value>(MANIFEST) else { return result };
    if manifest.get("version").and_then(Value::as_i64) != Some(1) {
        return result;
    }
    let Some(entries) = manifest.get("skills").and_then(Value::as_array) else { return result };
    for entry in entries {
        let (Some(bundle_id), Some(display_name), Some(resource)) = (
            entry.get("bundleID").and_then(Value::as_str),
            entry.get("displayName").and_then(Value::as_str),
            entry.get("resource").and_then(Value::as_str),
        ) else {
            return BTreeMap::new();
        };
        if normalized_bundle_id(Some(bundle_id)) != Some(bundle_id)
            || perry_core::text::trim(display_name).is_empty()
            || !resource.ends_with(".md")
        {
            continue;
        }
        let Some((_, body)) = RESOURCES.iter().find(|(name, _)| *name == resource) else { continue };
        if body.len() > AppSkillLibrary::MAXIMUM_SKILL_BYTES {
            continue;
        }
        result.insert(
            bundle_id.to_owned(),
            BundledEntry { body: (*body).to_owned(), display_name: display_name.to_owned() },
        );
    }
    result
}

fn load_user_skills(directory: &Path) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(directory.join("AppSkills")) else { return result };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Some(bundle_id) = name.strip_suffix(".md").filter(|stem| !stem.is_empty()) else { continue };
        if normalized_bundle_id(Some(bundle_id)).is_none() {
            continue;
        }
        if let Some(body) = read_user_skill(&entry.path()) {
            result.insert(bundle_id.to_owned(), body);
        }
    }
    result
}

fn read_user_skill(path: &Path) -> Option<String> {
    let data = std::fs::read(path).ok()?;
    if data.len() > AppSkillLibrary::MAXIMUM_SKILL_BYTES {
        return None;
    }
    let body = String::from_utf8(data).ok()?;
    if perry_core::text::trim(&body).is_empty() {
        return None;
    }
    Some(body)
}
