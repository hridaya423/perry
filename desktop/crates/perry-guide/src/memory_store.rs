//! `MemoryStore.swift`: opt-in local memory, as `memory.json` plus inspectable Markdown.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use perry_core::persisted_file_loader::{self, appending_extension, path_string};
use perry_core::{Date, PersistenceError};
use perry_platform::embedding::{NoEmbedder, TextEmbedder};
use perry_platform::{FileSystem, StdFileSystem};
use serde_json::Value;
use uuid::Uuid;

use crate::codable::{Decode, DecodeError, DecodeResult, Encoded, Keyed, compact};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    AboutYou,
    AppWorkflow,
    Preference,
    PastSession,
}

impl Category {
    pub const ALL: [Category; 4] = [Self::AboutYou, Self::AppWorkflow, Self::Preference, Self::PastSession];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::AboutYou => "aboutYou",
            Self::AppWorkflow => "appWorkflow",
            Self::Preference => "preference",
            Self::PastSession => "pastSession",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.raw_value() == raw)
    }
}

impl Decode for Category {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let raw = String::decode(value)?;
        Self::from_raw(&raw)
            .ok_or_else(|| DecodeError::corrupt(format!("Cannot initialize Category from invalid String value {raw}")))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemoryRecord {
    pub id: Uuid,
    pub category: Category,
    pub app_bundle_id: Option<String>,
    pub summary: String,
    pub created_at: Date,
    pub subject: Option<String>,
    pub expires_at: Option<Date>,
}

impl MemoryRecord {
    pub fn new(category: Category, summary: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            category,
            app_bundle_id: None,
            summary: summary.into(),
            created_at: Date::now(),
            subject: None,
            expires_at: None,
        }
    }

    pub fn with_app(mut self, app_bundle_id: impl Into<String>) -> Self {
        self.app_bundle_id = Some(app_bundle_id.into());
        self
    }

    pub fn with_subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    pub fn with_created_at(mut self, created_at: Date) -> Self {
        self.created_at = created_at;
        self
    }

    pub fn with_expires_at(mut self, expires_at: Date) -> Self {
        self.expires_at = Some(expires_at);
        self
    }

    pub fn with_id(mut self, id: Uuid) -> Self {
        self.id = id;
        self
    }

    pub fn is_live(&self, date: Date) -> bool {
        self.expires_at.is_none_or(|expires| expires > date)
    }

    pub fn to_json(&self) -> Value {
        Encoded::new()
            .put("id", crate::codable::uuid(self.id))
            .put("category", self.category.raw_value())
            .put_if_present("appBundleID", self.app_bundle_id.clone())
            .put("summary", self.summary.clone())
            .put("createdAt", crate::codable::date(self.created_at))
            .put_if_present("subject", self.subject.clone())
            .put_if_present("expiresAt", self.expires_at.map(crate::codable::date))
            .finish()
    }
}

impl Decode for MemoryRecord {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let c = Keyed::new(value)?;
        Ok(Self {
            id: c.decode("id")?,
            category: c.decode("category")?,
            app_bundle_id: c.optional("appBundleID")?,
            summary: c.decode("summary")?,
            created_at: c.decode("createdAt")?,
            subject: c.optional("subject")?,
            expires_at: c.optional("expiresAt")?,
        })
    }
}

/// `MemoryConfiguration`. A decoded file may lack a category, which then counts as off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryConfiguration {
    pub enabled: bool,
    pub category_toggles: BTreeMap<Category, bool>,
}

impl Default for MemoryConfiguration {
    fn default() -> Self {
        Self::new(false, BTreeMap::new())
    }
}

impl MemoryConfiguration {
    /// Every category not named in `category_toggles` is on.
    pub fn new(enabled: bool, category_toggles: BTreeMap<Category, bool>) -> Self {
        let category_toggles = Category::ALL
            .into_iter()
            .map(|category| (category, category_toggles.get(&category).copied().unwrap_or(true)))
            .collect();
        Self { enabled, category_toggles }
    }

