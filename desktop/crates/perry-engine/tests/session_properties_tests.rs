mod common;

use common::{make_execution, started_at};
use perry_contract::state::activity::ActivityPhase;
use perry_core::trust_guard::TrustTier;
use perry_engine::session::controller::{
    AskSessionState, DismissalDirective, ExecutionLifecycle, ExecutionPhase, GuideSessionState, ReportOutcome,
    SessionController, SessionFailure, SessionState, StepRecord,
};
use perry_engine::tasks::activity::AgentActivityStripState;
use perry_runtimes::do_supervisor::DoOutcome;
use proptest::prelude::*;
use uuid::Uuid;

#[derive(Debug, Clone)]
enum Op {
    Wake,
    StartGuide,
    StartAsk,
    StartExecution,
    Phase(ExecutionPhase),
    AwaitApproval,
    AcceptApproval,
    RecordStep { id: u8, finished: bool },
    Verify { id: u8, verified: bool },
    BeginFinalization(u8),
    Commit(u8),
    Report,
    Fail,
    RequestDismissal,
    RequestStop,
    CompleteDismissal,
}

fn outcome(choice: u8) -> DoOutcome {
    match choice % 3 {
        0 => DoOutcome::Completed { steps_run: 1 },
        1 => DoOutcome::blocked("user stopped the task"),
        _ => DoOutcome::Failed { step_summary: "step".into(), reason: "broke".into() },
    }
}

fn op() -> impl Strategy<Value = Op> {
    let phase = prop_oneof![
        Just(ExecutionPhase::Starting),
        Just(ExecutionPhase::Running),
        Just(ExecutionPhase::Paused),
        Just(ExecutionPhase::Verifying),
        Just(ExecutionPhase::Stopping),
    ];
    prop_oneof![
        Just(Op::Wake),
        Just(Op::StartGuide),
        Just(Op::StartAsk),
        Just(Op::StartExecution),
        phase.prop_map(Op::Phase),
        Just(Op::AwaitApproval),
        Just(Op::AcceptApproval),
        (0u8..4, any::<bool>()).prop_map(|(id, finished)| Op::RecordStep { id, finished }),
        (0u8..4, any::<bool>()).prop_map(|(id, verified)| Op::Verify { id, verified }),
        any::<u8>().prop_map(Op::BeginFinalization),
        any::<u8>().prop_map(Op::Commit),
        Just(Op::Report),
        Just(Op::Fail),
        Just(Op::RequestDismissal),
        Just(Op::RequestStop),
        Just(Op::CompleteDismissal),
    ]
}

fn invoking_id(controller: &SessionController) -> Uuid {
    match controller.state() {
        SessionState::Invoking(invocation) => invocation.id,
        _ => Uuid::new_v4(),
    }
}

