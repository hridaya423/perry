//! `BackgroundTaskContextStore`: what Perry remembers about each background task beside its
//! record, in `background-task-context.json` with a `.backup` copy.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use perry_core::date::Date;
use perry_core::json::{self, Format};
use perry_core::task_id::TaskId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundTaskMetadata {
    #[serde(rename = "targetAppBundleID", default, skip_serializing_if = "Option::is_none")]
    pub target_app_bundle_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_window_title: Option<String>,
    #[serde(rename = "targetProcessID", default, skip_serializing_if = "Option::is_none")]
    pub target_process_id: Option<i32>,
    #[serde(rename = "targetWindowID", default, skip_serializing_if = "Option::is_none")]
    pub target_window_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_routing_summary: Option<String>,
    #[serde(default = "Date::now")]
    pub created_at: Date,
}

impl BackgroundTaskMetadata {
    pub fn routed(summary: &str) -> Self {
        Self {
            target_app_bundle_id: None,
            target_window_title: None,
            target_process_id: None,
            target_window_id: None,
            workspace_path: None,
            runtime_routing_summary: Some(summary.to_owned()),
            created_at: Date::now(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundTaskContextRecovery {
    None,
    RestoredBackup,
    QuarantinedUnrecoverableFile,
}

type Values = BTreeMap<TaskId, BackgroundTaskMetadata>;

/// Swift encodes `[TaskID: Metadata]` as a flat array of key, value, key, value, because
/// `TaskID` is not a `String` key.
fn encode_values(values: &Values) -> Value {
    Value::Array(
        values
            .iter()
            .flat_map(|(id, metadata)| {
                [Value::String(id.raw_value().to_owned()), serde_json::to_value(metadata).unwrap_or(Value::Null)]
            })
            .collect(),
    )
}

fn decode_values(value: &Value) -> Result<Values, String> {
    let Value::Array(items) = value else { return Err("expected an array".into()) };
    if items.len() % 2 != 0 {
        return Err("odd number of dictionary items".into());
    }
    items
        .chunks(2)
        .map(|pair| {
            let id: TaskId = serde_json::from_value(pair[0].clone()).map_err(|error| error.to_string())?;
            let metadata = serde_json::from_value(pair[1].clone()).map_err(|error| error.to_string())?;
            Ok((id, metadata))
        })
        .collect()
}

fn decode_envelope(data: &[u8]) -> Result<Values, String> {
    let value: Value = json::decode(data).map_err(|_| "corrupt".to_owned())?;
    let schema = value.get("schemaVersion").and_then(Value::as_i64).ok_or("missing schemaVersion")?;
    let values = decode_values(value.get("values").ok_or("missing values")?)?;
    if schema != SCHEMA_VERSION {
        return Err(format!("unsupported background task context schema {schema}"));
    }
    Ok(values)
}

fn backup_path(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".backup");
    PathBuf::from(name)
}

fn quarantine(file: &Path) -> std::io::Result<()> {
    let stem = file.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let target = file.with_file_name(format!("{stem}.quarantined-{}.json", perry_core::uuid_string(Uuid::new_v4())));
    std::fs::rename(file, target)
}

/// Foundation's `.atomic` write: a sibling temporary file renamed over the target.
fn write_atomic(file: &Path, data: &[u8]) -> std::io::Result<()> {
    let temporary = file.with_file_name(format!(".{}.{}", perry_core::uuid_string(Uuid::new_v4()), "tmp"));
    std::fs::write(&temporary, data)?;
    std::fs::rename(&temporary, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

fn persist(values: &Values, file: &Path) -> Result<(), String> {
    let error = |error: std::io::Error| error.to_string();
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(error)?;
    }
    let envelope = serde_json::json!({ "schemaVersion": SCHEMA_VERSION, "values": encode_values(values) });
    let data = json::encode_value(&envelope, Format::PRETTY_SORTED);
    if file.exists() {
        let backup = backup_path(file);
        if backup.exists() {
            std::fs::remove_file(&backup).map_err(error)?;
        }
        std::fs::copy(file, &backup).map_err(error)?;
    }
    write_atomic(file, &data).map_err(error)
}

struct Loaded {
    values: Values,
    error: Option<String>,
    recovery: BackgroundTaskContextRecovery,
}

fn load(file: Option<&Path>) -> Loaded {
    let empty = |error: Option<String>, recovery| Loaded { values: Values::new(), error, recovery };
    let Some(file) = file else { return empty(None, BackgroundTaskContextRecovery::None) };
    if !file.exists() {
        return empty(None, BackgroundTaskContextRecovery::None);
    }
    let data = match std::fs::read(file) {
        Ok(data) => data,
        Err(error) => return empty(Some(error.to_string()), BackgroundTaskContextRecovery::None),
    };
    if let Ok(values) = decode_envelope(&data) {
        return Loaded { values, error: None, recovery: BackgroundTaskContextRecovery::None };
    }
    if let Some(legacy) = json::decode::<Value>(&data).ok().and_then(|value| decode_values(&value).ok()) {
        return match persist(&legacy, file) {
            Ok(()) => Loaded { values: legacy, error: None, recovery: BackgroundTaskContextRecovery::None },
            Err(error) => empty(Some(error), BackgroundTaskContextRecovery::None),
        };
    }
    let backup = backup_path(file);
    if let Err(error) = quarantine(file) {
        return empty(Some(error.to_string()), BackgroundTaskContextRecovery::None);
    }
    if !backup.exists() {
        return empty(None, BackgroundTaskContextRecovery::QuarantinedUnrecoverableFile);
    }
    let backup_data = match std::fs::read(&backup) {
        Ok(data) => data,
        Err(error) => return empty(Some(error.to_string()), BackgroundTaskContextRecovery::None),
    };
    match decode_envelope(&backup_data) {
        Ok(values) => match write_atomic(file, &backup_data) {
            Ok(()) => Loaded { values, error: None, recovery: BackgroundTaskContextRecovery::RestoredBackup },
            Err(error) => empty(Some(error.to_string()), BackgroundTaskContextRecovery::None),
        },
        Err(_) => match quarantine(&backup) {
            Ok(()) => empty(None, BackgroundTaskContextRecovery::QuarantinedUnrecoverableFile),
            Err(error) => empty(Some(error.to_string()), BackgroundTaskContextRecovery::None),
        },
    }
}

/// Main actor only.
pub struct BackgroundTaskContextStore {
    file: Option<PathBuf>,
    values: RefCell<Values>,
    load_error: RefCell<Option<String>>,
    recovery: BackgroundTaskContextRecovery,
}

impl BackgroundTaskContextStore {
    pub fn new(storage_directory: Option<&Path>) -> Self {
        let file = storage_directory.map(|directory| directory.join("background-task-context.json"));
        let loaded = load(file.as_deref());
        Self {
            file,
            values: RefCell::new(loaded.values),
            load_error: RefCell::new(loaded.error),
            recovery: loaded.recovery,
        }
    }

    pub fn save(&self, metadata: BackgroundTaskMetadata, id: &TaskId) -> Result<(), String> {
        let mut next = self.values.borrow().clone();
        next.insert(id.clone(), metadata);
        self.persist(&next)?;
        *self.values.borrow_mut() = next;
        Ok(())
    }

    pub fn metadata(&self, id: &TaskId) -> Option<BackgroundTaskMetadata> {
        self.values.borrow().get(id).cloned()
    }

    pub fn snapshot(&self) -> BTreeMap<TaskId, BackgroundTaskMetadata> {
        self.values.borrow().clone()
    }

    pub fn recovery_disposition(&self) -> BackgroundTaskContextRecovery {
        self.recovery
    }

    pub fn remove(&self, id: &TaskId) -> Result<(), String> {
        if !self.values.borrow().contains_key(id) {
            return Ok(());
        }
        let mut next = self.values.borrow().clone();
        next.remove(id);
        self.persist(&next)?;
        *self.values.borrow_mut() = next;
        Ok(())
    }

    pub fn wipe(&self) -> Result<bool, String> {
        if let Some(file) = &self.file
            && file.exists()
        {
            std::fs::remove_file(file).map_err(|error| error.to_string())?;
        }
        self.values.borrow_mut().clear();
        *self.load_error.borrow_mut() = None;
        Ok(true)
    }

    fn persist(&self, values: &Values) -> Result<(), String> {
        if let Some(error) = self.load_error.borrow().clone() {
            return Err(error);
        }
        match &self.file {
            Some(file) => persist(values, file),
            None => Ok(()),
        }
    }
}
