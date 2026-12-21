//! `BackgroundTaskLaunchGate`: one resume at a time per task, and what blocks a resume.

use std::collections::HashMap;

use perry_core::task_id::TaskId;
use perry_guide::task_record::TaskRecord;
use uuid::Uuid;

use crate::background::recovery_notice::BackgroundTaskRecoveryNotice;

pub const CANNOT_RESUME: &str = "This task can’t resume because it was cancelled or has no safe step left.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundTaskLaunchLease {
    pub task_id: TaskId,
    pub generation: Uuid,
}

#[derive(Default)]
pub struct BackgroundTaskLaunchGate {
    generations: HashMap<TaskId, Uuid>,
}

impl BackgroundTaskLaunchGate {
    pub fn blocker(record: &TaskRecord) -> Option<String> {
        if let Some(notice) = BackgroundTaskRecoveryNotice::new(record, false) {
            return Some(notice.message().to_owned());
        }
        if record.can_resume_workspace_task() || record.can_resume_agent_task() {
            return None;
        }
        Some(CANNOT_RESUME.to_owned())
    }

    pub fn acquire(&mut self, task_id: &TaskId) -> Option<BackgroundTaskLaunchLease> {
        if self.generations.contains_key(task_id) {
            return None;
        }
        let lease = BackgroundTaskLaunchLease { task_id: task_id.clone(), generation: Uuid::new_v4() };
        self.generations.insert(task_id.clone(), lease.generation);
        Some(lease)
    }

    pub fn contains(&self, lease: &BackgroundTaskLaunchLease) -> bool {
        self.generations.get(&lease.task_id) == Some(&lease.generation)
    }

    pub fn release(&mut self, lease: &BackgroundTaskLaunchLease) {
        if self.contains(lease) {
            self.generations.remove(&lease.task_id);
        }
    }

    pub fn cancel(&mut self, task_id: &TaskId) {
        self.generations.remove(task_id);
    }

    pub fn cancel_all(&mut self) {
        self.generations.clear();
    }
}
