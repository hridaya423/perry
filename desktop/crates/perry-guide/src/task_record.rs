//! `TaskRecord.swift`: one saved task, its checkpoint and its lifecycle rules.

use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_runtimes::execution_plan::{ExecutableAction, ExecutionPlan, FileTransform, Operation};
use perry_runtimes::strict_json::FromJson;
use perry_runtimes::swift_text::{debug_string, same_text};
use perry_runtimes::workspace_path::PathStyle;
use serde_json::Value;
use uuid::Uuid;

use crate::codable::{Decode, DecodeError, Encoded, Keyed};
use crate::task_error::TaskDecodeError;
use crate::task_plan::{AgentTaskPlan, TaskPlan};
use crate::workspace_journal::{CurrentAction, WorkspaceActionJournal, WorkspaceExecutionJournal};

macro_rules! raw_enum {
    ($name:ident { $($case:ident => $raw:literal),* $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($case),* }

        impl $name {
            pub fn raw_value(self) -> &'static str {
                match self { $(Self::$case => $raw),* }
            }

            pub fn from_raw(raw: &str) -> Option<Self> {
                match raw { $($raw => Some(Self::$case),)* _ => None }
            }
        }

        impl Decode for $name {
            fn decode(value: &Value) -> Result<Self, DecodeError> {
                let raw = String::decode(value)?;
                Self::from_raw(&raw).ok_or_else(|| {
                    DecodeError::corrupt(format!("Cannot initialize {} from invalid String value {raw}", stringify!($name)))
                })
            }
        }
    };
}

raw_enum!(TaskLifecycleState {
    Queued => "queued",
    Ready => "ready",
    Running => "running",
    Paused => "paused",
    Completed => "completed",
    Blocked => "blocked",
    Failed => "failed",
});
raw_enum!(TaskIntent { None => "none", Pause => "pause", Cancel => "cancel" });
raw_enum!(TaskRecoveryDisposition {
    Current => "current",
    RestoredBackup => "restoredBackup",
    StaleLegacyApproval => "staleLegacyApproval",
});

impl TaskLifecycleState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Blocked | Self::Failed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TaskCheckpoint {
    pub next_step_index: usize,
    pub in_flight_step_id: Option<String>,
    pub suspended_step_id: Option<String>,
}

impl TaskCheckpoint {
    pub fn at(next_step_index: usize) -> Self {
        Self { next_step_index, in_flight_step_id: None, suspended_step_id: None }
    }

    pub fn has_uncertain_side_effect(&self) -> bool {
        self.in_flight_step_id.is_some()
    }

    pub fn is_awaiting_approval(&self) -> bool {
        self.suspended_step_id.is_some()
    }

    /// `"\(checkpoint)"`.
    pub fn swift_description(&self) -> String {
        let optional = |value: &Option<String>| match value {
            Some(text) => format!("Optional({})", debug_string(text)),
            None => "nil".to_owned(),
        };
        format!(
            "PerryGuide.TaskCheckpoint(nextStepIndex: {}, inFlightStepID: {}, suspendedStepID: {})",
            self.next_step_index,
            optional(&self.in_flight_step_id),
            optional(&self.suspended_step_id)
        )
    }
}

/// A saved task. Two records are equal when they have the same ID and revision.
#[derive(Debug, Clone)]
pub struct TaskRecord {
    pub id: TaskId,
    pub revision: Uuid,
    pub plan: TaskPlan,
    pub state: TaskLifecycleState,
    pub checkpoint: TaskCheckpoint,
    pub intent: TaskIntent,
    pub recovery_disposition: TaskRecoveryDisposition,
    pub workspace_journal: Option<WorkspaceExecutionJournal>,
}

impl PartialEq for TaskRecord {
    fn eq(&self, other: &Self) -> bool {
        same_text(self.id.raw_value(), other.id.raw_value()) && self.revision == other.revision
    }
}

/// The fields `TaskRecord.updating` may change; `None` keeps the current value.
#[derive(Debug, Clone, Default)]
pub struct RecordUpdate {
    pub state: Option<TaskLifecycleState>,
    pub checkpoint: Option<TaskCheckpoint>,
    pub intent: Option<TaskIntent>,
    pub recovery_disposition: Option<TaskRecoveryDisposition>,
    pub workspace_journal: Option<WorkspaceExecutionJournal>,
}

