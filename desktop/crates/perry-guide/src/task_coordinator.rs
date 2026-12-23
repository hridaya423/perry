//! `TaskCoordinator.swift`: the saved-task state machine.
//!
//! The Swift actor becomes a struct with its state behind a mutex that is never held across an
//! await, so a cancellation can arrive while a file action runs, as the actor allows.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use perry_core::PersistenceError;
use perry_core::action_policy::{ActionId, ApprovalScope};
use perry_core::persisted_file_loader::{appending_extension, path_string};
use perry_core::task_id::TaskId;
use perry_platform::{FileSystem, StdFileSystem};
use perry_runtimes::CancellationToken;
use perry_runtimes::do_supervisor::DoOutcome;
use perry_runtimes::execution_approval_grant::GrantScope;
use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
use perry_runtimes::execution_plan::{ExecutionPlan, FileTransform, Operation};
use perry_runtimes::swift_text::debug_string;
use perry_runtimes::workspace_file_runtime::WorkspaceFileRuntime;
use uuid::Uuid;

use crate::task_error::TaskError;
use crate::task_plan::{AgentTaskPlan, TaskPlan};
use crate::task_record::{RecordUpdate, TaskIntent, TaskLifecycleState, TaskRecord, TaskRecoveryDisposition};
use crate::task_store::{TaskRecords, TaskStoreFile};
use crate::workspace_journal::{Attempt, CompletedAction, CurrentAction, WorkspaceExecutionJournal};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskCoordinatorError {
    DuplicateId(TaskId),
    CapacityReached,
    InvalidId,
    NotFound(TaskId),
    InvalidCheckpoint { next_step_index: usize, step_count: usize },
    InvalidTransition { id: TaskId, state: TaskLifecycleState },
    InvalidApproval { id: TaskId, step_id: String },
    UnsupportedExecutableAction { action_id: ActionId, reason: String },
    PersistenceFailed(String),
}

impl TaskCoordinatorError {
    /// `"\(error)"`.
    pub fn swift_description(&self) -> String {
        match self {
            Self::DuplicateId(id) => format!("duplicateID({id})"),
            Self::CapacityReached => "capacityReached".into(),
            Self::InvalidId => "invalidID".into(),
            Self::NotFound(id) => format!("notFound({id})"),
            Self::InvalidCheckpoint { next_step_index, step_count } => {
                format!("invalidCheckpoint(nextStepIndex: {next_step_index}, stepCount: {step_count})")
            }
            Self::InvalidTransition { id, state } => {
                format!("invalidTransition(id: {id}, state: PerryGuide.TaskLifecycleState.{})", state.raw_value())
            }
            Self::InvalidApproval { id, step_id } => {
                format!("invalidApproval(id: {id}, stepID: {})", debug_string(step_id))
            }
            Self::UnsupportedExecutableAction { action_id, reason } => format!(
                "unsupportedExecutableAction(actionID: {}, reason: {})",
                action_id.raw_value(),
                debug_string(reason)
            ),
            Self::PersistenceFailed(reason) => format!("persistenceFailed({})", debug_string(reason)),
        }
    }

    pub fn is_invalid_transition(&self) -> bool {
        matches!(self, Self::InvalidTransition { .. })
    }
}

impl fmt::Display for TaskCoordinatorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateId(_) => f.write_str("This task is already saved. Refresh the task list before trying again."),
            Self::CapacityReached => {
                f.write_str("The saved-task limit has been reached. Finish or discard a task before adding another.")
            }
            Self::InvalidId => f.write_str("The task identifier is invalid. Create a new task."),
            Self::NotFound(_) => f.write_str("This task is no longer saved. Refresh the task list."),
            Self::InvalidCheckpoint { .. } => {
                f.write_str("The saved task position does not match its plan. Review the task before continuing.")
            }
            Self::InvalidTransition { .. } => f.write_str(
                "The task cannot perform this action in its current state. Refresh the task list and review its status.",
            ),
            Self::InvalidApproval { .. } => f.write_str(
                "The approval does not match the pending action. Review the current action before approving it.",
            ),
            Self::UnsupportedExecutableAction { action_id, reason } => write!(
                f,
                "Cannot queue typed action '{}': {reason}. The current executor supports only action-scoped UTF-8 file creation up to 8 MiB.",
                action_id.raw_value()
            ),
            Self::PersistenceFailed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for TaskCoordinatorError {}

type TaskResult<T> = Result<T, TaskError>;

