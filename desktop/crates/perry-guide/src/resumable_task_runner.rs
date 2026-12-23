//! `ResumableTaskRunner.swift`: runs approved background file tasks and reports them once.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};

use perry_core::Date;
use perry_core::task_id::TaskId;
use perry_core::transcript_store::{TranscriptEntry, TranscriptOutcome, TranscriptStore};
use perry_runtimes::CancellationToken;
use perry_runtimes::do_supervisor::DoOutcome;
use perry_runtimes::workspace_file_runtime::WorkspaceFileRuntime;
use uuid::Uuid;

use crate::task_coordinator::{TaskCoordinator, TaskCoordinatorError};
use crate::task_error::TaskError;
use crate::task_notification::{Notifying, TaskNotification, TaskNotificationKind};
use crate::task_record::TaskRecord;

#[derive(Debug, Clone)]
pub enum WorkspaceTaskProgress {
    AwaitingApproval(Box<TaskRecord>),
    Reported(DoOutcome),
}

#[derive(Default)]
struct State {
    outcomes: BTreeMap<TaskId, DoOutcome>,
    workspace_report_outcomes: BTreeMap<Uuid, DoOutcome>,
    running_ids: BTreeSet<TaskId>,
}

pub struct ResumableTaskRunner {
    pub coordinator: Arc<TaskCoordinator>,
    notifier: Arc<dyn Notifying>,
    state: Mutex<State>,
}

struct Running<'a> {
    runner: &'a ResumableTaskRunner,
    id: TaskId,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.runner.state().running_ids.remove(&self.id);
    }
}

fn transition(record: &TaskRecord) -> TaskError {
    TaskCoordinatorError::InvalidTransition { id: record.id.clone(), state: record.state }.into()
}

impl ResumableTaskRunner {
    pub fn new(coordinator: Arc<TaskCoordinator>, notifier: Arc<dyn Notifying>) -> Self {
        Self { coordinator, notifier, state: Mutex::new(State::default()) }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn claim(&self, record: &TaskRecord) -> Result<Running<'_>, TaskError> {
        if !self.state().running_ids.insert(record.id.clone()) {
            return Err(transition(record));
        }
        Ok(Running { runner: self, id: record.id.clone() })
    }

    pub fn records(&self) -> Vec<TaskRecord> {
        self.coordinator.records()
    }

    pub fn outcome(&self, id: &TaskId) -> Option<DoOutcome> {
        self.state().outcomes.get(id).cloned()
    }

    pub fn take_reported_workspace_outcome(&self, plan_id: Uuid) -> Option<DoOutcome> {
        self.state().workspace_report_outcomes.remove(&plan_id)
    }

    pub async fn run_workspace_task(
        &self,
        record: &TaskRecord,
        runtime: &WorkspaceFileRuntime,
        history: &Mutex<TranscriptStore>,
        started_at: Date,
        cancel: &CancellationToken,
    ) -> Result<WorkspaceTaskProgress, TaskError> {
        if self.state().running_ids.contains(&record.id) || record.executable_plan().is_none() {
            return Err(transition(record));
        }
        let _running = self.claim(record)?;
        if self.coordinator.record(&record.id).as_ref() != Some(record) || !record.can_resume_workspace_task() {
            return Err(transition(record));
        }
        if cancel.is_cancelled() {
            return Err(perry_runtimes::RuntimeError::Cancelled.into());
        }
        let verified = self.coordinator.execute_workspace_action(&record.id, record.revision, runtime, cancel).await?;
        if verified.can_report_workspace_task() {
            return Ok(WorkspaceTaskProgress::Reported(
                self.save_workspace_report(&verified, history, started_at).await?,
            ));
        }
        let Some(next_action) = verified.workspace_action_to_approve() else { return Err(transition(&verified)) };
        let mut notification = TaskNotification::new(
            TaskNotificationKind::NeedsConfirmation,
            "Approval needed",
            next_action.summary.clone(),
        );
        notification.task_id = Some(verified.id.clone());
        notification.action_id = Some(next_action.id.raw_value().to_owned());
        notification.task_revision = Some(verified.revision);
        self.notifier.deliver(notification).await;
        Ok(WorkspaceTaskProgress::AwaitingApproval(Box::new(verified)))
    }