fn executing(state: &SessionState) -> Option<&perry_engine::session::controller::ExecutionSessionState> {
    match state {
        SessionState::Executing(execution) => Some(execution),
        _ => None,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn session_controller_keeps_its_invariants(ops in proptest::collection::vec(op(), 1..60)) {
        let mut controller = SessionController::new();
        let mut approval = Uuid::new_v4();
        let mut stop_accepted = false;
        let mut finalizing: Option<DoOutcome> = None;
        for op in ops {
            let before = controller.state().clone();
            let rejected = match op.clone() {
                Op::Wake => controller.wake(started_at(), Uuid::new_v4()).is_err(),
                Op::StartGuide => {
                    let id = invoking_id(&controller);
                    controller.start_guide(GuideSessionState::new(Uuid::new_v4(), "goal", started_at(), None), id).is_err()
                }
                Op::StartAsk => {
                    let id = invoking_id(&controller);
                    controller.start_ask(AskSessionState::new(Uuid::new_v4(), started_at(), "question"), id).is_err()
                }
                Op::StartExecution => {
                    let id = invoking_id(&controller);
                    controller.start_execution(make_execution(ExecutionLifecycle::Starting), id).is_err()
                }
                Op::Phase(phase) => controller.set_execution_phase(phase).is_err(),
                Op::AwaitApproval => {
                    approval = Uuid::new_v4();
                    controller.await_approval(approval, "Send", TrustTier::Orange).is_err()
                }
                Op::AcceptApproval => controller.accept_approval(approval).is_err(),
                Op::RecordStep { id, finished } => controller
                    .record_execution_step(&format!("step-{id}"), &format!("Step {id}"), StepRecord { finished, ..StepRecord::default() })
                    .is_err(),
                Op::Verify { id, verified } => controller.record_verification(&format!("step-{id}"), verified, None, None).is_err(),
                Op::BeginFinalization(choice) => match controller.begin_finalization(outcome(choice)) {
                    Ok((_, decided)) => {
                        finalizing = Some(decided);
                        false
                    }
                    Err(_) => true,
                },
                Op::Commit(choice) => match controller.commit_finalization(common::TASK_ID, finalizing.clone().unwrap_or_else(|| outcome(choice))) {
                    Ok((_, committed)) => {
                        if stop_accepted {
                            prop_assert!(!matches!(committed, DoOutcome::Completed { .. }), "an accepted Stop was committed as completed");
                        }
                        false
                    }
                    Err(_) => true,
                },
                Op::Report => controller.report("summary", ReportOutcome::Completed).is_err(),
                Op::Fail => controller.fail(SessionFailure::message("broke")).is_err(),
                Op::RequestDismissal => {
                    if controller.request_dismissal() == DismissalDirective::StopExecution
                        && executing(controller.state()).is_some_and(|execution| execution.finalization_outcome().is_none())
                    {
                        stop_accepted = true;
                    }
                    false
                }
                Op::RequestStop => {
                    if controller.request_stop() == DismissalDirective::StopExecution
                        && executing(controller.state()).is_some_and(|execution| execution.finalization_outcome().is_none())
                    {
                        stop_accepted = true;
                    }
                    false
                }
                Op::CompleteDismissal => controller.complete_dismissal().is_err(),
            };
            if rejected {
                prop_assert_eq!(controller.state(), &before, "a rejected {:?} changed the state", op);
            }
            if executing(controller.state()).is_none() {
                stop_accepted = false;
                finalizing = None;
            }
            if let Some(execution) = executing(controller.state()) {
                prop_assert_eq!(
                    execution.pending_approval_id().is_some(),
                    matches!(execution.lifecycle(), ExecutionLifecycle::AwaitingApproval(_))
                );
                if let Some(previous) = executing(&before)
                    && previous.task_id == execution.task_id
                {
                    prop_assert!(execution.step_evidence().len() >= previous.step_evidence().len(), "step evidence shrank");
                    prop_assert!(!previous.is_finalized() || execution.is_finalized(), "a finalized execution came back to life");
                }
            }
        }
    }

    #[test]
    fn the_activity_strip_is_a_function_of_the_session(ops in proptest::collection::vec(op(), 1..40), expanded in any::<bool>()) {
        let mut controller = SessionController::new();
        let mut approval = Uuid::new_v4();
        let mut strip = AgentActivityStripState::new();
        strip.slice.is_expanded = expanded;
        for op in ops {
            let _ = match op {
                Op::Wake => controller.wake(started_at(), Uuid::new_v4()),
                Op::StartExecution => {
                    let id = invoking_id(&controller);
                    controller.start_execution(make_execution(ExecutionLifecycle::Starting), id)
                }
                Op::Phase(phase) => controller.set_execution_phase(phase),
                Op::AwaitApproval => {
                    approval = Uuid::new_v4();
                    controller.await_approval(approval, "Send", TrustTier::Orange)
                }
                Op::AcceptApproval => controller.accept_approval(approval),
                Op::RecordStep { id, finished } => controller.record_execution_step(
                    &format!("step-{id}"),
                    &format!("Step {id}"),
                    StepRecord { finished, ..StepRecord::default() },
                ),
                Op::BeginFinalization(choice) => controller.begin_finalization(outcome(choice)).map(|_| ()),
                Op::Commit(choice) => controller.commit_finalization(common::TASK_ID, outcome(choice)).map(|_| ()),
                Op::Report => controller.report("summary", ReportOutcome::Completed),
                Op::RequestStop => {
                    controller.request_stop();
                    Ok(())
                }
                _ => Ok(()),
            };
            strip.apply(controller.state());
            let once = strip.to_slice();
            strip.apply(controller.state());
            prop_assert_eq!(strip.to_slice(), once.clone(), "apply is not idempotent");
            let mut fresh = AgentActivityStripState::new();
            fresh.slice.is_expanded = expanded;
            fresh.apply(controller.state());
            prop_assert_eq!(fresh.to_slice(), once.clone(), "the strip remembered an earlier session state");
            prop_assert_eq!(once.is_expanded, expanded);
            if let Some(execution) = executing(controller.state()) {
                prop_assert_eq!(once.steps.len(), execution.step_evidence().len());
                if execution.finalization_outcome().is_some() {
                    prop_assert!(!once.take_over_available && !once.steering_available);
                }
            }
            if once.retry_available {
                prop_assert_eq!(once.phase, ActivityPhase::Failed);
            }
        }
    }
}