fn transition(record: &TaskRecord) -> TaskError {
    TaskCoordinatorError::InvalidTransition { id: record.id.clone(), state: record.state }.into()
}

struct State {
    stored_records: TaskRecords,
    writes_blocked: bool,
    persistence_issue: Option<PersistenceError>,
    workspace_executions: BTreeMap<TaskId, (Uuid, CancellationToken)>,
}

pub struct TaskCoordinator {
    pub max_tasks: usize,
    file_url: Option<PathBuf>,
    files: Arc<dyn FileSystem>,
    workspace_approvals: ExecutionApprovalRegistry,
    state: Mutex<State>,
}

struct ExecutionSlot<'a> {
    coordinator: &'a TaskCoordinator,
    id: TaskId,
    attempt_id: Uuid,
}

impl Drop for ExecutionSlot<'_> {
    fn drop(&mut self) {
        let mut state = self.coordinator.state();
        if state.workspace_executions.get(&self.id).map(|entry| entry.0) == Some(self.attempt_id) {
            state.workspace_executions.remove(&self.id);
        }
    }
}

impl TaskCoordinator {
    pub const DEFAULT_MAXIMUM_TASKS: usize = 8;

    /// A coordinator saving `tasks.json` in `storage_directory`, or only in memory without one.
    pub fn new(max_tasks: usize, storage_directory: Option<&Path>) -> Self {
        Self::with_file_system(
            max_tasks,
            storage_directory.map(|directory| directory.join("tasks.json")),
            Arc::new(StdFileSystem),
        )
    }

    pub fn in_directory(storage_directory: &Path) -> Self {
        Self::new(Self::DEFAULT_MAXIMUM_TASKS, Some(storage_directory))
    }

    pub fn with_file(file_url: &Path) -> Self {
        Self::with_file_system(Self::DEFAULT_MAXIMUM_TASKS, Some(file_url.to_path_buf()), Arc::new(StdFileSystem))
    }