    pub async fn report_workspace_task(
        &self,
        record: &TaskRecord,
        history: &Mutex<TranscriptStore>,
        started_at: Date,
    ) -> Result<DoOutcome, TaskError> {
        let _running = self.claim(record)?;
        self.save_workspace_report(record, history, started_at).await
    }

    async fn save_workspace_report(
        &self,
        record: &TaskRecord,
        history: &Mutex<TranscriptStore>,
        started_at: Date,
    ) -> Result<DoOutcome, TaskError> {
        let Some(current) = self.coordinator.record(&record.id).filter(|current| current == record) else {
            return Err(transition(record));
        };
        let Some(plan) = current.executable_plan().cloned() else { return Err(transition(record)) };
        let record = current;
        let report = self.coordinator.workspace_report_outcome(&record.id, record.revision)?;
        let completed = match report {
            DoOutcome::Completed { .. } => true,
            DoOutcome::Blocked { .. } => false,
            DoOutcome::Failed { .. } => return Err(transition(&record)),
        };
        let completed_count = record.checkpoint.next_step_index;
        let completed_summary = if completed_count == 1 {
            "Created and verified the file in Perry’s workspace.".to_owned()
        } else {
            format!("Created and verified {completed_count} files in Perry’s workspace.")
        };
        let entry = TranscriptEntry {
            id: plan.plan_id(),
            session_id: plan.plan_id(),
            request: plan.goal().to_owned(),
            app_bundle_id: None,
            summary: if completed {
                completed_summary
            } else {
                format!(
                    "Stopped after verifying {completed_count} of {} actions. Remaining actions were not run.",
                    plan.actions().len()
                )
            },
            outcome: if completed { TranscriptOutcome::Completed } else { TranscriptOutcome::Stopped },
            started_at,
            finished_at: Date::now(),
            steps: plan.actions().iter().take(completed_count).map(|action| action.summary.clone()).collect(),
            verified: Some(true),
            provider_route: None,
        };
        let saved = {
            let mut history = history.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if history.append(entry) {
                Ok(())
            } else {
                let issue = history.last_persistence_error().map(ToString::to_string);
                Err(TaskError::from(TaskCoordinatorError::PersistenceFailed(
                    issue.unwrap_or_else(|| "could not save verified task history".into()),
                )))
            }
        };
        let outcome = saved.and_then(|()| self.coordinator.finish_workspace_task(&record.id, record.revision));
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                match self.coordinator.pause(&record.id, Some(record.revision)) {
                    Ok(_) => {}
                    Err(TaskError::Coordinator(
                        TaskCoordinatorError::InvalidTransition { .. } | TaskCoordinatorError::NotFound(_),
                    )) => {}
                    Err(persistence_error) => {
                        return Err(TaskCoordinatorError::PersistenceFailed(format!(
                            "{}; could not retain the report for retry: {}",
                            error.localized_description(),
                            persistence_error.localized_description()
                        ))
                        .into());
                    }
                }
                return Err(error);
            }
        };
        {
            let mut state = self.state();
            state.outcomes.insert(record.id.clone(), outcome.clone());
            state.workspace_report_outcomes.insert(plan.plan_id(), outcome.clone());
        }
        let mut notification = TaskNotification::new(
            if completed { TaskNotificationKind::Completed } else { TaskNotificationKind::Stopped },
            if completed { "Background task finished" } else { "Background task stopped" },
            plan.goal(),
        );
        notification.task_id = Some(record.id.clone());
        self.notifier.deliver(notification).await;
        Ok(outcome)
    }

    pub fn pause(&self, id: &TaskId) -> Result<(), TaskError> {
        self.coordinator.pause(id, None).map(|_| ())
    }

    pub fn cancel(&self, id: &TaskId, expected_revision: Option<Uuid>) -> Result<(), TaskError> {
        self.coordinator.request_cancellation(id, expected_revision).map(|_| ())
    }

    pub fn discard(&self, id: &TaskId) -> Result<(), TaskError> {
        match self.coordinator.record(id) {
            Some(record) if record.is_terminal() => self.coordinator.remove(id)?,
            _ => {
                self.coordinator.cancel(id, "user cancelled the task")?;
                if let Some(retained) = self.coordinator.record(id) {
                    return Err(transition(&retained));
                }
            }
        }
        self.state().outcomes.remove(id);
        Ok(())
    }
}
