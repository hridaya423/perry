use std::path::{Path, PathBuf};

use perry_platform::FileSystem;

use crate::PersistenceError;

#[derive(Debug, Clone, PartialEq)]
pub struct PersistedFileLoad<T> {
    pub value: T,
    pub writes_blocked: bool,
    pub persistence_issue: Option<PersistenceError>,
}

/// `url.path` for a file path.
pub fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `url.appendingPathExtension(ext)`.
pub fn appending_extension(path: &Path, extension: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(extension);
    path.with_file_name(name)
}

pub fn load<T>(
    path: &Path,
    file_system: &dyn FileSystem,
    fallback: impl Fn() -> T,
    decode: impl Fn(&[u8]) -> Result<T, String>,
) -> PersistedFileLoad<T> {
    if !file_system.exists(path) {
        return PersistedFileLoad { value: fallback(), writes_blocked: false, persistence_issue: None };
    }
    let data = match file_system.read(path) {
        Ok(data) => data,
        Err(error) => {
            return recover_corrupt_file_or_restore_backup(
                path,
                format!("read failed: {error}"),
                file_system,
                &fallback,
                &decode,
            );
        }
    };
    match decode(&data) {
        Ok(value) => PersistedFileLoad { value, writes_blocked: false, persistence_issue: None },
        Err(reason) => recover_corrupt_file_or_restore_backup(path, reason, file_system, &fallback, &decode),
    }
}

pub fn quarantine(path: &Path, file_system: &dyn FileSystem) -> Result<PathBuf, PersistenceError> {
    let quarantine_path =
        appending_extension(path, &format!("corrupt-{}", uuid::Uuid::new_v4().hyphenated().to_string().to_uppercase()));
    file_system
        .move_item(path, &quarantine_path)
        .map(|()| quarantine_path)
        .map_err(|error| PersistenceError::QuarantineFailed { path: path_string(path), reason: error.to_string() })
}

fn recover_corrupt_file_or_restore_backup<T>(
    path: &Path,
    reason: String,
    file_system: &dyn FileSystem,
    fallback: &impl Fn() -> T,
    decode: &impl Fn(&[u8]) -> Result<T, String>,
) -> PersistedFileLoad<T> {
    let recovered = recover_corrupt_file(path, reason, fallback(), file_system);
    if recovered.writes_blocked {
        return recovered;
    }
    let backup_path = appending_extension(path, "backup");
    if !file_system.exists(&backup_path) {
        return recovered;
    }
    let restored = file_system
        .read(&backup_path)
        .map_err(|error| error.to_string())
        .and_then(|data| decode(&data).map(|value| (data, value)));
    let (backup_data, value) = match restored {
        Ok(restored) => restored,
        Err(reason) => return recover_corrupt_file(&backup_path, reason, fallback(), file_system),
    };
    match file_system.write_atomic(path, &backup_data) {
        Ok(()) => PersistedFileLoad { value, writes_blocked: false, persistence_issue: recovered.persistence_issue },
        Err(error) => PersistedFileLoad {
            value,
            writes_blocked: true,
            persistence_issue: Some(PersistenceError::WriteFailed {
                path: path_string(path),
                reason: error.to_string(),
            }),
        },
    }
}

pub fn recover_corrupt_file<T>(
    path: &Path,
    reason: String,
    fallback: T,
    file_system: &dyn FileSystem,
) -> PersistedFileLoad<T> {
    match quarantine(path, file_system) {
        Ok(quarantine_path) => PersistedFileLoad {
            value: fallback,
            writes_blocked: false,
            persistence_issue: Some(PersistenceError::RecoveredCorruptFile {
                path: path_string(path),
                quarantine_path: path_string(&quarantine_path),
                reason,
            }),
        },
        Err(issue) => PersistedFileLoad { value: fallback, writes_blocked: true, persistence_issue: Some(issue) },
    }
}
