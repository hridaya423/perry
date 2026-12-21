mod common;

use common::{GUIDE_ID, TASK_ID, make_execution, start_execution, start_guide, started_at, wake};
use perry_contract::state::activity::ActivityPhase;
use perry_core::trust_guard::TrustTier;
use perry_engine::session::controller::{
    DismissalDirective, ExecutionApproval, ExecutionFinalizationPhase, ExecutionLifecycle, ExecutionPhase,
    ExecutionStepEvidence, GuideSessionState, InvocationState, PlannedGuideStep, ReportOutcome, ReportState,
    STOP_WHILE_FINISHING, SessionController, SessionFailure, SessionState, StepRecord,
};
use perry_engine::tasks::activity::AgentActivityStripState;
use perry_runtimes::do_supervisor::DoOutcome;
use uuid::Uuid;

fn completed(steps_run: usize) -> DoOutcome {
    DoOutcome::Completed { steps_run }
}

fn step() -> StepRecord {
    StepRecord::default()
}

fn finished() -> StepRecord {
    StepRecord { finished: true, ..StepRecord::default() }
}

fn guide(goal: &str, app: Option<&str>) -> GuideSessionState {
    GuideSessionState::new(GUIDE_ID, goal, started_at(), app.map(str::to_owned))
}

fn executing(controller: &SessionController) -> perry_engine::session::controller::ExecutionSessionState {
    match controller.state() {
        SessionState::Executing(execution) => execution.clone(),
        state => panic!("expected an executing session, got {state:?}"),
    }
}

fn guiding(controller: &SessionController) -> GuideSessionState {
    match controller.state() {
        SessionState::Guiding(guide) => guide.clone(),
        state => panic!("expected a guiding session, got {state:?}"),
    }
}

#[test]
fn test_finished_guide_cannot_be_recorded_as_stopped_during_dismissal() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_guide(&mut controller, guide("Show me how to rename this file", Some("com.apple.finder"))).unwrap();
    controller.finish_guide("Guide complete", ReportOutcome::Completed).unwrap();
    assert_eq!(
        controller.state(),
        &SessionState::Reporting(ReportState::new(GUIDE_ID, "Guide complete", ReportOutcome::Completed))
    );
    assert_eq!(controller.request_dismissal(), DismissalDirective::Dismiss);
    assert_eq!(controller.state(), &SessionState::Idle);
}

#[test]
fn test_guide_finish_defaults_to_stopped_outcome() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_guide(&mut controller, guide("Show me how to rename this file", Some("com.apple.finder"))).unwrap();
    controller.finish_guide("Stopped before the goal was verified", ReportOutcome::Stopped).unwrap();
    assert_eq!(
        controller.state(),
        &SessionState::Reporting(ReportState::new(
            GUIDE_ID,
            "Stopped before the goal was verified",
            ReportOutcome::Stopped
        ))
    );
}

#[test]
fn test_execution_lifecycle_makes_substates_mutually_exclusive() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.set_execution_phase(ExecutionPhase::Paused).unwrap();
    let approval_id = Uuid::new_v4();
    controller.await_approval(approval_id, "", TrustTier::Green).unwrap();

    let awaiting = executing(&controller);
    assert_eq!(awaiting.phase(), ExecutionPhase::AwaitingApproval);
    assert_eq!(awaiting.pending_approval_id(), Some(approval_id));
    assert!(controller.set_execution_phase(ExecutionPhase::Paused).is_err());

    assert!(controller.set_execution_phase(ExecutionPhase::Running).is_err());
    assert!(controller.approval_is_current(approval_id));
    controller.accept_approval(approval_id).unwrap();
    assert!(!controller.approval_is_current(approval_id));
    controller.set_execution_phase(ExecutionPhase::Verifying).unwrap();
    controller.begin_finalization(completed(0)).unwrap();
    controller.report("Renamed and verified the file", ReportOutcome::Completed).unwrap();
    assert_eq!(
        controller.state(),
        &SessionState::Reporting(ReportState::new(TASK_ID, "Renamed and verified the file", ReportOutcome::Completed))
    );
    let mut reported = AgentActivityStripState::new();
    reported.apply(controller.state());
    assert_eq!(reported.phase(), ActivityPhase::Reporting);
    assert_eq!(reported.slice.title, "Done");
    assert_eq!(reported.slice.detail, "Renamed and verified the file");
}