    pub fn enabled() -> Self {
        Self::new(true, BTreeMap::new())
    }

    pub fn allows(&self, category: Category) -> bool {
        self.category_toggles.get(&category) == Some(&true)
    }

    /// A dictionary keyed by an enum encodes as a flat array of alternating keys and values.
    pub fn to_json(&self) -> Value {
        let toggles: Vec<Value> = self
            .category_toggles
            .iter()
            .flat_map(|(category, on)| [Value::from(category.raw_value()), Value::from(*on)])
            .collect();
        Encoded::new().put("enabled", self.enabled).put("categoryToggles", Value::Array(toggles)).finish()
    }
}

impl Decode for MemoryConfiguration {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let c = Keyed::new(value)?;
        let enabled = c.decode("enabled")?;
        let pairs: Vec<Value> = c.decode("categoryToggles")?;
        if !pairs.len().is_multiple_of(2) {
            return Err(DecodeError::corrupt(
                "Expected collection of key-value pairs; encountered odd-length array instead.",
            ));
        }
        let mut category_toggles = BTreeMap::new();
        for pair in pairs.chunks(2) {
            category_toggles.insert(Category::decode(&pair[0])?, bool::decode(&pair[1])?);
        }
        Ok(Self { enabled, category_toggles })
    }
}

const CURRENT_VERSION: i64 = 1;

struct State {
    configuration: MemoryConfiguration,
    records: Vec<MemoryRecord>,
    writes_blocked: bool,
    persistence_issue: Option<PersistenceError>,
}

pub struct MemoryStore {
    file_url: Option<PathBuf>,
    files: Arc<dyn FileSystem>,
    embedder: Arc<dyn TextEmbedder>,
    state: Mutex<State>,
}

fn decode_file(data: &[u8]) -> Result<(MemoryConfiguration, Vec<MemoryRecord>), String> {
    let value = crate::codable::parse(data).map_err(|error| error.to_string())?;
    let c = Keyed::new(&value).map_err(|error| error.to_string())?;
    if c.contains("version") {
        let version: Option<i64> = c.optional("version").map_err(|error| error.to_string())?;
        let Some(version) = version else { return Err("memory persistence envelope has no version".into()) };
        if version != CURRENT_VERSION {
            return Err(format!("unsupported memory persistence version {version}"));
        }
    }
    let configuration = c.decode("configuration").map_err(|error: DecodeError| error.to_string())?;
    let records = c.decode("records").map_err(|error: DecodeError| error.to_string())?;
    Ok((configuration, records))
}

impl MemoryStore {
    pub fn new(storage_directory: Option<&Path>, configuration: MemoryConfiguration) -> Self {
        Self::with_services(storage_directory, configuration, Arc::new(StdFileSystem), Arc::new(NoEmbedder))
    }

