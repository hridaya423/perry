//! `WorkspaceActionJournal.swift` and `WorkspaceExecutionJournal.swift`: the durable record of each
//! approved file action, decoded strictly.

use std::collections::BTreeSet;
use std::fmt;

use perry_core::action_policy::ApprovalScope;
use perry_runtimes::ExecutionError;
use perry_runtimes::execution_approval_grant::{ExecutionApprovalGrant, GrantScope};
use perry_runtimes::execution_plan::{ExecutionPlan, FileTransform, Operation, Postcondition};
use perry_runtimes::strict_json::FromJson;
use perry_runtimes::swift_text::same_text;
use perry_runtimes::workspace_file_runtime::{WorkspaceFileExecutionEffect, WorkspaceFileExecutionReceipt};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::codable::{Decode, DecodeError, Encoded};
use crate::task_error::TaskDecodeError;
use crate::task_record::TaskCheckpoint;

type JournalResult<T> = Result<T, TaskDecodeError>;

/// A keyed container whose keys must all be allowed: `WorkspaceJournalDecodingFields`.
struct StrictFields<'a> {
    map: &'a Map<String, Value>,
}

impl<'a> StrictFields<'a> {
    fn new(value: &'a Value, allowed: &[&str]) -> JournalResult<Self> {
        let map = crate::codable::object(value)?;
        let mut unknown: Vec<&str> = map.keys().map(String::as_str).filter(|key| !allowed.contains(key)).collect();
        if !unknown.is_empty() {
            unknown.sort_unstable();
            return Err(
                DecodeError::corrupt(format!("unknown workspace journal fields: {}", unknown.join(", "))).into()
            );
        }
        Ok(Self { map })
    }