fn corrupt(detail: &str) -> TaskDecodeError {
    DecodeError::corrupt(detail).into()
}

impl TaskRecord {
    pub fn new_executable(plan: ExecutionPlan) -> Self {
        Self::create(plan.task_id().clone(), TaskPlan::Executable(plan))
    }

    pub fn new_agent(plan: AgentTaskPlan, id: TaskId) -> Self {
        Self::create(id, TaskPlan::Agent(plan))
    }

    fn create(id: TaskId, plan: TaskPlan) -> Self {
        Self {
            id,
            revision: Uuid::new_v4(),
            plan,
            state: TaskLifecycleState::Queued,
            checkpoint: TaskCheckpoint::default(),
            intent: TaskIntent::None,
            recovery_disposition: TaskRecoveryDisposition::Current,
            workspace_journal: None,
        }
    }

    pub fn goal(&self) -> &str {
        self.plan.goal()
    }

    pub fn pause_requested(&self) -> bool {
        self.intent == TaskIntent::Pause
    }

    pub fn cancellation_requested(&self) -> bool {
        self.intent == TaskIntent::Cancel
    }

    pub fn is_terminal(&self) -> bool {
        self.state.is_terminal()
    }

    pub fn requires_reconciliation(&self) -> bool {
        self.checkpoint.has_uncertain_side_effect()
            || self.recovery_disposition == TaskRecoveryDisposition::RestoredBackup
            || self.recovery_disposition == TaskRecoveryDisposition::StaleLegacyApproval
    }

    pub fn executable_plan(&self) -> Option<&ExecutionPlan> {
        match &self.plan {
            TaskPlan::Executable(plan) => Some(plan),
            TaskPlan::Agent(_) => None,
        }
    }

    pub fn workspace_action_to_approve(&self) -> Option<&ExecutableAction> {
        if self.is_terminal()
            || self.cancellation_requested()
            || !matches!(
                self.recovery_disposition,
                TaskRecoveryDisposition::Current | TaskRecoveryDisposition::StaleLegacyApproval
            )
            || self.checkpoint.in_flight_step_id.is_some()
            || self.checkpoint.suspended_step_id.is_some()
        {
            return None;
        }
        let plan = self.executable_plan()?;
        let action = plan.actions().get(self.checkpoint.next_step_index)?;
        if action.approval_requirement != ApprovalScope::Action
            || !matches!(action.operation, Operation::Transform { .. })
        {
            return None;
        }
        match &self.workspace_journal {
            Some(journal) if self.recovery_disposition == TaskRecoveryDisposition::StaleLegacyApproval => {
                matches!(journal.current, Some(CurrentAction::Prepared(_))).then_some(action)
            }
            Some(journal) => (journal.current.is_none() && journal.completed.len() == self.checkpoint.next_step_index)
                .then_some(action),
            None => (self.checkpoint.next_step_index == 0).then_some(action),
        }
    }

    /// The file `WorkspaceTaskApprovalView` asks about: the task folder joined with the path, and the contents.
    pub fn file_to_approve(&self) -> Option<(String, String)> {
        let Operation::Transform { workspace, command: FileTransform::CreateUtf8File { path, contents } } =
            &self.workspace_action_to_approve()?.operation
        else {
            return None;
        };
        let file = workspace.appending(path, false);
        let shown = file
            .to_native(PathStyle::NATIVE)
            .map_or_else(|| file.standardized_path(), |native| native.to_string_lossy().into_owned());
        Some((shown, contents.clone()))
    }

    pub fn can_resume_workspace_task(&self) -> bool {
        if self.can_report_workspace_task() {
            return true;
        }
        if self.is_terminal()
            || self.requires_reconciliation()
            || self.cancellation_requested()
            || self.executable_plan().is_none()
        {
            return false;
        }
        let Some(journal) = &self.workspace_journal else { return false };
        journal.completed.len() == self.checkpoint.next_step_index
            && matches!(journal.current, Some(CurrentAction::Prepared(_)))
    }