    pub fn with_file_system(max_tasks: usize, file_url: Option<PathBuf>, files: Arc<dyn FileSystem>) -> Self {
        assert!(max_tasks > 0);
        let loaded = TaskStoreFile::load(file_url.as_deref(), max_tasks, files.as_ref());
        let grants = loaded.records.values().filter_map(|record| {
            if record.recovery_disposition != TaskRecoveryDisposition::Current || record.cancellation_requested() {
                return None;
            }
            match record.workspace_journal.as_ref()?.current.as_ref()? {
                CurrentAction::Prepared(attempt) => Some(attempt.grant.clone()),
                CurrentAction::Dispatched(_) => None,
            }
        });
        let workspace_approvals = ExecutionApprovalRegistry::restoring_owned_grants(grants.collect::<Vec<_>>());
        Self {
            max_tasks,
            file_url,
            files,
            workspace_approvals,
            state: Mutex::new(State {
                stored_records: loaded.records,
                writes_blocked: loaded.writes_blocked,
                persistence_issue: loaded.persistence_issue,
                workspace_executions: BTreeMap::new(),
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn last_persistence_error(&self) -> Option<PersistenceError> {
        self.state().persistence_issue.clone()
    }

    pub fn enqueue_executable(&self, plan: ExecutionPlan) -> TaskResult<TaskRecord> {
        Self::validate_executable_plan_for_enqueue(&plan)?;
        self.insert(TaskRecord::new_executable(plan))
    }

    pub fn enqueue_agent(&self, plan: AgentTaskPlan, task_id: TaskId) -> TaskResult<TaskRecord> {
        self.insert(TaskRecord::new_agent(plan, task_id))
    }

    pub fn begin_agent_run(&self, id: &TaskId, expected_revision: Uuid) -> TaskResult<TaskRecord> {
        let mut state = self.state();
        let record = Self::require_record(&state, id)?;
        if record.revision != expected_revision
            || !matches!(record.plan, TaskPlan::Agent(_))
            || record.state.is_terminal()
            || record.cancellation_requested()
        {
            return Err(transition(&record));
        }
        if record.state == TaskLifecycleState::Running {
            return Ok(record);
        }
        self.replace(
            &mut state,
            record.updating(RecordUpdate { state: Some(TaskLifecycleState::Running), ..Default::default() }),
        )
    }

    fn insert(&self, record: TaskRecord) -> TaskResult<TaskRecord> {
        let mut state = self.state();
        if state.stored_records.contains_key(&record.id) {
            return Err(TaskCoordinatorError::DuplicateId(record.id).into());
        }
        let mut next = state.stored_records.clone();
        if next.len() >= self.max_tasks {
            let terminal: Vec<TaskId> =
                next.values().filter(|record| record.is_terminal()).map(|record| record.id.clone()).collect();
            for id in terminal {
                next.remove(&id);
                if next.len() < self.max_tasks {
                    break;
                }
            }
        }
        if next.len() >= self.max_tasks {
            return Err(TaskCoordinatorError::CapacityReached.into());
        }
        next.insert(record.id.clone(), record.clone());
        self.save(&mut state, next)?;
        Ok(record)
    }

    fn validate_executable_plan_for_enqueue(plan: &ExecutionPlan) -> Result<(), TaskCoordinatorError> {
        let workspaces: BTreeSet<String> = plan
            .actions()
            .iter()
            .filter_map(|action| match &action.operation {
                Operation::Transform { workspace, .. } => Some(resolved_workspace(workspace)),
                _ => None,
            })
            .collect();
        if workspaces.len() > 1 {
            return Err(TaskCoordinatorError::UnsupportedExecutableAction {
                action_id: plan.actions()[0].id.clone(),
                reason: "plan actions span more than one workspace".into(),
            });
        }
        for action in plan.actions() {
            let Operation::Transform { command, .. } = &action.operation else {
                return Err(TaskCoordinatorError::UnsupportedExecutableAction {
                    action_id: action.id.clone(),
                    reason: "this operation is not implemented by the workspace executor".into(),
                });
            };
            if action.approval_requirement != ApprovalScope::Action {
                return Err(TaskCoordinatorError::UnsupportedExecutableAction {
                    action_id: action.id.clone(),
                    reason: "this action must use action-scoped approval".into(),
                });
            }
            if let FileTransform::CreateUtf8File { contents, .. } = command
                && contents.len() > WorkspaceFileRuntime::MAXIMUM_FILE_CREATION_BYTES
            {
                return Err(TaskCoordinatorError::UnsupportedExecutableAction {
                    action_id: action.id.clone(),
                    reason: "its UTF-8 contents exceed the 8 MiB limit".into(),
                });
            }
        }
        Ok(())
    }

    pub fn record(&self, id: &TaskId) -> Option<TaskRecord> {
        self.state().stored_records.get(id).cloned()
    }

    pub fn remove(&self, id: &TaskId) -> TaskResult<()> {
        let mut state = self.state();
        let record = Self::require_record(&state, id)?;
        if !record.is_terminal() {
            return Err(transition(&record));
        }
        let mut next = state.stored_records.clone();
        next.remove(id);
        self.save(&mut state, next)
    }

    pub async fn approve_workspace_action(
        &self,
        id: &TaskId,
        expected_revision: Uuid,
        cancel: &CancellationToken,
    ) -> TaskResult<TaskRecord> {
        if cancel.is_cancelled() {
            return Err(perry_runtimes::RuntimeError::Cancelled.into());
        }
        let (plan, index) = {
            let state = self.state();
            let record = self.require_approval_record(&state, id, expected_revision)?;
            let Some(plan) = record.executable_plan().cloned() else { return Err(transition(&record)) };
            if record.checkpoint.in_flight_step_id.is_some() {
                return Err(transition(&record));
            }
            if let Some(journal) = &record.workspace_journal
                && journal.current.is_some()
                && !(record.recovery_disposition == TaskRecoveryDisposition::StaleLegacyApproval
                    && matches!(journal.current, Some(CurrentAction::Prepared(_))))
            {
                return Err(transition(&record));
            }
            let index = record
                .workspace_journal
                .as_ref()
                .map_or(record.checkpoint.next_step_index, |journal| journal.completed.len());
            if index >= plan.actions().len() || index != record.checkpoint.next_step_index {
                return Err(transition(&record));
            }
            let action = &plan.actions()[index];
            let invalid =
                || TaskCoordinatorError::InvalidApproval { id: id.clone(), step_id: action.id.raw_value().to_owned() };
            let Operation::Transform { command, .. } = &action.operation else { return Err(invalid().into()) };
            if action.approval_requirement != ApprovalScope::Action {
                return Err(invalid().into());
            }
            if let FileTransform::CreateUtf8File { contents, .. } = command
                && contents.len() > WorkspaceFileRuntime::MAXIMUM_FILE_CREATION_BYTES
            {
                return Err(invalid().into());
            }
            (plan, index)
        };
        let action_id = plan.actions()[index].id.clone();
        let grant = self.workspace_approvals.issue(&plan, GrantScope::Action(action_id))?;
        let result = (|| -> TaskResult<TaskRecord> {
            if cancel.is_cancelled() {
                return Err(perry_runtimes::RuntimeError::Cancelled.into());
            }
            let mut state = self.state();
            let current = self.require_approval_record(&state, id, expected_revision)?;
            let completed =
                current.workspace_journal.as_ref().map(|journal| journal.completed.clone()).unwrap_or_default();
            let journal = WorkspaceExecutionJournal::new(
                completed,
                Some(CurrentAction::Prepared(Attempt::new(index, grant.clone()))),
            );
            journal.validate(&plan, &journal.checkpoint())?;
            self.replace(
                &mut state,
                current.updating(RecordUpdate {
                    state: Some(TaskLifecycleState::Ready),
                    checkpoint: Some(journal.checkpoint()),
                    intent: Some(TaskIntent::None),
                    recovery_disposition: Some(TaskRecoveryDisposition::Current),
                    workspace_journal: Some(journal),
                }),
            )
        })();
        if result.is_err() {
            self.workspace_approvals.revoke(grant.id);
        }
        result
    }

    pub fn reconcile_workspace_action(&self, id: &TaskId, expected_revision: Uuid) -> TaskResult<TaskRecord> {
        let mut state = self.state();
        let record = Self::require_record(&state, id)?;
        let eligible = self.file_url.is_some()
            && record.revision == expected_revision
            && record.recovery_disposition == TaskRecoveryDisposition::RestoredBackup
            && !record.is_terminal()
            && !record.cancellation_requested();
        let (true, Some(plan), Some(journal)) = (eligible, record.executable_plan(), record.workspace_journal.as_ref())
        else {
            return Err(transition(&record));
        };
        if !matches!(journal.current, Some(CurrentAction::Prepared(_))) {
            return Err(transition(&record));
        }
        let reconciled = WorkspaceExecutionJournal::new(journal.completed.clone(), None);
        reconciled.validate(plan, &reconciled.checkpoint())?;
        let update = RecordUpdate {
            state: Some(TaskLifecycleState::Ready),
            checkpoint: Some(reconciled.checkpoint()),
            intent: Some(TaskIntent::None),
            recovery_disposition: Some(TaskRecoveryDisposition::Current),
            workspace_journal: Some(reconciled),
        };
        self.replace(&mut state, record.updating(update))
    }

    pub fn begin_workspace_dispatch(&self, id: &TaskId, expected_revision: Uuid) -> TaskResult<TaskRecord> {
        let mut state = self.state();
        self.begin_dispatch_locked(&mut state, id, expected_revision)
    }

    fn begin_dispatch_locked(&self, state: &mut State, id: &TaskId, expected_revision: Uuid) -> TaskResult<TaskRecord> {
        let record = self.require_workspace_record(state, id, expected_revision)?;
        let ready = (record.state == TaskLifecycleState::Ready && record.intent == TaskIntent::None)
            || (record.state == TaskLifecycleState::Paused && record.intent == TaskIntent::Pause);
        let (true, Some(plan), Some(journal)) = (ready, record.executable_plan(), record.workspace_journal.as_ref())
        else {
            return Err(transition(&record));
        };
        let Some(CurrentAction::Prepared(attempt)) = &journal.current else { return Err(transition(&record)) };
        journal.validate(plan, &record.checkpoint)?;
        if let Err(error) = attempt.grant.validate_for_execution(perry_core::Date::now()) {
            self.replace(
                state,
                record.updating(RecordUpdate {
                    state: Some(TaskLifecycleState::Ready),
                    intent: Some(TaskIntent::None),
                    recovery_disposition: Some(TaskRecoveryDisposition::StaleLegacyApproval),
                    ..Default::default()
                }),
            )?;
            return Err(error.into());
        }
        let dispatched =
            WorkspaceExecutionJournal::new(journal.completed.clone(), Some(CurrentAction::Dispatched(attempt.clone())));
        dispatched.validate(plan, &dispatched.checkpoint())?;
        let remains_paused = record.state == TaskLifecycleState::Paused && record.intent == TaskIntent::Pause;
        let update = RecordUpdate {
            state: Some(if remains_paused { TaskLifecycleState::Paused } else { TaskLifecycleState::Running }),
            checkpoint: Some(dispatched.checkpoint()),
            intent: Some(if remains_paused { TaskIntent::Pause } else { TaskIntent::None }),
            recovery_disposition: None,
            workspace_journal: Some(dispatched),
        };
        self.replace(state, record.updating(update))
    }

    pub async fn execute_workspace_action(
        &self,
        id: &TaskId,
        expected_revision: Uuid,
        runtime: &WorkspaceFileRuntime,
        cancel: &CancellationToken,
    ) -> TaskResult<TaskRecord> {
        if cancel.is_cancelled() {
            return Err(perry_runtimes::RuntimeError::Cancelled.into());
        }
        let execution = cancel.child_token();
        let (plan, attempt, _slot) = {
            let mut state = self.state();
            let dispatched = self.begin_dispatch_locked(&mut state, id, expected_revision)?;
            let (Some(plan), Some(journal)) = (dispatched.executable_plan(), dispatched.workspace_journal.as_ref())
            else {
                return Err(transition(&dispatched));
            };
            let Some(CurrentAction::Dispatched(attempt)) = &journal.current else {
                return Err(transition(&dispatched));
            };
            state.workspace_executions.insert(id.clone(), (attempt.id, execution.clone()));
            let slot = ExecutionSlot { coordinator: self, id: id.clone(), attempt_id: attempt.id };
            (plan.clone(), attempt.clone(), slot)
        };
        let index = usize::try_from(attempt.action_index).unwrap_or_default();
        let outcome = runtime
            .execute_with_registry(
                &plan,
                &plan.actions()[index].id,
                attempt.grant.id,
                &self.workspace_approvals,
                &execution,
            )
            .await;
        let result = outcome.map_err(TaskError::from).and_then(|receipt| {
            let mut state = self.state();
            let current = Self::require_record(&state, id)?;
            let Some(current_journal) =
                current.workspace_journal.as_ref().filter(|_| current.executable_plan().is_some())
            else {
                return Err(transition(&current));
            };
            match &current_journal.current {
                Some(CurrentAction::Dispatched(active)) if active.id == attempt.id => {}
                _ => return Err(transition(&current)),
            }
            let mut completed = current_journal.completed.clone();
            completed.push(CompletedAction { attempt: attempt.clone(), receipt });
            let journal = WorkspaceExecutionJournal::new(completed, None);
            journal.validate(&plan, &journal.checkpoint())?;
            let complete = journal.completed.len() == plan.actions().len();
            let remains_cancelled = current.cancellation_requested();
            let remains_paused = current.state == TaskLifecycleState::Paused || current.intent == TaskIntent::Pause;
            let update = RecordUpdate {
                state: Some(if complete && !remains_cancelled && !remains_paused {
                    TaskLifecycleState::Ready
                } else {
                    TaskLifecycleState::Paused
                }),
                checkpoint: Some(journal.checkpoint()),
                intent: Some(if remains_cancelled {
                    TaskIntent::Cancel
                } else if remains_paused || !complete {
                    TaskIntent::Pause
                } else {
                    TaskIntent::None
                }),
                recovery_disposition: None,
                workspace_journal: Some(journal),
            };
            let verified = self.replace(&mut state, current.updating(update))?;
            self.workspace_approvals.revoke(attempt.grant.id);
            Ok(verified)
        });
        let Err(error) = result else { return result };
        let mut state = self.state();
        if let Some(current) = state.stored_records.get(id).cloned()
            && let Some(CurrentAction::Dispatched(active)) =
                current.workspace_journal.as_ref().and_then(|journal| journal.current.as_ref())
            && active.id == attempt.id
        {
            let intent = if current.cancellation_requested() { TaskIntent::Cancel } else { TaskIntent::Pause };
            let update =
                RecordUpdate { state: Some(TaskLifecycleState::Paused), intent: Some(intent), ..Default::default() };
            if let Err(persistence_error) = self.replace(&mut state, current.updating(update)) {
                return Err(TaskCoordinatorError::PersistenceFailed(format!(
                    "{}; could not retain stopped action: {}",
                    error.swift_description(),
                    persistence_error.swift_description()
                ))
                .into());
            }
        }
        Err(error)
    }

    fn require_workspace_record(&self, state: &State, id: &TaskId, expected_revision: Uuid) -> TaskResult<TaskRecord> {
        let record = Self::require_record(state, id)?;
        if self.file_url.is_none()
            || record.revision != expected_revision
            || record.recovery_disposition != TaskRecoveryDisposition::Current
            || record.is_terminal()
            || record.cancellation_requested()
            || record.executable_plan().is_none()
        {
            return Err(transition(&record));
        }
        Ok(record)
    }

    fn require_approval_record(&self, state: &State, id: &TaskId, expected_revision: Uuid) -> TaskResult<TaskRecord> {
        let record = Self::require_record(state, id)?;
        if self.file_url.is_none()
            || record.revision != expected_revision
            || record.is_terminal()
            || record.cancellation_requested()
            || record.executable_plan().is_none()
        {
            return Err(transition(&record));
        }
        if record.recovery_disposition != TaskRecoveryDisposition::Current
            && !(record.recovery_disposition == TaskRecoveryDisposition::StaleLegacyApproval
                && matches!(
                    record.workspace_journal.as_ref().and_then(|journal| journal.current.as_ref()),
                    Some(CurrentAction::Prepared(_))
                ))
        {
            return Err(transition(&record));
        }
        Ok(record)
    }

    pub fn finish_workspace_task(&self, id: &TaskId, expected_revision: Uuid) -> TaskResult<DoOutcome> {
        let mut state = self.state();
        let outcome = self.report_outcome_locked(&state, id, expected_revision)?;
        let record = Self::require_record(&state, id)?;
        if record.workspace_journal.as_ref().is_none_or(|journal| journal.completed.is_empty()) {
            let mut remaining = state.stored_records.clone();
            remaining.remove(id);
            self.save(&mut state, remaining)?;
            return Ok(outcome);
        }
        let terminal = match outcome {
            DoOutcome::Completed { .. } => TaskLifecycleState::Completed,
            _ => TaskLifecycleState::Blocked,
        };
        self.replace(
            &mut state,
            record.updating(RecordUpdate {
                state: Some(terminal),
                intent: Some(TaskIntent::None),
                ..Default::default()
            }),
        )?;
        Ok(outcome)
    }

    pub fn workspace_report_outcome(&self, id: &TaskId, expected_revision: Uuid) -> TaskResult<DoOutcome> {
        let state = self.state();
        self.report_outcome_locked(&state, id, expected_revision)
    }

    fn report_outcome_locked(&self, state: &State, id: &TaskId, expected_revision: Uuid) -> TaskResult<DoOutcome> {
        let record = Self::require_record(state, id)?;
        let eligible = self.file_url.is_some()
            && record.revision == expected_revision
            && record.recovery_disposition == TaskRecoveryDisposition::Current
            && !record.is_terminal()
            && !record.requires_reconciliation()
            && !state.workspace_executions.contains_key(id);
        let (true, Some(plan), Some(journal)) = (eligible, record.executable_plan(), record.workspace_journal.as_ref())
        else {
            return Err(transition(&record));
        };
        if journal.current.is_some() || journal.completed.len() != record.checkpoint.next_step_index {
            return Err(transition(&record));
        }
        journal.validate(plan, &record.checkpoint)?;
        if journal.completed.len() == plan.actions().len() {
            return Ok(DoOutcome::Completed { steps_run: plan.actions().len() });
        }
        if !(record.cancellation_requested() && !journal.completed.is_empty()) {
            return Err(transition(&record));
        }
        Ok(DoOutcome::Blocked { reason: "user cancelled the task".into() })
    }

    pub fn records(&self) -> Vec<TaskRecord> {
        self.state().stored_records.values().cloned().collect()
    }

    pub fn recover_interrupted_runs(&self) -> TaskResult<Vec<TaskRecord>> {
        let mut state = self.state();
        let mut next = state.stored_records.clone();
        let mut changed = false;
        for record in state.stored_records.values().filter(|record| record.state == TaskLifecycleState::Running) {
            let intent = if record.cancellation_requested() { TaskIntent::Cancel } else { TaskIntent::Pause };
            next.insert(
                record.id.clone(),
                record.updating(RecordUpdate {
                    state: Some(TaskLifecycleState::Paused),
                    intent: Some(intent),
                    ..Default::default()
                }),
            );
            changed = true;
        }
        let records: Vec<TaskRecord> = next.values().cloned().collect();
        if changed {
            self.save(&mut state, next)?;
        }
        Ok(records)
    }

    pub fn pause(&self, id: &TaskId, expected_revision: Option<Uuid>) -> TaskResult<TaskRecord> {
        let mut state = self.state();
        let record = Self::require_record(&state, id)?;
        if expected_revision.is_some_and(|revision| revision != record.revision)
            || record.state.is_terminal()
            || !(record.intent != TaskIntent::Cancel || record.can_resume_workspace_task())
        {
            return Err(transition(&record));
        }
        if record.state == TaskLifecycleState::Paused {
            return Ok(record);
        }
        let intent = if record.cancellation_requested() { TaskIntent::Cancel } else { TaskIntent::Pause };
        self.replace(
            &mut state,
            record.updating(RecordUpdate {
                state: Some(TaskLifecycleState::Paused),
                intent: Some(intent),
                ..Default::default()
            }),
        )
    }

    pub fn queue_workspace_report(&self, id: &TaskId, expected_revision: Uuid) -> TaskResult<TaskRecord> {
        let mut state = self.state();
        let record = Self::require_record(&state, id)?;
        self.report_outcome_locked(&state, id, expected_revision)?;
        let intent = if record.cancellation_requested() { TaskIntent::Cancel } else { TaskIntent::None };
        self.replace(
            &mut state,
            record.updating(RecordUpdate {
                state: Some(TaskLifecycleState::Ready),
                intent: Some(intent),
                ..Default::default()
            }),
        )
    }

    pub fn request_cancellation(&self, id: &TaskId, expected_revision: Option<Uuid>) -> TaskResult<TaskRecord> {
        let (record, grant_id) = self.mark_cancellation_requested(id, expected_revision)?;
        if let Some(grant_id) = grant_id {
            self.workspace_approvals.revoke(grant_id);
        }
        Ok(record)
    }

    fn mark_cancellation_requested(
        &self,
        id: &TaskId,
        expected_revision: Option<Uuid>,
    ) -> TaskResult<(TaskRecord, Option<Uuid>)> {
        let mut state = self.state();
        let record = Self::require_record(&state, id)?;
        if expected_revision.is_some_and(|revision| revision != record.revision) || record.state.is_terminal() {
            return Err(transition(&record));
        }
        let mutation = match (
            record.executable_plan(),
            record.workspace_journal.as_ref().and_then(|journal| journal.current.as_ref()),
        ) {
            (Some(plan), Some(current)) => {
                let journal = record
                    .workspace_journal
                    .as_ref()
                    .cloned()
                    .unwrap_or_else(|| WorkspaceExecutionJournal::new(Vec::new(), None));
                let (cleared, new_state) = match current {
                    CurrentAction::Prepared(_) => {
                        (WorkspaceExecutionJournal::new(journal.completed.clone(), None), TaskLifecycleState::Paused)
                    }
                    CurrentAction::Dispatched(_) => (journal.clone(), record.state),
                };
                cleared.validate(plan, &cleared.checkpoint())?;
                let update = RecordUpdate {
                    state: Some(new_state),
                    checkpoint: Some(cleared.checkpoint()),
                    intent: Some(TaskIntent::Cancel),
                    recovery_disposition: None,
                    workspace_journal: Some(cleared),
                };
                let cancelled = self.replace(&mut state, record.updating(update))?;
                (cancelled, Some(current.attempt().grant.id))
            }
            _ => {
                let cancellation_state = if record.executable_plan().is_some() && record.workspace_journal.is_some() {
                    TaskLifecycleState::Paused
                } else {
                    record.state
                };
                let cancelled = if record.cancellation_requested() {
                    record.clone()
                } else {
                    self.replace(
                        &mut state,
                        record.updating(RecordUpdate {
                            state: Some(cancellation_state),
                            intent: Some(TaskIntent::Cancel),
                            ..Default::default()
                        }),
                    )?
                };
                (cancelled, None)
            }
        };
        if let Some((_, token)) = state.workspace_executions.get(id) {
            token.cancel();
        }
        Ok(mutation)
    }

    pub fn finish(&self, id: &TaskId, outcome: DoOutcome) -> TaskResult<DoOutcome> {
        let mut state = self.state();
        self.finish_locked(&mut state, id, outcome)
    }

    fn finish_locked(&self, state: &mut State, id: &TaskId, outcome: DoOutcome) -> TaskResult<DoOutcome> {
        let record = Self::require_record(state, id)?;
        if record.executable_plan().is_some() {
            if record.requires_reconciliation() || state.workspace_executions.contains_key(id) {
                return Err(transition(&record));
            }
            if let Some(journal) = &record.workspace_journal
                && (journal.current.is_some() || !journal.completed.is_empty())
            {
                return Err(transition(&record));
            }
        }
        if record.state.is_terminal() {
            return Err(transition(&record));
        }
        let completed = matches!(outcome, DoOutcome::Completed { .. });
        if completed
            && (record.recovery_disposition != TaskRecoveryDisposition::Current
                || record.executable_plan().is_some()
                || record.cancellation_requested())
        {
            return Err(transition(&record));
        }
        if let DoOutcome::Completed { steps_run } = &outcome {
            let count = record.plan.action_count();
            if *steps_run > count {
                return Err(
                    TaskCoordinatorError::InvalidCheckpoint { next_step_index: *steps_run, step_count: count }.into()
                );
            }
        }
        let mut next = state.stored_records.clone();
        next.remove(id);
        self.save(state, next)?;
        Ok(outcome)
    }

    pub fn finish_cancellation(
        &self,
        id: &TaskId,
        reason: &str,
        expected_revision: Option<Uuid>,
    ) -> TaskResult<DoOutcome> {
        let mut state = self.state();
        self.finish_cancellation_locked(&mut state, id, reason, expected_revision)
    }

    fn finish_cancellation_locked(
        &self,
        state: &mut State,
        id: &TaskId,
        reason: &str,
        expected_revision: Option<Uuid>,
    ) -> TaskResult<DoOutcome> {
        let record = Self::require_record(state, id)?;
        if expected_revision.is_some_and(|revision| revision != record.revision)
            || record.state.is_terminal()
            || !record.cancellation_requested()
        {
            return Err(transition(&record));
        }
        let outcome = DoOutcome::Blocked { reason: reason.to_owned() };
        let has_completed_evidence =
            record.workspace_journal.as_ref().is_some_and(|journal| !journal.completed.is_empty());
        if !(record.requires_reconciliation() || state.workspace_executions.contains_key(id) || has_completed_evidence)
        {
            return self.finish_locked(state, id, outcome);
        }
        if record.state != TaskLifecycleState::Paused {
            self.replace(
                state,
                record.updating(RecordUpdate { state: Some(TaskLifecycleState::Paused), ..Default::default() }),
            )?;
        }
        Ok(outcome)
    }

    pub fn cancel(&self, id: &TaskId, reason: &str) -> TaskResult<DoOutcome> {
        let executable = {
            let state = self.state();
            Self::require_record(&state, id)?.executable_plan().is_some()
        };
        if executable {
            let (_, grant_id) = self.mark_cancellation_requested(id, None)?;
            let outcome = self.finish_cancellation(id, reason, None);
            if let Some(grant_id) = grant_id {
                self.workspace_approvals.revoke(grant_id);
            }
            return outcome;
        }
        self.finish(id, DoOutcome::Blocked { reason: reason.to_owned() })
    }

    fn require_record(state: &State, id: &TaskId) -> TaskResult<TaskRecord> {
        state.stored_records.get(id).cloned().ok_or_else(|| TaskCoordinatorError::NotFound(id.clone()).into())
    }

    fn replace(&self, state: &mut State, record: TaskRecord) -> TaskResult<TaskRecord> {
        let mut next = state.stored_records.clone();
        next.insert(record.id.clone(), record.clone());
        self.save(state, next)?;
        Ok(record)
    }

    fn save(&self, state: &mut State, records: TaskRecords) -> TaskResult<()> {
        match self.persist(state, &records) {
            Ok(()) => {
                state.stored_records = records;
                Ok(())
            }
            Err(error) => {
                let description = error.to_string();
                state.persistence_issue = Some(error);
                Err(TaskCoordinatorError::PersistenceFailed(description).into())
            }
        }
    }

    fn persist(&self, state: &mut State, records: &TaskRecords) -> Result<(), PersistenceError> {
        let Some(file_url) = &self.file_url else {
            state.persistence_issue = None;
            return Ok(());
        };
        if state.writes_blocked {
            if self.files.exists(file_url) || self.files.exists(&appending_extension(file_url, "backup")) {
                return Err(state.persistence_issue.clone().unwrap_or_else(|| PersistenceError::WriteFailed {
                    path: path_string(file_url),
                    reason: "writes are blocked while the persistence file is unavailable".into(),
                }));
            }
            state.writes_blocked = false;
        }
        TaskStoreFile::write(records, file_url, self.max_tasks, self.files.as_ref())?;
        state.persistence_issue = None;
        Ok(())
    }
}

/// `workspace.resolvingSymlinksInPath().standardizedFileURL.path`.
fn resolved_workspace(workspace: &perry_runtimes::file_url::FileUrl) -> String {
    workspace
        .to_native(perry_runtimes::workspace_path::PathStyle::NATIVE)
        .and_then(|path| std::fs::canonicalize(path).ok())
        .map(|resolved| perry_platform::identity::strip_verbatim(&resolved).to_string_lossy().into_owned())
        .unwrap_or_else(|| workspace.standardized_path())
}
