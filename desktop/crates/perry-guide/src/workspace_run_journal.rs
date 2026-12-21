//! `WorkspaceRunJournal.swift`: runs one plan's file actions through the task coordinator.

use std::sync::{Arc, Mutex};

use perry_runtimes::CancellationToken;
use perry_runtimes::execution_plan::{ExecutableAction, ExecutionPlan};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::workspace_file_runtime::{WorkspaceFileExecutionReceipt, WorkspaceFileRuntime};

use crate::task_coordinator::{TaskCoordinator, TaskCoordinatorError};
use crate::task_error::TaskError;
use crate::task_record::TaskRecord;

pub struct WorkspaceRunJournal {
    coordinator: Arc<TaskCoordinator>,
    plan: ExecutionPlan,
    runtime: WorkspaceFileRuntime,
    record: Mutex<Option<TaskRecord>>,
}

fn transition(record: &TaskRecord) -> TaskError {
    TaskCoordinatorError::InvalidTransition { id: record.id.clone(), state: record.state }.into()
}

impl WorkspaceRunJournal {
    pub fn new(
        plan: ExecutionPlan,
        workspace: &FileUrl,
        coordinator: Arc<TaskCoordinator>,
        trash: Option<&FileUrl>,
    ) -> Self {
        let runtime = match trash {
            Some(trash) => WorkspaceFileRuntime::with_trash(workspace, trash),
            None => WorkspaceFileRuntime::new(workspace),
        };
        Self { coordinator, plan, runtime, record: Mutex::new(None) }
    }

    fn stored(&self) -> Option<TaskRecord> {
        self.record.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    fn store(&self, record: TaskRecord) {
        *self.record.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(record);
    }

    pub async fn perform(
        &self,
        action: &ExecutableAction,
        cancel: &CancellationToken,
    ) -> Result<WorkspaceFileExecutionReceipt, TaskError> {
        let current = match self.stored() {
            Some(record) => record,
            None => {
                let record = self.coordinator.enqueue_executable(self.plan.clone())?;
                self.store(record.clone());
                record
            }
        };
        match current.workspace_action_to_approve() {
            Some(next) if next.id == action.id => {}
            _ => return Err(transition(&current)),
        }
        let prepared = self.coordinator.approve_workspace_action(&current.id, current.revision, cancel).await?;
        let verified =
            self.coordinator.execute_workspace_action(&prepared.id, prepared.revision, &self.runtime, cancel).await?;
        self.store(verified.clone());
        match verified.workspace_journal.as_ref().and_then(|journal| journal.completed.last()) {
            Some(completed) if completed.receipt.action_id == action.id => Ok(completed.receipt.clone()),
            _ => Err(transition(&verified)),
        }
    }

    pub fn settle(&self) {
        let Some(mut record) = self.stored() else { return };
        loop {
            if record.can_report_workspace_task() {
                let _ = self.coordinator.finish_workspace_task(&record.id, record.revision);
                return;
            }
            if record.is_terminal() {
                return;
            }
            if !record.cancellation_requested() {
                let Ok(cancelled) = self.coordinator.request_cancellation(&record.id, Some(record.revision)) else {
                    return;
                };
                record = cancelled;
                continue;
            }
            let journal = record.workspace_journal.as_ref();
            if journal.is_none_or(|journal| journal.completed.is_empty())
                && journal.is_none_or(|journal| journal.current.is_none())
            {
                let _ = self.coordinator.finish_cancellation(
                    &record.id,
                    "stopped before any workspace action completed",
                    Some(record.revision),
                );
            }
            return;
        }
    }
}
