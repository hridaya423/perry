use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::TimeZone;
use perry_platform::{FileSystem, StdFileSystem};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use crate::persisted_file_loader::{self, appending_extension, path_string};
use crate::{Date, PersistenceError, json, text, uuid_string};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TranscriptOutcome {
    Completed,
    Stopped,
    Failed,
}

impl TranscriptOutcome {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
        }
    }
}

/// Foundation's `UUID` coding: upper-case on write; on read only the hyphenated form, in either case.
mod uuid_coding {
    use super::*;
    use serde::de::Error as _;

    pub fn serialize<S: Serializer>(id: &Uuid, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&uuid_string(*id))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Uuid, D::Error> {
        let text = String::deserialize(deserializer)?;
        Uuid::try_parse(&text)
            .ok()
            .filter(|_| text.len() == 36)
            .ok_or_else(|| D::Error::custom(format!("Attempted to decode UUID from invalid UUID string. {text}")))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptEntry {
    #[serde(with = "uuid_coding")]
    pub id: Uuid,
    #[serde(rename = "sessionID", with = "uuid_coding")]
    pub session_id: Uuid,
    pub request: String,
    #[serde(rename = "appBundleID", default, skip_serializing_if = "Option::is_none")]
    pub app_bundle_id: Option<String>,
    pub summary: String,
    pub outcome: TranscriptOutcome,
    pub started_at: Date,
    pub finished_at: Date,
    pub steps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_route: Option<String>,
}

impl TranscriptEntry {
    pub fn duration(&self) -> f64 {
        self.finished_at.seconds_since(self.started_at).max(0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptExportFormat {
    Markdown,
    Csv,
}

const CURRENT_VERSION: i64 = 1;

#[derive(Serialize, Deserialize)]
struct PersistedTranscriptStore {
    #[serde(deserialize_with = "json::lenient_int")]
    version: i64,
    entries: Vec<TranscriptEntry>,
}

fn decode_entries(data: &[u8]) -> Result<Vec<TranscriptEntry>, String> {
    let persisted = json::decode::<PersistedTranscriptStore>(data).map_err(|error| error.to_string())?;
    if persisted.version != CURRENT_VERSION {
        return Err(format!("unsupported transcript persistence version {}", persisted.version));
    }
    Ok(persisted.entries)
}

fn markdown(entry: &TranscriptEntry, marker: &str) -> String {
    let app = entry.app_bundle_id.as_deref().unwrap_or("unknown app");
    let route = entry.provider_route.as_deref().unwrap_or("unknown route");
    let verification = match entry.verified {
        Some(true) => "verified",
        Some(false) => "not verified",
        None => "not requested",
    };
    let steps = if entry.steps.is_empty() {
        "- No executable steps".to_owned()
    } else {
        entry.steps.iter().map(|step| format!("- {step}")).collect::<Vec<_>>().join("\n")
    };
    format!(
        "{marker}\n## {request}\n\n- Session: `{session}`\n- App: `{app}`\n- Provider: {route}\n- Outcome: {outcome}\n- Started: {started}\n- Finished: {finished}\n- Duration: {duration:.2} seconds\n- Verification: {verification}\n\n{summary}\n\n### Steps\n\n{steps}",
        request = entry.request,
        session = uuid_string(entry.session_id),
        outcome = entry.outcome.raw_value(),
        started = entry.started_at.iso8601(),
        finished = entry.finished_at.iso8601(),
        duration = entry.duration(),
        summary = entry.summary,
    )
}

fn session_marker(entry: &TranscriptEntry) -> String {
    format!("<!-- perry-session:{} -->", uuid_string(entry.id))
}

fn csv_field(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

/// Finished requests: an index in `Transcripts/index.json` and a readable Markdown file per local day.
pub struct TranscriptStore<Tz: TimeZone = chrono::Local> {
    directory: Option<PathBuf>,
    file_system: Arc<dyn FileSystem>,
    time_zone: Tz,
    entries: Vec<TranscriptEntry>,
    writes_blocked: bool,
    persistence_issue: Option<PersistenceError>,
}

impl TranscriptStore<chrono::Local> {
    pub fn new(directory: Option<&Path>) -> Self {
        Self::with_file_system(directory, Arc::new(StdFileSystem), chrono::Local)
    }
}

impl<Tz: TimeZone> TranscriptStore<Tz> {
    pub fn with_file_system(directory: Option<&Path>, file_system: Arc<dyn FileSystem>, time_zone: Tz) -> Self {
        let directory = directory.map(|directory| directory.join("Transcripts"));
        let loaded = directory.as_ref().map(|directory| {
            persisted_file_loader::load(&directory.join("index.json"), file_system.as_ref(), Vec::new, decode_entries)
        });
        let (entries, writes_blocked, persistence_issue) = match loaded {
            Some(loaded) => (loaded.value, loaded.writes_blocked, loaded.persistence_issue),
            None => (Vec::new(), false, None),
        };
        Self { directory, file_system, time_zone, entries, writes_blocked, persistence_issue }
    }

    pub fn last_persistence_error(&self) -> Option<&PersistenceError> {
        self.persistence_issue.as_ref()
    }

    pub fn append(&mut self, entry: TranscriptEntry) -> bool {
        let mut next_entries = self.entries.clone();
        next_entries.retain(|existing| existing.id != entry.id);
        next_entries.push(entry.clone());
        next_entries.sort_by(|a, b| b.finished_at.partial_cmp(&a.finished_at).unwrap_or(std::cmp::Ordering::Equal));
        if !self.persist(&next_entries, &entry) {
            return false;
        }
        self.entries = next_entries;
        true
    }

    pub fn snapshot(&self) -> Vec<TranscriptEntry> {
        self.entries.clone()
    }

    pub fn search(&self, query: &str) -> Vec<TranscriptEntry> {
        let needle = text::trim(query).to_lowercase();
        if needle.is_empty() {
            return self.entries.clone();
        }
        self.entries
            .iter()
            .filter(|entry| {
                let haystack = [
                    entry.request.as_str(),
                    entry.app_bundle_id.as_deref().unwrap_or(""),
                    entry.summary.as_str(),
                    &entry.steps.join(" "),
                ]
                .join(" ")
                .to_lowercase();
                text::contains(&haystack, &needle)
            })
            .cloned()
            .collect()
    }

    pub fn export(&self, ids: &HashSet<Uuid>, format: TranscriptExportFormat) -> Vec<u8> {
        let mut selected: Vec<&TranscriptEntry> = self.entries.iter().filter(|entry| ids.contains(&entry.id)).collect();
        selected.sort_by(|a, b| a.finished_at.partial_cmp(&b.finished_at).unwrap_or(std::cmp::Ordering::Equal));
        match format {
            TranscriptExportFormat::Markdown => {
                selected.iter().map(|entry| markdown(entry, "")).collect::<Vec<_>>().join("\n").into_bytes()
            }
            TranscriptExportFormat::Csv => {
                let mut lines = vec![
                    "session_id,request,app,outcome,started_at,finished_at,duration_seconds,verified,provider_route,summary"
                        .to_owned(),
                ];
                lines.extend(selected.iter().map(|entry| {
                    [
                        uuid_string(entry.session_id),
                        entry.request.clone(),
                        entry.app_bundle_id.clone().unwrap_or_default(),
                        entry.outcome.raw_value().to_owned(),
                        entry.started_at.iso8601(),
                        entry.finished_at.iso8601(),
                        format!("{:.2}", entry.duration()),
                        entry.verified.map(|verified| verified.to_string()).unwrap_or_default(),
                        entry.provider_route.clone().unwrap_or_default(),
                        entry.summary.clone(),
                    ]
                    .iter()
                    .map(|field| csv_field(field))
                    .collect::<Vec<_>>()
                    .join(",")
                }));
                let mut csv = lines.join("\n");
                csv.push('\n');
                csv.into_bytes()
            }
        }
    }

    pub fn wipe(&mut self) -> bool {
        let Some(directory) = &self.directory else {
            self.entries.clear();
            self.persistence_issue = None;
            return true;
        };
        if self.file_system.exists(directory)
            && let Err(error) = self.file_system.remove(directory)
        {
            self.persistence_issue =
                Some(PersistenceError::RemoveFailed { path: path_string(directory), reason: error.to_string() });
            return false;
        }
        self.entries.clear();
        self.writes_blocked = false;
        self.persistence_issue = None;
        true
    }

    pub fn delete(&mut self, ids: &HashSet<Uuid>) -> bool {
        let doomed: Vec<&TranscriptEntry> = self.entries.iter().filter(|entry| ids.contains(&entry.id)).collect();
        if doomed.is_empty() {
            return true;
        }
        let remaining: Vec<TranscriptEntry> =
            self.entries.iter().filter(|entry| !ids.contains(&entry.id)).cloned().collect();

        if let Some(directory) = self.directory.clone() {
            let touched_names: BTreeSet<String> =
                doomed.iter().map(|entry| self.file_name(entry.finished_at)).collect();
            for name in touched_names {
                let path = directory.join(&name);
                let mut survivors: Vec<&TranscriptEntry> =
                    remaining.iter().filter(|entry| self.file_name(entry.finished_at) == name).collect();
                survivors
                    .sort_by(|a, b| a.finished_at.partial_cmp(&b.finished_at).unwrap_or(std::cmp::Ordering::Equal));
                let result = if survivors.is_empty() {
                    if self.file_system.exists(&path) { self.file_system.remove(&path) } else { Ok(()) }
                } else {
                    let content = survivors
                        .iter()
                        .map(|entry| markdown(entry, &session_marker(entry)))
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    self.file_system.write_atomic(&path, content.as_bytes())
                };
                if let Err(error) = result {
                    self.persistence_issue =
                        Some(PersistenceError::WriteFailed { path: path_string(&path), reason: error.to_string() });
                    return false;
                }
            }
        }

        if !self.persist_index(&remaining) {
            return false;
        }
        self.entries = remaining;
        true
    }

    fn persist(&mut self, entries: &[TranscriptEntry], entry: &TranscriptEntry) -> bool {
        let Some(directory) = self.directory.clone() else {
            self.persistence_issue = None;
            return true;
        };
        let index_path = directory.join("index.json");
        if self.writes_blocked {
            if self.file_system.exists(&index_path) {
                return false;
            }
            self.writes_blocked = false;
        }
        if let Err(error) = self.file_system.create_dir_all(&directory) {
            self.persistence_issue = Some(PersistenceError::CreateDirectoryFailed {
                path: path_string(&directory),
                reason: error.to_string(),
            });
            return false;
        }
        let recovery_issue = match self.persist_markdown(entry, &directory) {
            Ok(issue) => issue,
            Err(error) => {
                self.persistence_issue = Some(error);
                return false;
            }
        };
        if !self.persist_index(entries) {
            return false;
        }
        self.persistence_issue = recovery_issue;
        true
    }

    fn persist_index(&mut self, entries: &[TranscriptEntry]) -> bool {
        let Some(directory) = &self.directory else {
            self.persistence_issue = None;
            return true;
        };
        let index_path = directory.join("index.json");
        if self.writes_blocked {
            if self.file_system.exists(&index_path) {
                return false;
            }
            self.writes_blocked = false;
        }
        let persisted = PersistedTranscriptStore { version: CURRENT_VERSION, entries: entries.to_vec() };
        let data = match json::encode(&persisted, json::Format::COMPACT) {
            Ok(data) => data,
            Err(error) => {
                self.persistence_issue =
                    Some(PersistenceError::EncodeFailed { path: path_string(&index_path), reason: error.to_string() });
                return false;
            }
        };
        let written = (|| {
            if self.file_system.exists(&index_path) {
                let backup_path = appending_extension(&index_path, "backup");
                if self.file_system.exists(&backup_path) {
                    self.file_system.remove(&backup_path)?;
                }
                self.file_system.copy_file(&index_path, &backup_path)?;
            }
            self.file_system.write_atomic(&index_path, &data)
        })();
        match written {
            Ok(()) => true,
            Err(error) => {
                self.persistence_issue =
                    Some(PersistenceError::WriteFailed { path: path_string(&index_path), reason: error.to_string() });
                false
            }
        }
    }

    fn persist_markdown(
        &self,
        entry: &TranscriptEntry,
        directory: &Path,
    ) -> Result<Option<PersistenceError>, PersistenceError> {
        let path = directory.join(self.file_name(entry.finished_at));
        let mut recovery_issue = None;
        let existing = if self.file_system.exists(&path) {
            let read = self.file_system.read(&path).map_err(|error| error.to_string()).and_then(|data| {
                String::from_utf8(data).map_err(|_| {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    format!("The file “{name}” couldn’t be opened using text encoding Unicode (UTF-8).")
                })
            });
            match read {
                Ok(existing) => existing,
                Err(reason) => {
                    let quarantine_path = persisted_file_loader::quarantine(&path, self.file_system.as_ref())?;
                    recovery_issue = Some(PersistenceError::RecoveredCorruptFile {
                        path: path_string(&path),
                        quarantine_path: path_string(&quarantine_path),
                        reason,
                    });
                    String::new()
                }
            }
        } else {
            String::new()
        };
        let marker = session_marker(entry);
        if existing.contains(&marker) {
            return Ok(recovery_issue);
        }
        let separator = if existing.is_empty() { "" } else { "\n\n" };
        let content = format!("{existing}{separator}{}", markdown(entry, &marker));
        self.file_system
            .write_atomic(&path, content.as_bytes())
            .map_err(|error| PersistenceError::WriteFailed { path: path_string(&path), reason: error.to_string() })?;
        Ok(recovery_issue)
    }

    fn file_name(&self, date: Date) -> String {
        let seconds = date.unix().floor() as i64;
        let day = self.time_zone.timestamp_opt(seconds, 0).earliest().map(|local| local.date_naive());
        format!("{}.md", day.map(|day| day.format("%Y-%m-%d").to_string()).unwrap_or_default())
    }
}
