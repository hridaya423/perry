//! The `session` slice from `SessionState`.

use perry_brain::thread_store::WaitingInput as StoredWaitingInput;
use perry_contract::state::session::{
    AskView, ExecutionPhase as WirePhase, ExecutionView, FinalizationPhase, GuideView, Lifecycle, Outcome,
    ReportOutcome as WireReportOutcome, SessionView, StepEvidence, TalkView, VerificationEvidence,
};
use perry_contract::wire::{Tier, WaitingInput};
use perry_core::trust_guard::TrustTier;
use perry_runtimes::do_supervisor::DoOutcome;

use crate::session::controller::{
    ExecutionFinalizationPhase, ExecutionLifecycle, ExecutionPhase, ExecutionSessionState, ReportOutcome, SessionState,
};

pub fn tier(tier: TrustTier) -> Tier {
    match tier {
        TrustTier::Green => Tier::Green,
        TrustTier::Yellow => Tier::Yellow,
        TrustTier::Orange => Tier::Orange,
        TrustTier::Red => Tier::Red,
    }
}

pub fn outcome(outcome: &DoOutcome) -> Outcome {
    match outcome {
        DoOutcome::Completed { steps_run } => Outcome::Completed { steps_run: *steps_run as i64 },
        DoOutcome::Blocked { reason } => Outcome::Blocked { reason: reason.clone() },
        DoOutcome::Failed { step_summary, reason } => {
            Outcome::Failed { step_summary: step_summary.clone(), reason: reason.clone() }
        }
    }
}

pub fn waiting_input(input: &StoredWaitingInput) -> WaitingInput {
    WaitingInput { id: input.id, text: input.text.clone(), received_at: input.received_at.unix() }
}

fn phase(phase: ExecutionPhase) -> WirePhase {
    match phase {
        ExecutionPhase::Starting => WirePhase::Starting,
        ExecutionPhase::Running => WirePhase::Running,
        ExecutionPhase::Paused => WirePhase::Paused,
        ExecutionPhase::AwaitingApproval => WirePhase::AwaitingApproval,
        ExecutionPhase::Verifying => WirePhase::Verifying,
        ExecutionPhase::Stopping => WirePhase::Stopping,
    }
}

fn lifecycle(lifecycle: &ExecutionLifecycle) -> Lifecycle {
    match lifecycle {
        ExecutionLifecycle::Starting => Lifecycle::Starting,
        ExecutionLifecycle::Running => Lifecycle::Running,
        ExecutionLifecycle::Paused => Lifecycle::Paused,
        ExecutionLifecycle::AwaitingApproval(approval) => Lifecycle::AwaitingApproval {
            id: approval.id,
            action_summary: approval.action_summary.clone(),
            tier: tier(approval.tier),
        },
        ExecutionLifecycle::Verifying => Lifecycle::Verifying,
        ExecutionLifecycle::Stopping => Lifecycle::Stopping,
        ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying) => {
            Lifecycle::Finalizing { phase: FinalizationPhase::Verifying }
        }
        ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping) => {
            Lifecycle::Finalizing { phase: FinalizationPhase::Stopping }
        }
    }
}

pub fn execution(execution: &ExecutionSessionState) -> ExecutionView {
    ExecutionView {
        task_id: execution.task_id,
        goal: execution.goal.clone(),
        started_at: execution.started_at.unix(),
        app_bundle_id: execution.app_bundle_id.clone(),
        provider_route: execution.provider_route.clone(),
        workspace: execution.workspace.to_string_lossy().into_owned(),
        lifecycle: lifecycle(execution.lifecycle()),
        step_evidence: execution
            .step_evidence()
            .iter()
            .map(|step| StepEvidence {
                id: step.id.clone(),
                summary: step.summary.clone(),
                tier: tier(step.tier),
                reversible: step.reversible,
                started_at: step.started_at.unix(),
                index: step.index,
                verification_note: step.verification_note().map(str::to_owned),
            })
            .collect(),
        verification_evidence: execution
            .verification_evidence()
            .iter()
            .map(|evidence| VerificationEvidence {
                step_id: evidence.step_id.clone(),
                verified: evidence.verified,
                warning: evidence.warning.clone(),
                evidence: evidence.evidence.clone(),
            })
            .collect(),
        initial_warnings: execution.initial_warnings().to_vec(),
        total_steps: execution.total_steps(),
        stop_requested: execution.stop_requested(),
        finalization_outcome: execution.finalization_outcome().map(outcome),
        phase: phase(execution.phase()),
        progress: execution.progress(),
        current_tier: execution.current_tier().map(tier),
        is_finalized: execution.is_finalized(),
        pending_approval_id: execution.pending_approval_id(),
    }
}

pub fn session(state: &SessionState) -> SessionView {
    match state {
        SessionState::Idle => SessionView::Idle,
        SessionState::Invoking(invocation) => {
            SessionView::Invoking { id: invocation.id, started_at: invocation.started_at.unix() }
        }
        SessionState::Guiding(guide) => SessionView::Guiding(GuideView {
            id: guide.id,
            thread_id: guide.thread_id,
            goal: guide.goal.clone(),
            started_at: guide.started_at.unix(),
            app_bundle_id: guide.app_bundle_id.clone(),
            planned_steps: guide.planned_steps.clone(),
            steps: guide.steps.clone(),
            presented_step_ids: guide.presented_step_ids.iter().copied().collect(),
            actionable_step_ids: guide.actionable_step_ids.iter().copied().collect(),
        }),
        SessionState::Asking(ask) => SessionView::Asking(AskView {
            id: ask.id,
            thread_id: ask.thread_id,
            pending_guide_request: ask.pending_guide_request.as_ref().map(waiting_input),
            started_at: ask.started_at.unix(),
            question: ask.question.clone(),
            answer_text: ask.answer_text.clone(),
            follow_up_prompt: ask.follow_up_prompt.clone(),
            turn_count: ask.turn_count,
            is_working: ask.is_working,
        }),
        SessionState::Talking(talk) => SessionView::Talking(TalkView {
            id: talk.id,
            thread_id: talk.thread_id,
            started_at: talk.started_at.unix(),
            transcript: talk.transcript.clone(),
            answer_text: talk.answer_text.clone(),
            turn_count: talk.turn_count,
            is_listening: talk.is_listening,
            is_working: talk.is_working,
        }),
        SessionState::Executing(state) => SessionView::Executing(execution(state)),
        SessionState::Reporting(report) => SessionView::Reporting {
            task_id: report.task_id,
            summary: report.summary.clone(),
            outcome: match report.outcome {
                ReportOutcome::Completed => WireReportOutcome::Completed,
                ReportOutcome::Stopped => WireReportOutcome::Stopped,
            },
        },
        SessionState::Failed(failure) => SessionView::Failed {
            task_id: failure.task_id,
            goal: failure.goal.clone(),
            message: failure.message.clone(),
        },
    }
}