    pub fn can_report_workspace_task(&self) -> bool {
        if self.is_terminal() || self.requires_reconciliation() {
            return false;
        }
        let (Some(plan), Some(journal)) = (self.executable_plan(), &self.workspace_journal) else { return false };
        if journal.current.is_some() || journal.completed.len() != self.checkpoint.next_step_index {
            return false;
        }
        if journal.completed.len() == plan.actions().len() {
            return true;
        }
        self.cancellation_requested() && !journal.completed.is_empty()
    }

    pub fn can_resume_agent_task(&self) -> bool {
        !self.is_terminal()
            && !self.requires_reconciliation()
            && !self.cancellation_requested()
            && matches!(self.plan, TaskPlan::Agent(_))
    }

    pub fn can_start_automatically(&self) -> bool {
        self.state == TaskLifecycleState::Ready && self.can_resume_workspace_task()
    }

    /// `updating(...)`: always a new revision; a journal can be replaced but never cleared.
    pub fn updating(&self, update: RecordUpdate) -> Self {
        Self {
            id: self.id.clone(),
            revision: Uuid::new_v4(),
            plan: self.plan.clone(),
            state: update.state.unwrap_or(self.state),
            checkpoint: update.checkpoint.unwrap_or_else(|| self.checkpoint.clone()),
            intent: update.intent.unwrap_or(self.intent),
            recovery_disposition: update.recovery_disposition.unwrap_or(self.recovery_disposition),
            workspace_journal: update.workspace_journal.or_else(|| self.workspace_journal.clone()),
        }
    }

    pub fn to_json(&self) -> Result<Value, perry_runtimes::ExecutablePlanError> {
        let mut encoded =
            Encoded::new().put("id", self.id.raw_value()).put("revision", crate::codable::uuid(self.revision));
        encoded = match &self.plan {
            TaskPlan::Executable(plan) => encoded.put("planKind", "executable").put("executionPlan", plan.to_json()),
            TaskPlan::Agent(agent) => encoded
                .put("planKind", "agent")
                .put("goal", agent.goal.clone())
                .put("agentThreadID", crate::codable::uuid(agent.thread_id)),
        };
        let journal = self.workspace_journal.as_ref().map(WorkspaceExecutionJournal::to_json).transpose()?;
        Ok(encoded
            .put("state", self.state.raw_value())
            .put("nextStepIndex", self.checkpoint.next_step_index as i64)
            .put_if_present("inFlightStepID", self.checkpoint.in_flight_step_id.clone())
            .put_if_present("suspendedStepID", self.checkpoint.suspended_step_id.clone())
            .put("intent", self.intent.raw_value())
            .put("recoveryDisposition", self.recovery_disposition.raw_value())
            .put_if_present("workspaceJournal", journal)
            .finish())
    }

    pub fn decode(value: &Value) -> Result<Self, TaskDecodeError> {
        Self::decode_version(value, crate::task_store::CURRENT_VERSION)
    }