    pub fn with_services(
        storage_directory: Option<&Path>,
        configuration: MemoryConfiguration,
        files: Arc<dyn FileSystem>,
        embedder: Arc<dyn TextEmbedder>,
    ) -> Self {
        let file_url = storage_directory.map(|directory| directory.join("memory.json"));
        let fallback = (configuration.clone(), Vec::new());
        let state = match &file_url {
            Some(path) => {
                let loaded = persisted_file_loader::load(path, files.as_ref(), || fallback.clone(), decode_file);
                State {
                    configuration: loaded.value.0,
                    records: loaded.value.1,
                    writes_blocked: loaded.writes_blocked,
                    persistence_issue: loaded.persistence_issue,
                }
            }
            None => State { configuration, records: Vec::new(), writes_blocked: false, persistence_issue: None },
        };
        Self { file_url, files, embedder, state: Mutex::new(state) }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn last_persistence_error(&self) -> Option<PersistenceError> {
        self.state().persistence_issue.clone()
    }

    pub fn current_configuration(&self) -> MemoryConfiguration {
        self.state().configuration.clone()
    }

    pub fn set_configuration(&self, configuration: MemoryConfiguration) -> bool {
        let mut state = self.state();
        let records = state.records.clone();
        if !self.persist(&mut state, &configuration, &records, true) {
            return false;
        }
        state.configuration = configuration;
        true
    }

    pub fn remember(&self, record: MemoryRecord) -> bool {
        let mut state = self.state();
        if !state.configuration.enabled || !state.configuration.allows(record.category) {
            return false;
        }
        let mut next = state.records.clone();
        if let Some(subject) = &record.subject {
            next.retain(|existing| {
                !(existing.category == record.category && existing.subject.as_ref() == Some(subject))
            });
        }
        next.push(record);
        let configuration = state.configuration.clone();
        if !self.persist(&mut state, &configuration, &next, true) {
            return false;
        }
        state.records = next;
        true
    }

    pub fn forget(&self, id: Uuid) -> bool {
        let mut state = self.state();
        let next: Vec<MemoryRecord> = state.records.iter().filter(|record| record.id != id).cloned().collect();
        let configuration = state.configuration.clone();
        if !self.persist(&mut state, &configuration, &next, true) {
            return false;
        }
        state.records = next;
        true
    }

    pub fn recall(&self, category: Option<Category>, app_bundle_id: Option<&str>) -> Vec<MemoryRecord> {
        let state = self.state();
        Self::recall_from(&state, category, app_bundle_id)
    }

    fn recall_from(state: &State, category: Option<Category>, app_bundle_id: Option<&str>) -> Vec<MemoryRecord> {
        if !state.configuration.enabled {
            return Vec::new();
        }
        let now = Date::now();
        state
            .records
            .iter()
            .filter(|record| {
                state.configuration.allows(record.category)
                    && record.is_live(now)
                    && category.is_none_or(|category| record.category == category)
                    && app_bundle_id.is_none_or(|app| record.app_bundle_id.as_deref() == Some(app))
            })
            .cloned()
            .collect()
    }

    pub fn prompt_context(&self, app_bundle_id: Option<&str>, query: Option<&str>, limit: usize) -> Option<String> {
        let recalled: Vec<MemoryRecord> = {
            let state = self.state();
            Self::recall_from(&state, None, None)
                .into_iter()
                .filter(|record| record.app_bundle_id.is_none() || record.app_bundle_id.as_deref() == app_bundle_id)
                .collect()
        };
        let is_standing = |record: &MemoryRecord| record.category == Category::AboutYou && record.expires_at.is_none();
        let standing: Vec<MemoryRecord> = recalled.iter().filter(|record| is_standing(record)).cloned().collect();
        let mut chosen: Vec<MemoryRecord> = standing[standing.len().saturating_sub(limit)..].to_vec();
        let room = 8.min(limit as i64 - standing.len() as i64).max(0) as usize;
        if room > 0 {
            let rest = recalled.into_iter().filter(|record| !is_standing(record)).collect();
            chosen.extend(Self::ranked(rest, query, self.embedder.as_ref()).into_iter().take(room));
        }
        if chosen.is_empty() {
            return None;
        }
        if !query.is_some_and(|query| !query.is_empty()) {
            chosen.sort_by(|a, b| a.created_at.since_reference.total_cmp(&b.created_at.since_reference));
        }
        Some(chosen.iter().map(Self::line).collect::<Vec<_>>().join("\n"))
    }

    fn line(record: &MemoryRecord) -> String {
        let app = record.app_bundle_id.as_ref().map(|app| format!(" · {app}")).unwrap_or_default();
        format!("- [{}{app}] {}", record.category.raw_value(), record.summary)
    }

    /// Newest first; with a query and an embedder that answers, nearest in meaning first.
    pub fn ranked(records: Vec<MemoryRecord>, query: Option<&str>, embedder: &dyn TextEmbedder) -> Vec<MemoryRecord> {
        if records.len() < 2 {
            return records;
        }
        let mut recent = records;
        recent.sort_by(|a, b| b.created_at.since_reference.total_cmp(&a.created_at.since_reference));
        let Some(query) = query.filter(|query| !query.is_empty()) else { return recent };
        let mut scored: Vec<(f64, MemoryRecord)> = recent
            .into_iter()
            .map(|record| (embedder.distance(query, &record.summary).unwrap_or(f64::MAX), record))
            .collect();
        scored.sort_by(|a, b| a.0.total_cmp(&b.0));
        scored.into_iter().map(|(_, record)| record).collect()
    }

    pub fn wipe(&self) -> bool {
        let mut state = self.state();
        let configuration = state.configuration.clone();
        if !self.persist(&mut state, &configuration, &[], false) {
            return false;
        }
        state.records.clear();
        let Some(file_url) = &self.file_url else { return true };
        let directory = file_url.parent().map(Path::to_path_buf).unwrap_or_default();
        for name in ["PROFILE.md", "VOLATILE.md"] {
            let path = directory.join(name);
            if self.files.exists(&path)
                && let Err(error) = self.files.remove(&path)
            {
                state.persistence_issue =
                    Some(PersistenceError::RemoveFailed { path: path_string(&directory), reason: error.to_string() });
                return false;
            }
        }
        state.persistence_issue = None;
        true
    }

    pub fn snapshot(&self) -> Vec<MemoryRecord> {
        self.state().records.clone()
    }

    fn persist(
        &self,
        state: &mut State,
        configuration: &MemoryConfiguration,
        records: &[MemoryRecord],
        include_markdown: bool,
    ) -> bool {
        let Some(file_url) = &self.file_url else {
            state.persistence_issue = None;
            return true;
        };
        if state.writes_blocked {
            if self.files.exists(file_url) {
                return false;
            }
            state.writes_blocked = false;
        }
        let directory = file_url.parent().map(Path::to_path_buf).unwrap_or_default();
        if let Err(error) = self.files.create_dir_all(&directory) {
            state.persistence_issue = Some(PersistenceError::CreateDirectoryFailed {
                path: path_string(&directory),
                reason: error.to_string(),
            });
            return false;
        }
        let payload = Encoded::new()
            .put("version", CURRENT_VERSION)
            .put("configuration", configuration.to_json())
            .put("records", Value::Array(records.iter().map(MemoryRecord::to_json).collect()))
            .finish();
        let data = compact(&payload);
        if include_markdown {
            for (name, title, preference) in
                [("PROFILE.md", "Perry profile", true), ("VOLATILE.md", "Perry volatile context", false)]
            {
                let chosen: Vec<&MemoryRecord> =
                    records.iter().filter(|record| (record.category == Category::Preference) == preference).collect();
                let path = directory.join(name);
                if let Err(error) = self.files.write_atomic(&path, Self::markdown(&chosen, title).as_bytes()) {
                    state.persistence_issue =
                        Some(PersistenceError::WriteFailed { path: path_string(&path), reason: error.to_string() });
                    return false;
                }
            }
        }
        let written = (|| -> std::io::Result<()> {
            if self.files.exists(file_url) {
                let backup = appending_extension(file_url, "backup");
                if self.files.exists(&backup) {
                    self.files.remove(&backup)?;
                }
                self.files.copy_file(file_url, &backup)?;
            }
            self.files.write_atomic(file_url, &data)
        })();
        match written {
            Ok(()) => {
                state.persistence_issue = None;
                true
            }
            Err(error) => {
                state.persistence_issue =
                    Some(PersistenceError::WriteFailed { path: path_string(file_url), reason: error.to_string() });
                false
            }
        }
    }

    fn markdown(records: &[&MemoryRecord], title: &str) -> String {
        let mut sorted = records.to_vec();
        sorted.sort_by(|a, b| a.created_at.since_reference.total_cmp(&b.created_at.since_reference));
        let body: Vec<String> = sorted
            .iter()
            .map(|record| {
                let app = record.app_bundle_id.as_ref().map(|app| format!(" · {app}")).unwrap_or_default();
                let summary = record.summary.replace(['\r', '\n'], " ");
                format!("- [{}{app}] {summary}", record.category.raw_value())
            })
            .collect();
        format!("# {title}\n\n{}", if body.is_empty() { String::new() } else { body.join("\n") + "\n" })
    }
}
