//! `ExecutionFinalizer`: saves a finished foreground task to History and memory, then notifies.

use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use perry_core::date::Date;
use perry_core::transcript_store::{TranscriptEntry, TranscriptOutcome, TranscriptStore};
use perry_guide::memory_store::{Category, MemoryRecord, MemoryStore};
use perry_guide::task_notification::{Notifying, TaskNotification, TaskNotificationKind};
use perry_runtimes::do_supervisor::DoOutcome;

use crate::session::controller::ExecutionSessionState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionFinalizationIssue {
    TranscriptPersistence,
    MemoryPersistence,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionCompletion {
    pub transcript: TranscriptEntry,
    pub memory: MemoryRecord,
    pub notification: TaskNotification,
}

impl ExecutionCompletion {
    pub fn summary(&self) -> &str {
        &self.transcript.summary
    }

    pub fn outcome(&self) -> TranscriptOutcome {
        self.transcript.outcome
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionFinalizationResult {
    pub completion: ExecutionCompletion,
    pub issues: Vec<ExecutionFinalizationIssue>,
}

impl ExecutionFinalizationResult {
    pub fn history_saved(&self) -> bool {
        !self.issues.contains(&ExecutionFinalizationIssue::TranscriptPersistence)
    }
}

pub type Barrier = Arc<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>;

#[derive(Clone)]
pub struct ExecutionFinalizer {
    pub transcript_store: Arc<Mutex<TranscriptStore>>,
    pub memory_store: Arc<MemoryStore>,
    pub notifier: Arc<dyn Notifying>,
    pub before_transcript_append: Option<Barrier>,
}

impl ExecutionFinalizer {
    pub fn new(
        transcript_store: Arc<Mutex<TranscriptStore>>,
        memory_store: Arc<MemoryStore>,
        notifier: Arc<dyn Notifying>,
    ) -> Self {
        Self { transcript_store, memory_store, notifier, before_transcript_append: None }
    }

    pub async fn finalize(
        &self,
        execution: &ExecutionSessionState,
        outcome: &DoOutcome,
        finished_at: Date,
        headline: Option<&str>,
    ) -> ExecutionFinalizationResult {
        let completion = Self::completion(execution, outcome, finished_at, headline);
        if let Some(barrier) = &self.before_transcript_append {
            barrier().await;
        }
        if !self.transcript_store.lock().unwrap().append(completion.transcript.clone()) {
            return ExecutionFinalizationResult {
                completion,
                issues: vec![ExecutionFinalizationIssue::TranscriptPersistence],
            };
        }
        let mut issues = Vec::new();
        let configuration = self.memory_store.current_configuration();
        if configuration.enabled
            && configuration.category_toggles.get(&Category::PastSession) == Some(&true)
            && !self.memory_store.remember(completion.memory.clone())
        {
            issues.push(ExecutionFinalizationIssue::MemoryPersistence);
        }
        self.notifier.deliver(completion.notification.clone()).await;
        ExecutionFinalizationResult { completion, issues }
    }

    pub fn completion(
        execution: &ExecutionSessionState,
        outcome: &DoOutcome,
        finished_at: Date,
        headline: Option<&str>,
    ) -> ExecutionCompletion {
        let warnings = execution.warnings();
        let summary = match outcome {
            DoOutcome::Completed { steps_run } => {
                if warnings.is_empty() {
                    headline.map(str::to_owned).unwrap_or_else(|| {
                        format!("Done. I ran {steps_run} step{}.", if *steps_run == 1 { "" } else { "s" })
                    })
                } else {
                    format!("Done, but I couldn’t confirm it worked: {}.", warnings.join("; "))
                }
            }
            DoOutcome::Blocked { reason } => {
                recovery_summary(&sentence(&format!("I stopped: {reason}")), execution, false)
            }
            DoOutcome::Failed { step_summary, reason } => {
                let opening = headline
                    .map(str::to_owned)
                    .unwrap_or_else(|| sentence(&format!("I stopped at {step_summary}: {reason}")));
                recovery_summary(&opening, execution, true)
            }
        };
        let results = execution.verification_results();
        let steps = execution.steps();
        let verified = if !warnings.is_empty() || results.contains(&false) {
            Some(false)
        } else if !steps.is_empty() && results.len() == steps.len() {
            Some(true)
        } else {
            None
        };
        let transcript = TranscriptEntry {
            id: execution.task_id,
            session_id: execution.task_id,
            request: execution.goal.clone(),
            app_bundle_id: execution.app_bundle_id.clone(),
            summary: summary.clone(),
            outcome: outcome.transcript_outcome(),
            started_at: execution.started_at,
            finished_at,
            steps,
            verified,
            provider_route: execution.provider_route.clone(),
        };
        let mut memory = MemoryRecord::new(Category::PastSession, summary.clone()).with_created_at(finished_at);
        memory.app_bundle_id = execution.app_bundle_id.clone();
        let kind = if outcome.is_completed() { TaskNotificationKind::Completed } else { TaskNotificationKind::Stopped };
        let notification = TaskNotification::new(kind, execution.goal.clone(), summary);
        ExecutionCompletion { transcript, memory, notification }
    }
}

fn sentence(text: &str) -> String {
    if text.ends_with(['.', '!', '?']) { text.to_owned() } else { format!("{text}.") }
}

fn recovery_summary(headline: &str, execution: &ExecutionSessionState, pending_may_have_applied: bool) -> String {
    let finished = execution.steps().len();
    if finished == 0 {
        return format!("{headline} I didn’t change anything. Rephrase the task and try again.");
    }
    let verified = execution.verification_results().into_iter().filter(|result| *result).count();
    let total = usize::try_from(execution.total_steps()).unwrap_or(0).max(finished);
    let mut sentence = format!("{headline} I finished {finished} of {total} steps and checked ");
    if verified == finished {
        sentence += "each one.";
    } else {
        sentence += &format!("{verified} of them.");
    }
    if pending_may_have_applied {
        sentence += " I can’t tell whether the last step took effect.";
    }
    format!("{sentence} I didn’t touch the rest. Check what changed, then try again.")
}
