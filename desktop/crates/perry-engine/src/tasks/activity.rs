//! `AgentActivityStripState`: what the activity strip shows for a session state.

use perry_contract::state::activity::{ActivityPhase, ActivitySlice, ActivityStep};
use perry_runtimes::do_supervisor::DoOutcome;

use crate::session::controller::{
    ExecutionFinalizationPhase, ExecutionLifecycle, ExecutionVerificationEvidence, SessionState,
};
use crate::session::projection::tier;

/// The strip's state. Fields are set directly by fixtures and by the
/// foreground controller; `apply` rebuilds them from a session state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AgentActivityStripState {
    pub slice: ActivitySlice,
}

fn verification_label(evidence: Option<&ExecutionVerificationEvidence>) -> Option<String> {
    let evidence = evidence?;
    if evidence.verified {
        return Some(evidence.evidence.as_ref().map_or_else(|| "Checked".into(), |text| format!("Checked: {text}")));
    }
    Some(evidence.warning.as_ref().map_or_else(|| "Needs checking".into(), |text| format!("Needs checking: {text}")))
}

impl AgentActivityStripState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn phase(&self) -> ActivityPhase {
        self.slice.phase
    }

    pub fn steering_is_available(&self) -> bool {
        matches!(self.slice.phase, ActivityPhase::Working | ActivityPhase::Paused)
    }

    pub fn take_over_is_available(&self) -> bool {
        self.slice.phase == ActivityPhase::Working
    }

    pub fn stop_is_available(&self) -> bool {
        !matches!(self.slice.phase, ActivityPhase::Idle | ActivityPhase::Reporting | ActivityPhase::Failed)
    }

    pub fn retry_is_available(&self) -> bool {
        self.slice.phase == ActivityPhase::Failed && self.slice.can_retry
    }

    /// The slice with its derived availability flags filled in.
    pub fn to_slice(&self) -> ActivitySlice {
        ActivitySlice {
            steering_available: self.steering_is_available(),
            take_over_available: self.take_over_is_available(),
            stop_available: self.stop_is_available(),
            retry_available: self.retry_is_available(),
            ..self.slice.clone()
        }
    }

    /// The strip's chevron.
    pub fn toggle_expanded(&mut self) {
        self.slice.is_expanded = !self.slice.is_expanded;
    }

    pub fn reset(&mut self) {
        self.slice = ActivitySlice::default();
    }

    pub fn apply(&mut self, session_state: &SessionState) {
        let expanded = self.slice.is_expanded;
        self.reset();
        self.slice.is_expanded = expanded;
        let slice = &mut self.slice;
        let mut set = |phase: ActivityPhase, title: &str, detail: &str| {
            slice.phase = phase;
            slice.title = title.into();
            slice.detail = detail.into();
        };
        match session_state {
            SessionState::Idle => {}
            SessionState::Invoking(_) => set(ActivityPhase::Starting, "Starting", "Getting ready"),
            SessionState::Guiding(_) => set(ActivityPhase::Working, "Guiding you", "Waiting for the next step"),
            SessionState::Asking(ask) => set(ActivityPhase::Working, "Answering a question", &ask.question),
            SessionState::Talking(talk) => set(
                ActivityPhase::Working,
                if talk.is_listening { "Listening" } else { "Answering" },
                if talk.transcript.is_empty() { "Point and speak" } else { &talk.transcript },
            ),
            SessionState::Executing(execution) => {
                let slice = &mut self.slice;
                slice.started_at = Some(execution.started_at.unix());
                slice.progress = Some(execution.progress());
                slice.tier = execution.current_tier().map(tier);
                slice.steps = execution
                    .step_evidence()
                    .iter()
                    .map(|evidence| {
                        let verification = execution
                            .verification_evidence()
                            .iter()
                            .find(|verification| verification.step_id == evidence.id);
                        ActivityStep {
                            id: evidence.id.clone(),
                            summary: evidence.summary.clone(),
                            tier: tier(evidence.tier),
                            reversible: evidence.reversible,
                            timestamp: evidence.started_at.unix(),
                            verification: verification_label(verification)
                                .or_else(|| evidence.verification_note().map(str::to_owned)),
                        }
                    })
                    .collect();
                if let Some(verification) = execution.verification_evidence().last() {
                    slice.verification = verification_label(Some(verification));
                }
                let (phase, title, detail) = match execution.finalization_outcome() {
                    Some(DoOutcome::Completed { .. }) => {
                        (ActivityPhase::Reporting, "Done".into(), "Saving to History".into())
                    }
                    Some(DoOutcome::Blocked { .. }) => {
                        (ActivityPhase::Reporting, "Stopped".into(), "Saving to History".into())
                    }
                    Some(DoOutcome::Failed { .. }) => {
                        (ActivityPhase::Failed, "Failed".into(), "Saving to History".into())
                    }
                    None => match execution.lifecycle() {
                        ExecutionLifecycle::Starting => {
                            (ActivityPhase::Starting, "Starting".into(), "You have 5 seconds to stop".into())
                        }
                        ExecutionLifecycle::Running => match execution.step_evidence().last() {
                            Some(step) => (
                                ActivityPhase::Working,
                                format!("Step {} of {}", step.index + 1, execution.total_steps().max(step.index + 1)),
                                step.summary.clone(),
                            ),
                            None => (ActivityPhase::Working, "Working".into(), "Starting the first step".into()),
                        },
                        ExecutionLifecycle::Paused => {
                            (ActivityPhase::Paused, "Paused".into(), "Resume or stop when ready".into())
                        }
                        ExecutionLifecycle::AwaitingApproval(approval) => {
                            (ActivityPhase::Confirming, "Needs your OK".into(), approval.action_summary.clone())
                        }
                        ExecutionLifecycle::Verifying
                        | ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying) => {
                            (ActivityPhase::Verifying, "Done".into(), "Checking the result".into())
                        }
                        ExecutionLifecycle::Stopping
                        | ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping) => {
                            (ActivityPhase::Reporting, "Stopped".into(), "Stopping…".into())
                        }
                    },
                };
                slice.phase = phase;
                slice.title = title;
                slice.detail = detail;
            }
            SessionState::Reporting(report) => set(
                ActivityPhase::Reporting,
                if report.outcome == crate::session::controller::ReportOutcome::Completed { "Done" } else { "Stopped" },
                &report.summary,
            ),
            SessionState::Failed(failure) => {
                set(
                    ActivityPhase::Failed,
                    if failure.task_id.is_some() && failure.goal.is_none() { "Not saved" } else { "Failed" },
                    &failure.message,
                );
                self.slice.can_retry = failure.goal.is_some();
            }
        }
    }
}