    fn keys(&self) -> Vec<&'a str> {
        self.map.keys().map(String::as_str).collect()
    }

    fn value(&self, key: &str) -> JournalResult<&'a Value> {
        self.map.get(key).ok_or_else(|| DecodeError::Missing(key.into()).into())
    }

    fn decode<T: Decode>(&self, key: &str) -> JournalResult<T> {
        match self.map.get(key) {
            None | Some(Value::Null) => Err(DecodeError::Missing(key.into()).into()),
            Some(value) => Ok(T::decode(value)?),
        }
    }

    fn runtime<T: FromJson>(&self, key: &str) -> JournalResult<T> {
        match self.map.get(key) {
            None | Some(Value::Null) => Err(DecodeError::Missing(key.into()).into()),
            Some(value) => Ok(T::from_json(value)?),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attempt {
    pub id: Uuid,
    pub action_index: i64,
    pub grant: ExecutionApprovalGrant,
}

impl Attempt {
    pub fn new(action_index: usize, grant: ExecutionApprovalGrant) -> Self {
        Self { id: Uuid::new_v4(), action_index: action_index as i64, grant }
    }

    pub fn to_json(&self) -> Value {
        Encoded::new()
            .put("id", crate::codable::uuid(self.id))
            .put("actionIndex", self.action_index)
            .put("grant", self.grant.to_json())
            .finish()
    }

    pub fn decode(value: &Value) -> JournalResult<Self> {
        let fields = StrictFields::new(value, &["id", "actionIndex", "grant"])?;
        Ok(Self {
            id: fields.decode("id")?,
            action_index: fields.decode("actionIndex")?,
            grant: fields.runtime("grant")?,
        })
    }

    fn index(&self) -> Option<usize> {
        usize::try_from(self.action_index).ok()
    }
}

fn receipt_json(receipt: &WorkspaceFileExecutionReceipt) -> Result<Value, perry_runtimes::ExecutablePlanError> {
    receipt.to_json()
}

/// The legacy single-action journal, kept for task stores before version 5.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkspaceActionJournal {
    Prepared(Attempt),
    Dispatched(Attempt),
    Verified(Attempt, WorkspaceFileExecutionReceipt),
}

fn inconsistent(message: &str) -> ExecutionError {
    ExecutionError::new(message)
}

impl WorkspaceActionJournal {
    pub fn attempt(&self) -> &Attempt {
        match self {
            Self::Prepared(attempt) | Self::Dispatched(attempt) | Self::Verified(attempt, _) => attempt,
        }
    }

    pub fn to_json(&self) -> Result<Value, perry_runtimes::ExecutablePlanError> {
        Ok(match self {
            Self::Prepared(attempt) => {
                crate::codable::enum_value("prepared", Encoded::new().put("_0", attempt.to_json()))
            }
            Self::Dispatched(attempt) => {
                crate::codable::enum_value("dispatched", Encoded::new().put("_0", attempt.to_json()))
            }
            Self::Verified(attempt, receipt) => crate::codable::enum_value(
                "verified",
                Encoded::new().put("_0", attempt.to_json()).put("_1", receipt_json(receipt)?),
            ),
        })
    }

    pub fn decode(value: &Value) -> JournalResult<Self> {
        let fields = StrictFields::new(value, &["prepared", "dispatched", "verified"])?;
        let keys = fields.keys();
        let [name] = keys.as_slice() else {
            return Err(DecodeError::corrupt("workspace journal requires exactly one phase").into());
        };
        match *name {
            "prepared" | "dispatched" => {
                let payload = StrictFields::new(fields.value(name)?, &["_0"])?;
                let attempt = Attempt::decode(payload.value("_0")?)?;
                Ok(if *name == "prepared" { Self::Prepared(attempt) } else { Self::Dispatched(attempt) })
            }
            _ => {
                let payload = StrictFields::new(fields.value(name)?, &["_0", "_1"])?;
                let attempt = Attempt::decode(payload.value("_0")?)?;
                let receipt = WorkspaceFileExecutionReceipt::from_json(payload.value("_1")?)?;
                Ok(Self::Verified(attempt, receipt))
            }
        }
    }

    pub fn validate(&self, plan: &ExecutionPlan, checkpoint: &TaskCheckpoint) -> Result<(), ExecutionError> {
        let attempt = self.attempt();
        let Some(index) = attempt.index().filter(|index| *index < plan.actions().len()) else {
            return Err(inconsistent("workspace journal does not match its plan"));
        };
        if !same_text(attempt.grant.task_id.raw_value(), plan.task_id().raw_value())
            || attempt.grant.plan_id != plan.plan_id()
            || attempt.grant.plan_digest != plan.approval_digest()
        {
            return Err(inconsistent("workspace journal does not match its plan"));
        }
        let action = &plan.actions()[index];
        let command = match (&attempt.grant.scope, action.approval_requirement, &action.operation) {
            (GrantScope::Action(approved), ApprovalScope::Action, Operation::Transform { command, .. })
                if *approved == action.id =>
            {
                command
            }
            _ => return Err(inconsistent("workspace journal does not identify an approved file transform")),
        };
        let clean = checkpoint.suspended_step_id.is_none();
        match self {
            Self::Prepared(_) => {
                if !(checkpoint.next_step_index == index && checkpoint.in_flight_step_id.is_none() && clean) {
                    return Err(inconsistent("prepared workspace checkpoint is inconsistent"));
                }
            }
            Self::Dispatched(_) => {
                if !(checkpoint.next_step_index == index
                    && checkpoint.in_flight_step_id.as_deref() == Some(action.id.raw_value())
                    && clean)
                {
                    return Err(inconsistent("dispatched workspace checkpoint is inconsistent"));
                }
            }
            Self::Verified(_, receipt) => {
                let receipt_error = || inconsistent("verified workspace receipt is inconsistent");
                if !(checkpoint.next_step_index == index + 1
                    && checkpoint.in_flight_step_id.is_none()
                    && clean
                    && receipt.plan_id == plan.plan_id()
                    && receipt.action_id == action.id
                    && receipt.plan_digest == attempt.grant.plan_digest)
                {
                    return Err(receipt_error());
                }
                let ok = match (command, &receipt.effect) {
                    (
                        FileTransform::CreateUtf8File { path, contents },
                        WorkspaceFileExecutionEffect::CreatedFile { path: receipt_path, byte_count }
                        | WorkspaceFileExecutionEffect::Legacy { path: receipt_path, byte_count },
                    ) => receipt_path.as_bytes() == path.as_bytes() && *byte_count == contents.len() as i64,
                    (
                        FileTransform::CreateDirectory { path },
                        WorkspaceFileExecutionEffect::CreatedDirectory { path: receipt_path },
                    ) => receipt_path.as_bytes() == path.as_bytes(),
                    (
                        FileTransform::CreateDirectory { path },
                        WorkspaceFileExecutionEffect::Legacy { path: receipt_path, byte_count },
                    ) => receipt_path.as_bytes() == path.as_bytes() && *byte_count == 0,
                    (
                        FileTransform::Rename { path, destination },
                        WorkspaceFileExecutionEffect::Renamed {
                            source,
                            destination: receipt_destination,
                            device,
                            inode,
                        },
                    ) => {
                        matches!(action.postcondition, Postcondition::RenamedItem { device: d, inode: i } if d == *device && i == *inode)
                            && source.as_bytes() == path.as_bytes()
                            && receipt_destination.as_bytes() == destination.as_bytes()
                    }
                    (
                        FileTransform::Rename { destination, .. },
                        WorkspaceFileExecutionEffect::Legacy { path: receipt_path, byte_count },
                    ) => receipt_path.as_bytes() == destination.as_bytes() && *byte_count == 0,
                    (
                        FileTransform::MoveToTrash { path },
                        WorkspaceFileExecutionEffect::Trashed { source, device, inode, .. },
                    ) => {
                        matches!(action.postcondition, Postcondition::TrashedItem { device: d, inode: i } if d == *device && i == *inode)
                            && source.as_bytes() == path.as_bytes()
                    }
                    (
                        FileTransform::MoveToTrash { path },
                        WorkspaceFileExecutionEffect::Legacy { path: receipt_path, byte_count },
                    ) => receipt_path.as_bytes() == path.as_bytes() && *byte_count == 0,
                    (
                        FileTransform::RestoreFromTrash { entry_name, destination },
                        WorkspaceFileExecutionEffect::Restored { source, entry_name: receipt_entry, device, inode },
                    ) => {
                        matches!(action.postcondition, Postcondition::RenamedItem { device: d, inode: i } if d == *device && i == *inode)
                            && source.as_bytes() == destination.as_bytes()
                            && same_text(receipt_entry, entry_name)
                    }
                    _ => false,
                };
                if !ok {
                    return Err(receipt_error());
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceExecutionJournalError {
    CompletedIndexMismatch { expected: i64, actual: i64 },
    CurrentIndexMismatch { expected: i64, actual: i64 },
    CurrentAfterCompletedPlan,
    InvalidCompletedAction { index: usize },
    InvalidCurrentAction { index: usize },
    DuplicateAttempt(Uuid),
    DuplicateGrant(Uuid),
    CheckpointMismatch { expected: TaskCheckpoint, actual: TaskCheckpoint },
    LegacyMissingPrefix { index: i64 },
    InvalidLegacyJournal,
}

impl WorkspaceExecutionJournalError {
    fn code(&self) -> usize {
        match self {
            Self::CompletedIndexMismatch { .. } => 0,
            Self::CurrentIndexMismatch { .. } => 1,
            Self::CurrentAfterCompletedPlan => 2,
            Self::InvalidCompletedAction { .. } => 3,
            Self::InvalidCurrentAction { .. } => 4,
            Self::DuplicateAttempt(_) => 5,
            Self::DuplicateGrant(_) => 6,
            Self::CheckpointMismatch { .. } => 7,
            Self::LegacyMissingPrefix { .. } => 8,
            Self::InvalidLegacyJournal => 9,
        }
    }

    /// Swift numbers the cases of an enum with payloads after those without: payload cases first,
    /// in order, then the plain cases.
    pub fn localized_description(&self) -> String {
        let payload_order = [0, 1, 3, 4, 5, 6, 7, 8];
        let plain_order = [2, 9];
        let code = self.code();
        let swift_code = payload_order
            .iter()
            .position(|case| *case == code)
            .unwrap_or_else(|| payload_order.len() + plain_order.iter().position(|case| *case == code).unwrap_or(0));
        crate::task_error::generic_description("PerryGuide.WorkspaceExecutionJournalError", swift_code)
    }
}

impl fmt::Display for WorkspaceExecutionJournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CompletedIndexMismatch { expected, actual } => {
                write!(f, "completedIndexMismatch(expected: {expected}, actual: {actual})")
            }
            Self::CurrentIndexMismatch { expected, actual } => {
                write!(f, "currentIndexMismatch(expected: {expected}, actual: {actual})")
            }
            Self::CurrentAfterCompletedPlan => f.write_str("currentAfterCompletedPlan"),
            Self::InvalidCompletedAction { index } => write!(f, "invalidCompletedAction(index: {index})"),
            Self::InvalidCurrentAction { index } => write!(f, "invalidCurrentAction(index: {index})"),
            Self::DuplicateAttempt(id) => write!(f, "duplicateAttempt({})", perry_core::uuid_string(*id)),
            Self::DuplicateGrant(id) => write!(f, "duplicateGrant({})", perry_core::uuid_string(*id)),
            Self::CheckpointMismatch { expected, actual } => write!(
                f,
                "checkpointMismatch(expected: {}, actual: {})",
                expected.swift_description(),
                actual.swift_description()
            ),
            Self::LegacyMissingPrefix { index } => write!(f, "legacyMissingPrefix(index: {index})"),
            Self::InvalidLegacyJournal => f.write_str("invalidLegacyJournal"),
        }
    }
}

impl std::error::Error for WorkspaceExecutionJournalError {}

#[derive(Debug, Clone, PartialEq)]
pub struct CompletedAction {
    pub attempt: Attempt,
    pub receipt: WorkspaceFileExecutionReceipt,
}

impl CompletedAction {
    pub fn to_json(&self) -> Result<Value, perry_runtimes::ExecutablePlanError> {
        Ok(Encoded::new().put("attempt", self.attempt.to_json()).put("receipt", receipt_json(&self.receipt)?).finish())
    }

    fn decode(value: &Value) -> JournalResult<Self> {
        let fields = StrictFields::new(value, &["attempt", "receipt"])?;
        Ok(Self {
            attempt: Attempt::decode(fields.value("attempt")?)?,
            receipt: WorkspaceFileExecutionReceipt::from_json(fields.value("receipt")?)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CurrentAction {
    Prepared(Attempt),
    Dispatched(Attempt),
}

impl CurrentAction {
    pub fn attempt(&self) -> &Attempt {
        match self {
            Self::Prepared(attempt) | Self::Dispatched(attempt) => attempt,
        }
    }

    pub fn is_prepared(&self) -> bool {
        matches!(self, Self::Prepared(_))
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::Prepared(attempt) => {
                crate::codable::enum_value("prepared", Encoded::new().put("_0", attempt.to_json()))
            }
            Self::Dispatched(attempt) => {
                crate::codable::enum_value("dispatched", Encoded::new().put("_0", attempt.to_json()))
            }
        }
    }

    fn decode(value: &Value) -> JournalResult<Self> {
        let fields = StrictFields::new(value, &["prepared", "dispatched"])?;
        let keys = fields.keys();
        let [name] = keys.as_slice() else {
            return Err(DecodeError::corrupt("workspace execution journal requires exactly one current phase").into());
        };
        let payload = StrictFields::new(fields.value(name)?, &["_0"])?;
        let attempt = Attempt::decode(payload.value("_0")?)?;
        Ok(if *name == "prepared" { Self::Prepared(attempt) } else { Self::Dispatched(attempt) })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceExecutionJournal {
    pub completed: Vec<CompletedAction>,
    pub current: Option<CurrentAction>,
}

impl WorkspaceExecutionJournal {
    pub fn new(completed: Vec<CompletedAction>, current: Option<CurrentAction>) -> Self {
        Self { completed, current }
    }

    pub fn checkpoint(&self) -> TaskCheckpoint {
        let next_step_index = self.completed.len();
        match &self.current {
            Some(CurrentAction::Dispatched(attempt)) => TaskCheckpoint {
                next_step_index,
                in_flight_step_id: match &attempt.grant.scope {
                    GrantScope::Action(id) => Some(id.raw_value().to_owned()),
                    GrantScope::Plan => None,
                },
                suspended_step_id: None,
            },
            _ => TaskCheckpoint::at(next_step_index),
        }
    }

    pub fn to_json(&self) -> Result<Value, perry_runtimes::ExecutablePlanError> {
        let completed = self.completed.iter().map(CompletedAction::to_json).collect::<Result<Vec<_>, _>>()?;
        Ok(Encoded::new()
            .put("completed", Value::Array(completed))
            .put_if_present("current", self.current.as_ref().map(CurrentAction::to_json))
            .finish())
    }

    pub fn decode(value: &Value) -> JournalResult<Self> {
        let fields = StrictFields::new(value, &["completed", "current"])?;
        let completed = match fields.map.get("completed") {
            None | Some(Value::Null) => return Err(DecodeError::Missing("completed".into()).into()),
            Some(Value::Array(items)) => {
                items.iter().map(CompletedAction::decode).collect::<JournalResult<Vec<_>>>()?
            }
            Some(_) => return Err(DecodeError::corrupt("expected an array").into()),
        };
        let current = match fields.map.get("current") {
            Some(value) => Some(CurrentAction::decode(value)?),
            None => None,
        };
        Ok(Self { completed, current })
    }

    pub fn from_legacy(
        legacy: &WorkspaceActionJournal,
        plan: &ExecutionPlan,
        checkpoint: &TaskCheckpoint,
    ) -> Result<Self, WorkspaceExecutionJournalError> {
        legacy.validate(plan, checkpoint).map_err(|_| WorkspaceExecutionJournalError::InvalidLegacyJournal)?;
        if legacy.attempt().action_index != 0 {
            return Err(WorkspaceExecutionJournalError::LegacyMissingPrefix { index: legacy.attempt().action_index });
        }
        let journal = match legacy {
            WorkspaceActionJournal::Prepared(attempt) => {
                Self::new(Vec::new(), Some(CurrentAction::Prepared(attempt.clone())))
            }
            WorkspaceActionJournal::Dispatched(attempt) => {
                Self::new(Vec::new(), Some(CurrentAction::Dispatched(attempt.clone())))
            }
            WorkspaceActionJournal::Verified(attempt, receipt) => {
                Self::new(vec![CompletedAction { attempt: attempt.clone(), receipt: receipt.clone() }], None)
            }
        };
        journal.validate(plan, checkpoint).map_err(|_| WorkspaceExecutionJournalError::InvalidLegacyJournal)?;
        Ok(journal)
    }

    pub fn validate(
        &self,
        plan: &ExecutionPlan,
        checkpoint: &TaskCheckpoint,
    ) -> Result<(), WorkspaceExecutionJournalError> {
        let count = plan.actions().len();
        if self.completed.len() > count {
            return Err(WorkspaceExecutionJournalError::CompletedIndexMismatch {
                expected: count as i64,
                actual: self.completed.len() as i64,
            });
        }
        let mut attempt_ids = BTreeSet::new();
        let mut grant_ids = BTreeSet::new();
        for (index, completed) in self.completed.iter().enumerate() {
            let attempt = &completed.attempt;
            if attempt.action_index != index as i64 {
                return Err(WorkspaceExecutionJournalError::CompletedIndexMismatch {
                    expected: index as i64,
                    actual: attempt.action_index,
                });
            }
            if !attempt_ids.insert(attempt.id) {
                return Err(WorkspaceExecutionJournalError::DuplicateAttempt(attempt.id));
            }
            if !grant_ids.insert(attempt.grant.id) {
                return Err(WorkspaceExecutionJournalError::DuplicateGrant(attempt.grant.id));
            }
            WorkspaceActionJournal::Verified(attempt.clone(), completed.receipt.clone())
                .validate(plan, &TaskCheckpoint::at(index + 1))
                .map_err(|_| WorkspaceExecutionJournalError::InvalidCompletedAction { index })?;
        }
        if let Some(current) = &self.current {
            if self.completed.len() >= count {
                return Err(WorkspaceExecutionJournalError::CurrentAfterCompletedPlan);
            }
            let attempt = current.attempt();
            let index = self.completed.len();
            if attempt.action_index != index as i64 {
                return Err(WorkspaceExecutionJournalError::CurrentIndexMismatch {
                    expected: index as i64,
                    actual: attempt.action_index,
                });
            }
            if !attempt_ids.insert(attempt.id) {
                return Err(WorkspaceExecutionJournalError::DuplicateAttempt(attempt.id));
            }
            if !grant_ids.insert(attempt.grant.id) {
                return Err(WorkspaceExecutionJournalError::DuplicateGrant(attempt.grant.id));
            }
            let checked = match current {
                CurrentAction::Prepared(attempt) => {
                    WorkspaceActionJournal::Prepared(attempt.clone()).validate(plan, &TaskCheckpoint::at(index))
                }
                CurrentAction::Dispatched(attempt) => WorkspaceActionJournal::Dispatched(attempt.clone()).validate(
                    plan,
                    &TaskCheckpoint {
                        next_step_index: index,
                        in_flight_step_id: Some(plan.actions()[index].id.raw_value().to_owned()),
                        suspended_step_id: None,
                    },
                ),
            };
            checked.map_err(|_| WorkspaceExecutionJournalError::InvalidCurrentAction { index })?;
        }
        let expected = self.checkpoint();
        if *checkpoint != expected {
            return Err(WorkspaceExecutionJournalError::CheckpointMismatch { expected, actual: checkpoint.clone() });
        }
        Ok(())
    }
}