#[test]
fn test_execution_state_carries_activity_metadata_through_pause_approval_and_report() {
    let mut controller = SessionController::new();
    let approval_id = Uuid::new_v4();
    let step_started_at = started_at().adding(4.0);

    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_planned_step_count(2).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller
        .record_execution_step(
            "rename",
            "Rename the file",
            StepRecord {
                tier: TrustTier::Yellow,
                reversible: true,
                index: 1,
                started_at: step_started_at,
                finished: false,
            },
        )
        .unwrap();
    controller.set_execution_phase(ExecutionPhase::Paused).unwrap();
    controller.await_approval(approval_id, "Send the renamed file", TrustTier::Orange).unwrap();

    let awaiting = executing(&controller);
    assert_eq!(
        awaiting.step_evidence(),
        [ExecutionStepEvidence::new("rename", "Rename the file").with(TrustTier::Yellow, true, step_started_at, 1)]
    );
    assert_eq!(
        awaiting.lifecycle(),
        &ExecutionLifecycle::AwaitingApproval(ExecutionApproval {
            id: approval_id,
            action_summary: "Send the renamed file".into(),
            tier: TrustTier::Orange,
        })
    );
    assert_eq!(awaiting.progress(), 0.5);

    controller.accept_approval(approval_id).unwrap();
    controller.begin_finalization(completed(1)).unwrap();
    controller.report("Renamed and verified the file", ReportOutcome::Completed).unwrap();
    assert_eq!(
        controller.state(),
        &SessionState::Reporting(ReportState::new(TASK_ID, "Renamed and verified the file", ReportOutcome::Completed))
    );
}

#[test]
fn test_failure_retains_foreground_retry_identity_in_typed_state() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    let failure = SessionFailure {
        task_id: Some(TASK_ID),
        goal: Some("Rename the selected file".into()),
        message: "Window target closed".into(),
    };
    controller.fail(failure.clone()).unwrap();

    assert_eq!(controller.state(), &SessionState::Failed(failure));
    let mut failed = AgentActivityStripState::new();
    failed.apply(controller.state());
    assert_eq!(failed.phase(), ActivityPhase::Failed);
    assert!(failed.retry_is_available());
    assert_eq!(failed.slice.detail, "Window target closed");
}

#[test]
fn test_dismissal_invalidates_approval_before_the_card_can_appear() {
    let mut controller = SessionController::new();
    let approval_id = Uuid::new_v4();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.await_approval(approval_id, "", TrustTier::Green).unwrap();

    assert!(controller.approval_is_current(approval_id));
    assert_eq!(controller.request_dismissal(), DismissalDirective::StopExecution);
    assert!(!controller.approval_is_current(approval_id));
    let execution = executing(&controller);
    assert_eq!(execution.phase(), ExecutionPhase::Stopping);
    assert_eq!(execution.pending_approval_id(), None);
}

#[test]
fn test_illegal_operations_preserve_the_current_state() {
    let mut controller = SessionController::new();
    let guide = GuideSessionState::new(GUIDE_ID, "Show the full path", started_at(), None);

    assert!(start_guide(&mut controller, guide).is_err());
    assert_eq!(controller.state(), &SessionState::Idle);

    wake(&mut controller).unwrap();
    let invoking = controller.state().clone();
    assert!(controller.report("Impossible", ReportOutcome::Completed).is_err());
    assert_eq!(controller.state(), &invoking);

    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    let starting = controller.state().clone();
    assert!(controller.report("Not finished", ReportOutcome::Completed).is_err());
    assert_eq!(controller.state(), &starting);
}

