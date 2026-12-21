//! `TaskStore.swift`: `tasks.json`, its backup, and the rules every saved task must meet.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use perry_core::PersistenceError;
use perry_core::persisted_file_loader::{appending_extension, path_string, recover_corrupt_file};
use perry_core::task_id::TaskId;
use perry_platform::FileSystem;
use serde_json::Value;

use crate::codable::{DecodeError, Encoded, Keyed, compact, pretty_sorted};
use crate::task_error::TaskDecodeError;
use crate::task_plan::TaskPlan;
use crate::task_record::{RecordUpdate, TaskIntent, TaskLifecycleState, TaskRecord, TaskRecoveryDisposition};
use crate::workspace_journal::CurrentAction;

pub const CURRENT_VERSION: i64 = 5;

pub type TaskRecords = BTreeMap<TaskId, TaskRecord>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskStoreError {
    UnsupportedVersion(i64),
    TooManyTasks { limit: usize, actual: usize },
    DuplicateId(TaskId),
    TerminalTask(TaskId),
    InvalidState(TaskId, String),
}

impl fmt::Display for TaskStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion(version) => write!(f, "unsupported task persistence version {version}"),
            Self::TooManyTasks { limit, actual } => {
                write!(f, "task persistence contains {actual} tasks, maximum is {limit}")
            }
            Self::DuplicateId(id) => write!(f, "task persistence contains duplicate task ID {id}"),
            Self::TerminalTask(id) => write!(f, "task persistence contains terminal task {id}"),
            Self::InvalidState(id, reason) => write!(f, "task {id} has invalid persisted state: {reason}"),
        }
    }
}

impl std::error::Error for TaskStoreError {}

/// `PersistedTaskStore`: the versioned envelope of `tasks.json`.
#[derive(Debug, Clone)]
pub struct PersistedTaskStore {
    pub version: i64,
    pub tasks: Vec<TaskRecord>,
}

impl PersistedTaskStore {
    pub fn new(tasks: Vec<TaskRecord>) -> Self {
        Self { version: CURRENT_VERSION, tasks }
    }

    pub fn decode(data: &[u8]) -> Result<Self, TaskDecodeError> {
        Self::from_json(&crate::codable::parse(data)?)
    }

    pub fn from_json(value: &Value) -> Result<Self, TaskDecodeError> {
        let c = Keyed::new(value)?;
        let version: i64 = c.decode("version")?;
        if !(1..=CURRENT_VERSION).contains(&version) {
            return Err(TaskStoreError::UnsupportedVersion(version).into());
        }
        let stored = match c.raw("tasks") {
            None | Some(Value::Null) => return Err(DecodeError::Missing("tasks".into()).into()),
            Some(Value::Array(items)) => items,
            Some(_) => return Err(DecodeError::corrupt("expected an unkeyed container").into()),
        };
        let mut tasks = Vec::new();
        for element in stored {
            let plan_kind: Option<String> = Keyed::new(element)?.optional("planKind")?;
            if version < 3 || plan_kind.as_deref() == Some("legacy") {
                continue;
            }
            tasks.push(TaskRecord::decode_version(element, version)?);
        }
        Ok(Self { version, tasks })
    }

    pub fn to_json(&self) -> Result<Value, perry_runtimes::ExecutablePlanError> {
        let tasks = self.tasks.iter().map(TaskRecord::to_json).collect::<Result<Vec<_>, _>>()?;
        Ok(Encoded::new().put("version", self.version).put("tasks", Value::Array(tasks)).finish())
    }

    pub fn validated_records(&self, maximum_tasks: Option<usize>) -> Result<TaskRecords, TaskStoreError> {
        if !(1..=CURRENT_VERSION).contains(&self.version) {
            return Err(TaskStoreError::UnsupportedVersion(self.version));
        }
        if let Some(limit) = maximum_tasks
            && self.tasks.len() > limit
        {
            return Err(TaskStoreError::TooManyTasks { limit, actual: self.tasks.len() });
        }
        let mut records = TaskRecords::new();
        let mut approval_ids = BTreeSet::new();
        for record in &self.tasks {
            if records.contains_key(&record.id) {
                return Err(TaskStoreError::DuplicateId(record.id.clone()));
            }
            if let Some(journal) = &record.workspace_journal {
                let grant_ids = journal
                    .completed
                    .iter()
                    .map(|completed| completed.attempt.grant.id)
                    .chain(journal.current.as_ref().map(|current| current.attempt().grant.id));
                for grant_id in grant_ids {
                    if !approval_ids.insert(grant_id) {
                        return Err(TaskStoreError::InvalidState(
                            record.id.clone(),
                            "approval identity is reused across tasks".into(),
                        ));
                    }
                }
            }
            Self::validate(record)?;
            records.insert(record.id.clone(), record.clone());
        }
        Ok(records)
    }

