//! Per-user preference values, in place of `UserDefaults`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};

use crate::FileSystem;

/// A per-user key-value store for small preference values.
pub trait Defaults: Send + Sync {
    /// `stringArray(forKey:)`: `None` when the key is missing or not an array of strings.
    fn string_array(&self, key: &str) -> Option<Vec<String>>;
    /// `set(_:forKey:)` with an array of strings.
    fn set_string_array(&self, key: &str, value: Vec<String>);
    /// `object(forKey:)`: the stored property-list value as JSON.
    fn object(&self, key: &str) -> Option<Value>;
    /// `set(_:forKey:)` with any property-list value.
    fn set_object(&self, key: &str, value: Value);
    /// `removeObject(forKey:)`.
    fn remove(&self, key: &str);
}

/// Defaults kept in one JSON object file, rewritten atomically on every change.
pub struct JsonFileDefaults {
    path: PathBuf,
    files: Arc<dyn FileSystem>,
    lock: Mutex<()>,
}

impl JsonFileDefaults {
    pub fn new(path: impl Into<PathBuf>, files: Arc<dyn FileSystem>) -> Self {
        Self { path: path.into(), files, lock: Mutex::new(()) }
    }

    /// The current user's defaults file: `%APPDATA%\\Perry\\defaults.json` on Windows,
    /// `$XDG_CONFIG_HOME/perry/defaults.json` (or `~/.config/perry/defaults.json`) elsewhere.
    pub fn user_path() -> Option<PathBuf> {
        if cfg!(windows) {
            let base = std::env::var_os("APPDATA")?;
            return Some(PathBuf::from(base).join("Perry").join("defaults.json"));
        }
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(base.join("perry").join("defaults.json"))
    }

    fn load(&self) -> Map<String, Value> {
        self.files
            .read(&self.path)
            .ok()
            .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
            .and_then(|value| match value {
                Value::Object(map) => Some(map),
                _ => None,
            })
            .unwrap_or_default()
    }
}

impl Defaults for JsonFileDefaults {
    fn string_array(&self, key: &str) -> Option<Vec<String>> {
        let _guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        string_array(self.load().get(key)?)
    }

    fn set_string_array(&self, key: &str, value: Vec<String>) {
        self.set_object(key, Value::from(value));
    }

    fn object(&self, key: &str) -> Option<Value> {
        let _guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        self.load().get(key).cloned()
    }

    fn set_object(&self, key: &str, value: Value) {
        self.change(|map| {
            map.insert(key.to_owned(), value);
        });
    }

    fn remove(&self, key: &str) {
        self.change(|map| {
            map.remove(key);
        });
    }
}

impl JsonFileDefaults {
    fn change(&self, edit: impl FnOnce(&mut Map<String, Value>)) {
        let _guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut map = self.load();
        edit(&mut map);
        if let Some(parent) = self.path.parent() {
            let _ = self.files.create_dir_all(parent);
        }
        if let Ok(data) = serde_json::to_vec_pretty(&Value::Object(map)) {
            let _ = self.files.write_atomic(&self.path, &data);
        }
    }
}

fn string_array(value: &Value) -> Option<Vec<String>> {
    value.as_array()?.iter().map(|item| item.as_str().map(str::to_owned)).collect()
}

/// Defaults held in memory only.
#[derive(Debug, Default)]
pub struct MemoryDefaults {
    values: Mutex<Map<String, Value>>,
}

impl Defaults for MemoryDefaults {
    fn string_array(&self, key: &str) -> Option<Vec<String>> {
        string_array(self.values.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(key)?)
    }

    fn set_string_array(&self, key: &str, value: Vec<String>) {
        self.set_object(key, Value::from(value));
    }

    fn object(&self, key: &str) -> Option<Value> {
        self.values.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(key).cloned()
    }

    fn set_object(&self, key: &str, value: Value) {
        self.values.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(key.to_owned(), value);
    }

    fn remove(&self, key: &str) {
        self.values.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(key);
    }
}