    pub fn decode_version(value: &Value, store_version: i64) -> Result<Self, TaskDecodeError> {
        let c = Keyed::new(value)?;
        let id: TaskId = match c.raw("id") {
            None | Some(Value::Null) => return Err(DecodeError::Missing("id".into()).into()),
            Some(raw) => {
                serde_json::from_value(raw.clone()).map_err(|error| DecodeError::corrupt(error.to_string()))?
            }
        };
        let revision: Uuid = c.decode("revision")?;
        let kind: String = c.decode("planKind")?;
        let plan = match kind.as_str() {
            "executable" => {
                if c.contains("goal") || c.contains("agentThreadID") {
                    return Err(corrupt("executable task cannot contain agent plan fields"));
                }
                let executable = match c.raw("executionPlan") {
                    None | Some(Value::Null) => return Err(DecodeError::Missing("executionPlan".into()).into()),
                    Some(raw) => ExecutionPlan::from_json(raw)?,
                };
                if !same_text(executable.task_id().raw_value(), id.raw_value()) {
                    return Err(corrupt("task and executable plan identities differ"));
                }
                TaskPlan::Executable(executable)
            }
            "agent" => {
                if c.contains("executionPlan") {
                    return Err(corrupt("agent task cannot contain execution-plan fields"));
                }
                TaskPlan::Agent(AgentTaskPlan { goal: c.decode("goal")?, thread_id: c.decode("agentThreadID")? })
            }
            _ => return Err(corrupt("unknown task plan representation")),
        };
        let state: TaskLifecycleState = c.decode("state")?;
        let next_step_index: i64 = c.decode("nextStepIndex")?;
        let next_step_index = usize::try_from(next_step_index)
            .ok()
            .filter(|index| *index <= plan.action_count())
            .ok_or_else(|| corrupt("checkpoint is outside the plan"))?;
        let in_flight_step_id: Option<String> = c.optional("inFlightStepID")?;
        let suspended_step_id: Option<String> = c.optional("suspendedStepID")?;
        if in_flight_step_id.is_some() && suspended_step_id.is_some() {
            return Err(corrupt("a checkpoint cannot be in flight and awaiting approval"));
        }
        if let Some(step_id) = in_flight_step_id.as_ref().or(suspended_step_id.as_ref()) {
            let ids = plan.action_ids();
            if !(next_step_index < plan.action_count() && same_text(&ids[next_step_index], step_id)) {
                return Err(corrupt("checkpoint step does not match the next plan step"));
            }
        }
        let intent: TaskIntent = c.decode("intent")?;
        let checkpoint = TaskCheckpoint { next_step_index, in_flight_step_id, suspended_step_id };
        let journal_value = c.raw("workspaceJournal").filter(|value| !value.is_null());
        let journal = match journal_value {
            None => None,
            Some(raw) if store_version >= 5 => Some(WorkspaceExecutionJournal::decode(raw)?),
            Some(raw) => {
                let stored = WorkspaceActionJournal::decode(raw)?;
                let TaskPlan::Executable(executable) = &plan else {
                    return Err(corrupt("agent task cannot contain a workspace journal"));
                };
                Some(WorkspaceExecutionJournal::from_legacy(&stored, executable, &checkpoint)?)
            }
        };
        if let Some(journal) = &journal {
            let TaskPlan::Executable(executable) = &plan else {
                return Err(corrupt("agent task cannot contain a workspace journal"));
            };
            journal.validate(executable, &checkpoint)?;
            if !valid_lifecycle(journal, executable, state, intent) {
                return Err(corrupt("workspace journal phase does not match task lifecycle"));
            }
        } else if matches!(plan, TaskPlan::Executable(_))
            && (next_step_index != 0
                || checkpoint.in_flight_step_id.is_some()
                || checkpoint.suspended_step_id.is_some())
        {
            return Err(corrupt("executable checkpoint requires a journal"));
        }
        let decoded_disposition: TaskRecoveryDisposition = c.decode("recoveryDisposition")?;
        let stale_legacy_approval = journal
            .as_ref()
            .and_then(|journal| journal.current.as_ref())
            .is_some_and(|current| current.attempt().grant.requires_reapproval);
        let recovery_disposition = if decoded_disposition == TaskRecoveryDisposition::RestoredBackup
            || checkpoint.has_uncertain_side_effect()
        {
            decoded_disposition
        } else if stale_legacy_approval {
            TaskRecoveryDisposition::StaleLegacyApproval
        } else {
            decoded_disposition
        };
        Ok(Self { id, revision, plan, state, checkpoint, intent, recovery_disposition, workspace_journal: journal })
    }
}

fn valid_lifecycle(
    journal: &WorkspaceExecutionJournal,
    plan: &ExecutionPlan,
    state: TaskLifecycleState,
    intent: TaskIntent,
) -> bool {
    use TaskIntent as I;
    use TaskLifecycleState as S;
    let live = intent == I::None || intent == I::Cancel;
    let held = intent == I::Pause || intent == I::Cancel;
    match &journal.current {
        Some(CurrentAction::Prepared(_)) => (state == S::Ready && live) || (state == S::Paused && held),
        Some(CurrentAction::Dispatched(_)) => (state == S::Running && live) || (state == S::Paused && held),
        None => {
            let full = journal.completed.len() == plan.actions().len();
            let terminal = if full {
                state == S::Completed || state == S::Blocked
            } else {
                state == S::Blocked && !journal.completed.is_empty()
            };
            terminal
                || (full
                    && ((state == S::Running && live) || (state == S::Ready && live) || (state == S::Paused && held)))
                || (!full
                    && ((state == S::Paused && held)
                        || (state == S::Running && live)
                        || (state == S::Ready && live)
                        || (state == S::Queued && journal.completed.is_empty() && live)))
        }
    }
}