    fn validate(record: &TaskRecord) -> Result<(), TaskStoreError> {
        let invalid = |reason: &str| TaskStoreError::InvalidState(record.id.clone(), reason.to_owned());
        let live_intent = record.intent == TaskIntent::None || record.intent == TaskIntent::Cancel;
        let checkpoint = &record.checkpoint;
        match record.state {
            TaskLifecycleState::Ready => {
                if !(matches!(record.plan, TaskPlan::Executable(_))
                    && record.workspace_journal.is_some()
                    && !checkpoint.has_uncertain_side_effect()
                    && live_intent
                    && checkpoint.in_flight_step_id.is_none()
                    && checkpoint.suspended_step_id.is_none())
                {
                    return Err(invalid("ready tasks require an approved action or verified receipt"));
                }
            }
            TaskLifecycleState::Queued => {
                if !(live_intent
                    && checkpoint.next_step_index == 0
                    && checkpoint.in_flight_step_id.is_none()
                    && checkpoint.suspended_step_id.is_none())
                {
                    return Err(invalid("queued tasks must have no pause intent or active checkpoint"));
                }
            }
            TaskLifecycleState::Running => {
                if !(live_intent && checkpoint.suspended_step_id.is_none()) {
                    return Err(invalid("running tasks cannot await approval"));
                }
                if matches!(record.plan, TaskPlan::Executable(_)) {
                    let journal = record.workspace_journal.as_ref();
                    let valid_dispatched =
                        journal.is_some_and(|journal| matches!(journal.current, Some(CurrentAction::Dispatched(_))));
                    let valid_prefix =
                        journal.is_some_and(|journal| journal.current.is_none() && !journal.completed.is_empty());
                    if !(valid_dispatched || valid_prefix) {
                        return Err(invalid(
                            "running executable tasks require a dispatched action or reportable prefix",
                        ));
                    }
                }
            }
            TaskLifecycleState::Paused => {
                if !(record.intent == TaskIntent::Pause || record.intent == TaskIntent::Cancel) {
                    return Err(invalid("paused tasks must be paused or cancelled"));
                }
            }
            TaskLifecycleState::Completed | TaskLifecycleState::Blocked => {
                let Some(journal) = &record.workspace_journal else {
                    return Err(invalid("terminal record without journal"));
                };
                if journal.current.is_some() {
                    return Err(invalid("terminal record with in-flight action"));
                }
                if journal.completed.is_empty() {
                    return Err(invalid("terminal record without receipts"));
                }
                if record.intent != TaskIntent::None {
                    return Err(invalid(&format!("terminal record with live intent {}", record.intent.raw_value())));
                }
                if checkpoint.has_uncertain_side_effect() {
                    return Err(invalid("terminal record with uncertain side effect"));
                }
            }
            TaskLifecycleState::Failed => return Err(TaskStoreError::TerminalTask(record.id.clone())),
        }
        Ok(())
    }
}

/// What `TaskStoreFile.load` read.
#[derive(Debug, Clone)]
pub struct LoadedTasks {
    pub records: TaskRecords,
    pub writes_blocked: bool,
    pub persistence_issue: Option<PersistenceError>,
}

fn sorted_store(records: &TaskRecords) -> PersistedTaskStore {
    PersistedTaskStore::new(records.values().cloned().collect())
}

/// `TaskStoreFile`.
pub struct TaskStoreFile;

impl TaskStoreFile {
    pub fn write(
        records: &TaskRecords,
        path: &Path,
        maximum_tasks: usize,
        files: &dyn FileSystem,
    ) -> Result<(), PersistenceError> {
        let directory = path.parent().unwrap_or(Path::new(""));
        files.create_dir_all(directory).map_err(|error| PersistenceError::CreateDirectoryFailed {
            path: path_string(directory),
            reason: error.to_string(),
        })?;
        let payload = sorted_store(records);
        let encode_failed = |reason: String| PersistenceError::EncodeFailed { path: path_string(path), reason };
        payload.validated_records(Some(maximum_tasks)).map_err(|error| encode_failed(error.to_string()))?;
        let data = pretty_sorted(&payload.to_json().map_err(|error| encode_failed(error.message().to_owned()))?);
        let write_failed = |reason: String| PersistenceError::WriteFailed { path: path_string(path), reason };
        if files.exists(path) {
            let backup = appending_extension(path, "backup");
            if files.exists(&backup) {
                let checked = files
                    .read(&backup)
                    .map_err(|error| error.to_string())
                    .and_then(|data| PersistedTaskStore::decode(&data).map_err(|error| error.localized_description()))
                    .and_then(|store| store.validated_records(None).map(|_| ()).map_err(|error| error.to_string()));
                if let Err(reason) = checked {
                    return Err(write_failed(
                        PersistenceError::ReadFailed { path: path_string(&backup), reason }.to_string(),
                    ));
                }
            }
            let current = files.read(path).map_err(|error| write_failed(error.to_string()))?;
            files.write_atomic(&backup, &current).map_err(|error| write_failed(error.to_string()))?;
        }
        files.write_atomic(path, &data).map_err(|error| write_failed(error.to_string()))
    }