#[test]
fn test_failure_carries_a_concrete_reason_and_can_be_dismissed() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    controller.fail(SessionFailure::message("Window target closed")).unwrap();
    assert_eq!(controller.state(), &SessionState::Failed(SessionFailure::message("Window target closed")));

    assert_eq!(controller.request_dismissal(), DismissalDirective::Dismiss);
    assert_eq!(controller.state(), &SessionState::Idle);
}

#[test]
fn test_execution_dismissal_requests_transactional_stop_and_preserves_evidence() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.set_planned_step_count(1).unwrap();
    controller.record_execution_step("rename", "Rename the file", step()).unwrap();
    controller.record_verification("rename", false, Some("Window title did not change"), None).unwrap();

    assert_eq!(controller.request_dismissal(), DismissalDirective::StopExecution);
    let stopping = executing(&controller);
    assert_eq!(stopping.phase(), ExecutionPhase::Stopping);
    assert_eq!(stopping.steps(), ["Rename the file"]);
    assert_eq!(stopping.verification_results(), [false]);
    assert_eq!(stopping.warnings(), ["Window title did not change"]);
    assert_eq!(controller.request_dismissal(), DismissalDirective::StopExecution);
    assert!(controller.complete_dismissal().is_err());
    assert_eq!(controller.state(), &SessionState::Executing(stopping));
}

#[test]
fn test_reporting_requires_finalization() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.set_execution_phase(ExecutionPhase::Verifying).unwrap();
    let verifying = controller.state().clone();

    assert!(controller.report("Too early", ReportOutcome::Completed).is_err());
    assert_eq!(controller.state(), &verifying);
    controller.begin_finalization(completed(0)).unwrap();
    controller.report("Verified", ReportOutcome::Completed).unwrap();
    controller.complete_dismissal().unwrap();
    assert_eq!(controller.state(), &SessionState::Idle);
}

#[test]
fn test_guide_evidence_deduplicates_presented_and_actionable_steps() {
    let mut controller = SessionController::new();
    let step_id = Uuid::new_v4();
    wake(&mut controller).unwrap();
    start_guide(&mut controller, guide("Rename a file", Some("com.apple.finder"))).unwrap();
    controller.record_guide_step(step_id, "Select Rename", true).unwrap();
    controller.record_guide_step(step_id, "Select Rename", true).unwrap();

    let guide = guiding(&controller);
    assert_eq!(guide.steps, ["Select Rename"]);
    assert_eq!(guide.presented_step_ids, [step_id].into());
    assert_eq!(guide.actionable_step_ids, [step_id].into());
}

#[test]
fn test_replacing_guide_plan_does_not_claim_presented_evidence() {
    let mut controller = SessionController::new();
    let first_id = Uuid::new_v4();
    let second_id = Uuid::new_v4();
    wake(&mut controller).unwrap();
    start_guide(&mut controller, guide("Rename a file", Some("com.apple.finder"))).unwrap();
    controller.record_guide_step(Uuid::new_v4(), "Old step", true).unwrap();
    controller
        .replace_guide_plan(&[
            PlannedGuideStep { id: first_id, instruction: "Open the menu".into(), actionable: true },
            PlannedGuideStep { id: second_id, instruction: "Read the result".into(), actionable: false },
        ])
        .unwrap();

    let guide = guiding(&controller);
    assert_eq!(guide.planned_steps, ["Open the menu", "Read the result"]);
    assert_eq!(guide.steps, ["Old step"]);
    assert_eq!(guide.presented_step_ids.len(), 1);
    assert_eq!(guide.actionable_step_ids.len(), 1);
}

#[test]
fn test_execution_evidence_and_finalization_remain_in_one_payload() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_planned_step_count(2).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.record_execution_step("rename", "Rename the file", step()).unwrap();
    controller.record_execution_step("rename", "Rename the file", step()).unwrap();
    controller.record_verification("rename", false, Some("Rename the file: title did not change"), None).unwrap();
    let (finalized, _) = controller.begin_finalization(completed(1)).unwrap();

    assert_eq!(finalized.total_steps(), 2);
    assert_eq!(finalized.steps(), ["Rename the file"]);
    assert_eq!(finalized.verification_results(), [false]);
    assert_eq!(finalized.warnings(), ["Rename the file: title did not change"]);
    assert!(finalized.is_finalized());
    assert!(controller.begin_finalization(completed(0)).is_err());
    assert!(controller.set_execution_phase(ExecutionPhase::Running).is_err());
    assert!(controller.set_planned_step_count(3).is_err());
    assert!(controller.record_execution_step("another", "Another step", step()).is_err());
    assert!(controller.record_verification("rename", true, None, None).is_err());
    assert_eq!(controller.state(), &SessionState::Executing(finalized));
}

