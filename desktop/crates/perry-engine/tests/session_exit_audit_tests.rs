use std::collections::BTreeMap;

use perry_core::date::Date;
use perry_core::trust_guard::TrustTier;
use perry_engine::session::controller::{
    AskSessionState, DismissalDirective, ExecutionApproval, ExecutionFinalizationPhase, ExecutionLifecycle,
    ExecutionParts, ExecutionSessionState, GuideSessionState, InvocationState, ReportOutcome, ReportState,
    SessionController, SessionFailure, SessionState, TalkSessionState, TransitionResult,
};
use perry_runtimes::do_supervisor::DoOutcome;
use uuid::Uuid;

fn started_at() -> Date {
    Date::from_unix(1_700_000_000.0)
}

const TASK_ID: Uuid = Uuid::from_u128(0xee10);

#[test]
fn test_every_session_state_reaches_a_terminal_dismissal() -> TransitionResult {
    for (name, state) in fixture_states() {
        let mut controller = SessionController::new();
        controller.debug_set(state);
        assert_exits(&mut controller, &name)?;
    }
    Ok(())
}

fn assert_exits(controller: &mut SessionController, name: &str) -> TransitionResult {
    for step in 0..=6 {
        match controller.state().clone() {
            SessionState::Idle => return Ok(()),
            SessionState::Reporting(_) | SessionState::Failed(_) => {
                controller.complete_dismissal()?;
                assert_eq!(controller.state(), &SessionState::Idle, "{name}: dismissal after terminal");
                return Ok(());
            }
            SessionState::Executing(execution) => {
                if let Some(outcome) = execution.finalization_outcome() {
                    match outcome {
                        DoOutcome::Completed { .. } | DoOutcome::Blocked { .. } => {
                            controller.report("audit", ReportOutcome::Completed)?;
                        }
                        DoOutcome::Failed { step_summary, reason } => {
                            controller.fail(SessionFailure {
                                task_id: Some(execution.task_id),
                                goal: None,
                                message: format!("{step_summary}: {reason}"),
                            })?;
                        }
                    }
                } else if execution.is_finalized() {
                    controller.commit_finalization(execution.task_id, DoOutcome::blocked("audit"))?;
                } else {
                    controller.request_stop();
                    controller.begin_finalization(DoOutcome::blocked("audit stop"))?;
                }
            }
            SessionState::Invoking(_)
            | SessionState::Guiding(_)
            | SessionState::Asking(_)
            | SessionState::Talking(_) => {
                assert_eq!(controller.request_dismissal(), DismissalDirective::Dismiss, "{name}");
                assert_eq!(controller.state(), &SessionState::Idle, "{name}");
                return Ok(());
            }
        }
        if step == 6 {
            panic!("{name}: no exit after 6 transitions — a state is stuck");
        }
    }
    Ok(())
}

fn fixture_states() -> BTreeMap<String, SessionState> {
    let mut states: BTreeMap<String, SessionState> = [
        ("idle", SessionState::Idle),
        ("invoking", SessionState::Invoking(InvocationState { id: Uuid::new_v4(), started_at: started_at() })),
        (
            "guiding",
            SessionState::Guiding(GuideSessionState::new(
                Uuid::new_v4(),
                "audit",
                started_at(),
                Some("com.apple.finder".into()),
            )),
        ),
        ("asking", SessionState::Asking(AskSessionState::new(Uuid::new_v4(), started_at(), "audit"))),
        ("talking", SessionState::Talking(TalkSessionState::new(Uuid::new_v4(), started_at(), "audit"))),
        ("reporting", SessionState::Reporting(ReportState::new(TASK_ID, "audit", ReportOutcome::Completed))),
        (
            "failed",
            SessionState::Failed(SessionFailure { task_id: Some(TASK_ID), goal: None, message: "audit".into() }),
        ),
    ]
    .into_iter()
    .map(|(name, state)| (name.to_owned(), state))
    .collect();
    for lifecycle in execution_lifecycles() {
        states.insert(format!("executing {}", name(&lifecycle)), SessionState::Executing(execution(lifecycle, None)));
    }
    for (label, lifecycle) in [
        ("finalized-complete", ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying)),
        ("finalized-stopped", ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping)),
    ] {
        states.insert(
            format!("executing {label}"),
            SessionState::Executing(execution(lifecycle, Some(DoOutcome::Completed { steps_run: 0 }))),
        );
    }
    states.insert(
        "executing finalized-failed".into(),
        SessionState::Executing(execution(
            ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping),
            Some(DoOutcome::Failed { step_summary: "audit".into(), reason: "audit".into() }),
        )),
    );
    states
}

fn execution_lifecycles() -> Vec<ExecutionLifecycle> {
    vec![
        ExecutionLifecycle::Starting,
        ExecutionLifecycle::Running,
        ExecutionLifecycle::Paused,
        ExecutionLifecycle::AwaitingApproval(ExecutionApproval {
            id: Uuid::new_v4(),
            action_summary: "audit".into(),
            tier: TrustTier::Orange,
        }),
        ExecutionLifecycle::Verifying,
        ExecutionLifecycle::Stopping,
        ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying),
        ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping),
    ]
}

fn execution(lifecycle: ExecutionLifecycle, outcome: Option<DoOutcome>) -> ExecutionSessionState {
    let mut parts = ExecutionParts::new(
        TASK_ID,
        "audit",
        started_at(),
        Some("com.apple.finder".into()),
        "/tmp/perry-exit-audit",
        lifecycle,
    );
    parts.stop_requested = outcome.is_none() && parts.lifecycle == ExecutionLifecycle::Stopping;
    parts.finalization_outcome = outcome;
    ExecutionSessionState::new(parts)
}

fn name(lifecycle: &ExecutionLifecycle) -> &'static str {
    match lifecycle {
        ExecutionLifecycle::Starting => "starting",
        ExecutionLifecycle::Running => "running",
        ExecutionLifecycle::Paused => "paused",
        ExecutionLifecycle::AwaitingApproval(_) => "awaitingApproval",
        ExecutionLifecycle::Verifying => "verifying",
        ExecutionLifecycle::Stopping => "stopping",
        ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying) => "finalizing.verifying",
        ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping) => "finalizing.stopping",
    }
}