    pub fn load(path: Option<&Path>, maximum_tasks: usize, files: &dyn FileSystem) -> LoadedTasks {
        let empty = || LoadedTasks { records: TaskRecords::new(), writes_blocked: false, persistence_issue: None };
        let Some(path) = path else { return empty() };
        if !files.exists(path) {
            if !files.exists(&appending_extension(path, "backup")) {
                return empty();
            }
            return Self::recover_or_restore(path, "primary task file is missing".into(), maximum_tasks, files);
        }
        let data = match files.read(path) {
            Ok(data) => data,
            Err(error) => {
                return Self::recover_or_restore(path, format!("read failed: {error}"), maximum_tasks, files);
            }
        };
        let decoded =
            PersistedTaskStore::decode(&data).and_then(|store| Ok(store.validated_records(Some(maximum_tasks))?));
        match decoded {
            Ok(records) => LoadedTasks { records, writes_blocked: false, persistence_issue: None },
            Err(TaskDecodeError::Store(TaskStoreError::UnsupportedVersion(version))) => LoadedTasks {
                records: TaskRecords::new(),
                writes_blocked: true,
                persistence_issue: Some(PersistenceError::ReadFailed {
                    path: path_string(path),
                    reason: format!(
                        "Task format version {version} is unsupported. Open this data with a compatible Perry version."
                    ),
                }),
            },
            Err(error) => Self::recover_or_restore(path, error.localized_description(), maximum_tasks, files),
        }
    }

    fn recover_or_restore(path: &Path, reason: String, maximum_tasks: usize, files: &dyn FileSystem) -> LoadedTasks {
        let recovered = if files.exists(path) {
            Self::recover_corrupt(path, reason, files)
        } else {
            LoadedTasks {
                records: TaskRecords::new(),
                writes_blocked: false,
                persistence_issue: Some(PersistenceError::ReadFailed { path: path_string(path), reason }),
            }
        };
        if recovered.writes_blocked {
            return recovered;
        }
        let backup = appending_extension(path, "backup");
        if !files.exists(&backup) {
            return recovered;
        }
        let restored = files
            .read(&backup)
            .map_err(|error| TaskDecodeError::Decoding(DecodeError::corrupt(error.to_string())))
            .and_then(|data| PersistedTaskStore::decode(&data))
            .and_then(|store| Ok(store.validated_records(Some(maximum_tasks))?));
        let records: TaskRecords = match restored {
            Ok(records) => records
                .into_iter()
                .map(|(id, record)| {
                    let intent = if record.cancellation_requested() { TaskIntent::Cancel } else { TaskIntent::Pause };
                    let updated = record.updating(RecordUpdate {
                        state: Some(TaskLifecycleState::Paused),
                        intent: Some(intent),
                        recovery_disposition: Some(TaskRecoveryDisposition::RestoredBackup),
                        ..RecordUpdate::default()
                    });
                    (id, updated)
                })
                .collect(),
            Err(TaskDecodeError::Store(TaskStoreError::UnsupportedVersion(version))) => {
                return LoadedTasks {
                    records: TaskRecords::new(),
                    writes_blocked: true,
                    persistence_issue: Some(PersistenceError::ReadFailed {
                        path: path_string(&backup),
                        reason: format!(
                            "Task backup format version {version} is unsupported. Open this data with a compatible Perry version."
                        ),
                    }),
                };
            }
            Err(error) => {
                let backup_recovery = Self::recover_corrupt(&backup, error.localized_description(), files);
                return LoadedTasks {
                    records: TaskRecords::new(),
                    writes_blocked: backup_recovery.writes_blocked,
                    persistence_issue: backup_recovery.persistence_issue,
                };
            }
        };
        let written = sorted_store(&records)
            .to_json()
            .map_err(|error| error.message().to_owned())
            .and_then(|value| files.write_atomic(path, &compact(&value)).map_err(|error| error.to_string()));
        match written {
            Ok(()) => LoadedTasks { records, writes_blocked: false, persistence_issue: recovered.persistence_issue },
            Err(reason) => LoadedTasks {
                records,
                writes_blocked: true,
                persistence_issue: Some(PersistenceError::WriteFailed { path: path_string(path), reason }),
            },
        }
    }

    fn recover_corrupt(path: &Path, reason: String, files: &dyn FileSystem) -> LoadedTasks {
        let load = recover_corrupt_file(path, reason, TaskRecords::new(), files);
        LoadedTasks {
            records: load.value,
            writes_blocked: load.writes_blocked,
            persistence_issue: load.persistence_issue,
        }
    }
}