#[test]
fn test_execution_evidence_preserves_repeated_summaries_with_distinct_ids() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.record_execution_step("rename-first", "Rename the file", step()).unwrap();
    controller.record_execution_step("rename-second", "Rename the file", step()).unwrap();
    let (finalized, _) = controller.begin_finalization(completed(2)).unwrap();

    assert_eq!(finalized.steps(), ["Rename the file", "Rename the file"]);
    assert_eq!(
        finalized.step_evidence().iter().map(|step| step.id.as_str()).collect::<Vec<_>>(),
        ["rename-first", "rename-second"]
    );
}

#[test]
fn test_execution_evidence_rejects_conflicts_and_unknown_verification() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.record_execution_step("rename", "Rename the file", step()).unwrap();
    let recorded = controller.state().clone();

    assert!(controller.record_execution_step("rename", "Move the file", step()).is_err());
    assert!(controller.record_verification("unknown", true, None, None).is_err());
    assert_eq!(controller.state(), &recorded);
}

#[test]
fn test_start_execution_rejects_dirty_or_pre_finalized_payload() {
    let mut controller = SessionController::new();
    let invalid = make_execution(ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying));

    wake(&mut controller).unwrap();
    let invoking = controller.state().clone();
    assert!(start_execution(&mut controller, invalid).is_err());
    assert_eq!(controller.state(), &invoking);
}

#[test]
fn test_guide_steps_use_ids_rather_than_instruction_text_for_identity() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_guide(&mut controller, guide("Rename two files", Some("com.apple.finder"))).unwrap();
    controller.record_guide_step(Uuid::new_v4(), "Select Rename", true).unwrap();
    controller.record_guide_step(Uuid::new_v4(), "Select Rename", true).unwrap();

    let guide = guiding(&controller);
    assert_eq!(guide.steps, ["Select Rename", "Select Rename"]);
    assert_eq!(guide.presented_step_ids.len(), 2);
    assert_eq!(guide.actionable_step_ids.len(), 2);
}

#[test]
fn test_negative_planned_step_count_preserves_execution() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    let starting = controller.state().clone();
    assert!(controller.set_planned_step_count(-1).is_err());
    assert_eq!(controller.state(), &starting);
}

#[test]
fn test_finalization_retires_approval_and_rejects_late_execution_updates() {
    let mut controller = SessionController::new();
    let approval_id = Uuid::new_v4();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.record_execution_step("rename", "Rename the file", step()).unwrap();
    controller.await_approval(approval_id, "", TrustTier::Green).unwrap();
    assert!(controller.approval_is_current(approval_id));

    let (finalized, _) = controller.begin_finalization(DoOutcome::blocked("user stopped the task")).unwrap();
    let frozen = controller.state().clone();
    assert_eq!(finalized.lifecycle(), &ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping));
    assert_eq!(finalized.pending_approval_id(), None);
    assert!(!controller.approval_is_current(approval_id));
    assert!(controller.await_approval(Uuid::new_v4(), "", TrustTier::Green).is_err());
    assert!(controller.set_execution_phase(ExecutionPhase::Running).is_err());
    assert!(controller.record_execution_step("late", "Late action", step()).is_err());
    assert!(controller.record_verification("rename", true, None, None).is_err());
    assert!(controller.set_planned_step_count(2).is_err());
    assert!(controller.begin_finalization(DoOutcome::blocked("user stopped the task")).is_err());
    assert_eq!(controller.state(), &frozen);

    controller.report("Stopped before approval", ReportOutcome::Completed).unwrap();
    assert_eq!(
        controller.state(),
        &SessionState::Reporting(ReportState::new(TASK_ID, "Stopped before approval", ReportOutcome::Completed))
    );
}

