use std::path::{Path, PathBuf};
use std::sync::Arc;

use perry_platform::{FileSystem, StdFileSystem};
use serde::{Deserialize, Serialize};

use crate::persisted_file_loader::{self, appending_extension, path_string};
use crate::{Date, PersistenceError, TrustTier, date, json, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActivityOutcome {
    Allowed,
    Confirmed,
    Denied,
}

impl ActivityOutcome {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Confirmed => "confirmed",
            Self::Denied => "denied",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEntry {
    #[serde(with = "date::iso8601")]
    pub timestamp: Date,
    pub action_summary: String,
    #[serde(rename = "targetAppBundleID", default, skip_serializing_if = "Option::is_none")]
    pub target_app_bundle_id: Option<String>,
    pub tier: TrustTier,
    pub outcome: ActivityOutcome,
    pub reversible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
}

impl ActivityEntry {
    pub fn new(
        action_summary: impl Into<String>,
        target_app_bundle_id: Option<&str>,
        tier: TrustTier,
        outcome: ActivityOutcome,
        reversible: bool,
    ) -> Self {
        Self {
            timestamp: Date::now(),
            action_summary: action_summary.into(),
            target_app_bundle_id: target_app_bundle_id.map(str::to_owned),
            tier,
            outcome,
            reversible,
            verified: None,
        }
    }
}

const CURRENT_VERSION: i64 = 1;

#[derive(Serialize, Deserialize)]
struct PersistedActivityLog {
    #[serde(deserialize_with = "json::lenient_int")]
    version: i64,
    entries: Vec<ActivityEntry>,
}

fn decode_entries(data: &[u8]) -> Result<Vec<ActivityEntry>, String> {
    let envelope_error = match json::decode::<PersistedActivityLog>(data) {
        Ok(persisted) if persisted.version == CURRENT_VERSION => return Ok(persisted.entries),
        Ok(persisted) => format!("unsupported activity log persistence version {}", persisted.version),
        Err(error) => error.to_string(),
    };
    json::decode::<Vec<ActivityEntry>>(data).map_err(|_| envelope_error)
}

/// Every action Perry took or was refused, in `activity-log.json`.
pub struct ActivityLog {
    file_path: Option<PathBuf>,
    file_system: Arc<dyn FileSystem>,
    entries: Vec<ActivityEntry>,
    writes_blocked: bool,
    persistence_issue: Option<PersistenceError>,
}

impl ActivityLog {
    pub fn new(storage_directory: Option<&Path>) -> Self {
        Self::with_file_system(storage_directory, Arc::new(StdFileSystem))
    }

    pub fn with_file_system(storage_directory: Option<&Path>, file_system: Arc<dyn FileSystem>) -> Self {
        let Some(storage_directory) = storage_directory else {
            return Self {
                file_path: None,
                file_system,
                entries: Vec::new(),
                writes_blocked: false,
                persistence_issue: None,
            };
        };
        let file_path = storage_directory.join("activity-log.json");
        let loaded = persisted_file_loader::load(&file_path, file_system.as_ref(), Vec::new, decode_entries);
        Self {
            file_path: Some(file_path),
            file_system,
            entries: loaded.value,
            writes_blocked: loaded.writes_blocked,
            persistence_issue: loaded.persistence_issue,
        }
    }

    pub fn last_persistence_error(&self) -> Option<&PersistenceError> {
        self.persistence_issue.as_ref()
    }

    pub fn record(&mut self, entry: ActivityEntry) -> bool {
        let mut next_entries = self.entries.clone();
        next_entries.push(entry);
        if !self.persist(&next_entries) {
            return false;
        }
        self.entries = next_entries;
        true
    }

    pub fn snapshot(&self) -> Vec<ActivityEntry> {
        self.entries.clone()
    }

    pub fn search(&self, query: &str) -> Vec<ActivityEntry> {
        let needle = text::trim(query).to_lowercase();
        if needle.is_empty() {
            return self.entries.clone();
        }
        self.entries
            .iter()
            .filter(|entry| {
                let haystack = [
                    entry.action_summary.as_str(),
                    entry.target_app_bundle_id.as_deref().unwrap_or(""),
                    entry.tier.raw_value(),
                    entry.outcome.raw_value(),
                ]
                .join(" ")
                .to_lowercase();
                text::contains(&haystack, &needle)
            })
            .cloned()
            .collect()
    }

    pub fn export_data(&self) -> Result<Vec<u8>, serde_json::Error> {
        json::encode(&self.entries, json::Format::PRETTY_SORTED)
    }

    pub fn wipe(&mut self) -> bool {
        if !self.persist(&[]) {
            return false;
        }
        self.entries.clear();
        true
    }

    fn persist(&mut self, entries: &[ActivityEntry]) -> bool {
        let Some(file_path) = self.file_path.clone() else {
            self.persistence_issue = None;
            return true;
        };
        if self.writes_blocked {
            if self.file_system.exists(&file_path) {
                return false;
            }
            self.writes_blocked = false;
        }
        let directory = file_path.parent().unwrap_or(Path::new(""));
        if let Err(error) = self.file_system.create_dir_all(directory) {
            self.persistence_issue = Some(PersistenceError::CreateDirectoryFailed {
                path: path_string(directory),
                reason: error.to_string(),
            });
            return false;
        }
        let persisted = PersistedActivityLog { version: CURRENT_VERSION, entries: entries.to_vec() };
        let data = match json::encode(&persisted, json::Format::PRETTY_SORTED) {
            Ok(data) => data,
            Err(error) => {
                self.persistence_issue =
                    Some(PersistenceError::EncodeFailed { path: path_string(&file_path), reason: error.to_string() });
                return false;
            }
        };
        let written = (|| {
            if self.file_system.exists(&file_path) {
                let backup_path = appending_extension(&file_path, "backup");
                if self.file_system.exists(&backup_path) {
                    self.file_system.remove(&backup_path)?;
                }
                self.file_system.copy_file(&file_path, &backup_path)?;
            }
            self.file_system.write_atomic(&file_path, &data)
        })();
        match written {
            Ok(()) => {
                self.persistence_issue = None;
                true
            }
            Err(error) => {
                self.persistence_issue =
                    Some(PersistenceError::WriteFailed { path: path_string(&file_path), reason: error.to_string() });
                false
            }
        }
    }
}
