mod foreground_support;

use foreground_support::{AnswerProvider, Harness, Options, main_actor};
use perry_brain::model_types::ModelStopReason;
use perry_contract::state::activity::ActivityPhase;
use perry_engine::session::controller::SessionState;
use perry_engine::tasks::activity::AgentActivityStripState;
use perry_runtimes::do_supervisor::DoOutcome;

fn strip(state: &SessionState) -> AgentActivityStripState {
    let mut strip = AgentActivityStripState::default();
    strip.apply(state);
    strip
}

#[test]
fn test_successful_run_whose_history_save_fails_offers_no_retry() {
    main_actor(async {
        let harness = Harness::new(
            AnswerProvider::new(Some(ModelStopReason::EndTurn)),
            Options { unsavable_history: true, ..Options::default() },
        );

        let outcome = harness.controller.debug_run("Read the fixture").await;

        assert_eq!(outcome, Some(DoOutcome::Completed { steps_run: 0 }));
        let state = harness.state();
        let SessionState::Failed(failure) = &state else {
            panic!("expected the History failure to show, got {state:?}")
        };
        assert_eq!(failure.goal, None);
        assert_eq!(failure.message, "Done, but I couldn’t save it to History.");
        let strip = strip(&state);
        assert_eq!(strip.phase(), ActivityPhase::Failed);
        assert_eq!(strip.slice.detail, "Done, but I couldn’t save it to History.");
        assert!(!strip.retry_is_available());
    });
}

#[test]
fn test_run_that_failed_still_offers_retry() {
    main_actor(async {
        let harness = Harness::new(AnswerProvider::failing("the model fell over"), Options::default());

        let outcome = harness.controller.debug_run("Read the fixture").await;

        assert!(matches!(outcome, Some(DoOutcome::Failed { .. })), "expected a failed run, got {outcome:?}");
        let state = harness.state();
        let SessionState::Failed(failure) = &state else { panic!("expected a failed session, got {state:?}") };
        assert_eq!(failure.goal.as_deref(), Some("Read the fixture"));
        let strip = strip(&state);
        assert!(strip.retry_is_available());
        assert_eq!(strip.slice.title, "Failed");
    });
}