#[test]
fn test_startup_failure_can_finalize_before_the_runtime_starts() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();

    let (finalized, _) = controller.begin_finalization(DoOutcome::blocked("user stopped the task")).unwrap();
    assert_eq!(finalized.lifecycle(), &ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping));
    assert!(finalized.steps().is_empty());
    controller.fail(SessionFailure::message("Runtime unavailable")).unwrap();
    assert_eq!(controller.state(), &SessionState::Failed(SessionFailure::message("Runtime unavailable")));
}

#[test]
fn test_accepted_approval_resumes_its_task_and_cannot_be_reused() {
    let mut controller = SessionController::new();
    let approval_id = Uuid::new_v4();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.await_approval(approval_id, "", TrustTier::Green).unwrap();
    let waiting = controller.state().clone();

    assert!(controller.set_execution_phase(ExecutionPhase::Running).is_err());
    assert!(controller.accept_approval(Uuid::new_v4()).is_err());
    assert_eq!(controller.state(), &waiting);
    controller.accept_approval(approval_id).unwrap();
    let running = executing(&controller);
    assert_eq!(running.lifecycle(), &ExecutionLifecycle::Running);
    assert_eq!(running.pending_approval_id(), None);
    assert!(controller.accept_approval(approval_id).is_err());
    assert_eq!(controller.state(), &SessionState::Executing(running));
    controller.set_execution_phase(ExecutionPhase::Verifying).unwrap();
}

#[test]
fn test_late_steps_cannot_revive_paused_or_stopping_execution() {
    for phase in [ExecutionPhase::Paused, ExecutionPhase::Stopping] {
        let mut controller = SessionController::new();
        wake(&mut controller).unwrap();
        start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
        controller.set_execution_phase(ExecutionPhase::Running).unwrap();
        controller.record_execution_step("in-flight", "Existing action", step()).unwrap();
        controller.set_execution_phase(phase).unwrap();
        let before = controller.state().clone();

        assert!(controller.record_execution_step("late", "Late action", step()).is_err());
        assert_eq!(controller.state(), &before);
        controller.record_execution_step("landed", "Action that finished", finished()).unwrap();
        controller.record_verification("in-flight", true, None, None).unwrap();
        let execution = executing(&controller);
        assert_eq!(execution.phase(), phase);
        assert_eq!(execution.steps(), ["Existing action", "Action that finished"]);
        assert_eq!(execution.verification_results(), [true]);
    }
}

#[test]
fn test_finished_steps_cannot_be_recorded_after_finalization() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.begin_finalization(DoOutcome::blocked("user stopped the task")).unwrap();
    let frozen = controller.state().clone();
    assert!(controller.record_execution_step("late", "Late action", finished()).is_err());
    assert_eq!(controller.state(), &frozen);
}

#[test]
fn test_execution_cannot_record_steps_before_starting() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    let starting = controller.state().clone();
    assert!(controller.record_execution_step("early", "Early action", step()).is_err());
    assert_eq!(controller.state(), &starting);
}

#[test]
fn test_stop_wins_over_late_completion_without_erasing_action_evidence() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.record_execution_step("rename", "Renamed the file", step()).unwrap();
    controller.record_verification("rename", true, None, None).unwrap();
    assert_eq!(controller.request_dismissal(), DismissalDirective::StopExecution);

    let (execution, outcome) = controller.begin_finalization(completed(1)).unwrap();
    assert_eq!(execution.lifecycle(), &ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping));
    assert_eq!(outcome, DoOutcome::blocked(STOP_WHILE_FINISHING));
    assert_eq!(execution.steps(), ["Renamed the file"]);
    assert_eq!(execution.verification_results(), [true]);
    assert_eq!(controller.state(), &SessionState::Executing(execution));
}

#[test]
fn test_completion_cannot_succeed_before_starting_or_while_approval_is_pending() {
    for awaiting_approval in [false, true] {
        let mut controller = SessionController::new();
        wake(&mut controller).unwrap();
        start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
        if awaiting_approval {
            controller.set_execution_phase(ExecutionPhase::Running).unwrap();
            controller.await_approval(Uuid::new_v4(), "", TrustTier::Green).unwrap();
        }

        let (execution, outcome) = controller.begin_finalization(completed(0)).unwrap();
        assert_eq!(execution.lifecycle(), &ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping));
        assert_eq!(execution.pending_approval_id(), None);
        assert_eq!(
            outcome,
            DoOutcome::Failed {
                step_summary: "completion".into(),
                reason: "completion arrived before execution was allowed to finish".into(),
            }
        );
    }
}

#[test]
fn test_dismissal_after_finalization_does_not_rewrite_the_committed_outcome() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.set_execution_phase(ExecutionPhase::Verifying).unwrap();
    let (finalized, outcome) = controller.begin_finalization(completed(0)).unwrap();

    assert_eq!(controller.request_dismissal(), DismissalDirective::StopExecution);
    let stopped = executing(&controller);
    assert_eq!(stopped.lifecycle(), &ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Stopping));
    assert_eq!(outcome, completed(0));
    assert_eq!(finalized.lifecycle(), &ExecutionLifecycle::Finalizing(ExecutionFinalizationPhase::Verifying));
}

#[test]
fn test_stale_invocation_cannot_start_execution_after_new_attempt() {
    let mut controller = SessionController::new();
    let first_attempt = Uuid::new_v4();
    let second_attempt = Uuid::new_v4();
    controller.wake(started_at(), first_attempt).unwrap();
    controller.cancel_invocation(first_attempt).unwrap();
    controller.wake(started_at(), second_attempt).unwrap();

    assert!(controller.start_execution(make_execution(ExecutionLifecycle::Starting), first_attempt).is_err());
    assert_eq!(
        controller.state(),
        &SessionState::Invoking(InvocationState { id: second_attempt, started_at: started_at() })
    );
}

#[test]
fn test_activity_stop_records_typed_intent_before_cancellation() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();

    assert_eq!(controller.request_stop(), DismissalDirective::StopExecution);
    let execution = executing(&controller);
    assert!(execution.stop_requested());
    assert_eq!(execution.lifecycle(), &ExecutionLifecycle::Stopping);
}

#[test]
fn test_committed_finalization_ignores_stop_during_persistence() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    controller.begin_finalization(completed(0)).unwrap();
    let mut activity = AgentActivityStripState::new();
    activity.apply(controller.state());
    assert!(activity.stop_is_available());
    let (committed, _) = controller.commit_finalization(TASK_ID, completed(0)).unwrap();

    activity.apply(controller.state());
    assert!(!activity.stop_is_available());
    assert_eq!(controller.request_stop(), DismissalDirective::Dismiss);
    assert_eq!(controller.state(), &SessionState::Executing(committed));
    controller.report("Finished", ReportOutcome::Completed).unwrap();
    assert_eq!(
        controller.state(),
        &SessionState::Reporting(ReportState::new(TASK_ID, "Finished", ReportOutcome::Completed))
    );
}

#[test]
fn test_committed_failed_finalization_cannot_be_reported_as_completed() {
    let mut controller = SessionController::new();
    wake(&mut controller).unwrap();
    start_execution(&mut controller, make_execution(ExecutionLifecycle::Starting)).unwrap();
    controller.set_execution_phase(ExecutionPhase::Running).unwrap();
    let failure = || DoOutcome::Failed { step_summary: "Typed action".into(), reason: "fixture failure".into() };
    controller.begin_finalization(failure()).unwrap();
    let (committed, outcome) = controller.commit_finalization(TASK_ID, failure()).unwrap();

    assert_eq!(outcome, failure());
    let mut activity = AgentActivityStripState::new();
    activity.apply(controller.state());
    assert_eq!(activity.phase(), ActivityPhase::Failed);
    assert!(!activity.stop_is_available());
    assert!(controller.report("failed", ReportOutcome::Completed).is_err());
    assert_eq!(controller.state(), &SessionState::Executing(committed));
}
