mod foreground_support;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use foreground_support::{
    AnswerProvider, Gate, Harness, Options, barrier, main_actor, persistence_barrier, wait_until,
};
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelEvent, ModelProvider, ModelProviderError, ModelProviderErrorKind,
    ModelRequest, ModelStopReason, ProviderId,
};
use perry_brain::thread_store::{ThreadStore, TurnOutcome};
use perry_contract::state::activity::ActivityPhase;
use perry_core::date::Date;
use perry_core::transcript_store::TranscriptOutcome;
use perry_core::trust_guard::WindowContext;
use perry_drivers::models::screen::ScreenTargetHint;
use perry_engine::session::controller::{
    DismissalDirective, ExecutionLifecycle, ExecutionParts, ExecutionPhase, ExecutionSessionState, ReportOutcome,
    ReportState, SessionController, SessionFailure, SessionState,
};
use perry_engine::shortcuts::spatial_input::SpatialSelection;
use perry_engine::tasks::environment::{EnvironmentProbe, ProbeServices};
use perry_runtimes::do_supervisor::DoOutcome;
use uuid::Uuid;

const STOPPED_WHILE_FINISHING: &str = "stop was requested while finishing; completed actions were not undone";

fn conversations(harness: &Harness) -> Vec<perry_brain::thread_store::PerryThread> {
    ThreadStore::new(harness.directory.path().join("agent-threads")).list()
}

fn execution(task_id: Uuid, goal: &str, workspace: &str) -> ExecutionSessionState {
    ExecutionSessionState::new(ExecutionParts::new(
        task_id,
        goal,
        Date::now(),
        None,
        std::env::temp_dir().join(workspace),
        ExecutionLifecycle::Starting,
    ))
}

fn start(session: &mut SessionController, execution: ExecutionSessionState) {
    let attempt = Uuid::new_v4();
    session.wake(Date::now(), attempt).unwrap();
    session.start_execution(execution, attempt).unwrap();
}

async fn wait_for_running(harness: &Harness) -> ExecutionSessionState {
    let running = wait_until(Duration::from_secs(10), || {
        matches!(harness.state(), SessionState::Executing(execution) if *execution.lifecycle() == ExecutionLifecycle::Running)
    })
    .await;
    assert!(running, "run never reached .running — state: {:?}", harness.state());
    match harness.state() {
        SessionState::Executing(execution) => execution,
        state => panic!("{state:?}"),
    }
}

#[test]
fn test_production_agent_route_consumes_answer_and_terminal_outcome() {
    for reason in [Some(ModelStopReason::EndTurn), Some(ModelStopReason::MaxTokens), None] {
        main_actor(async {
            let harness = Harness::new(AnswerProvider::new(reason.clone()), Options::default());
            let outcome = harness.controller.debug_run("Read the synthetic fixture").await;
            assert_eq!(harness.preview(), "The fixture answer.");
            let history = harness.history();
            let conversations = conversations(&harness);
            assert_eq!(conversations.len(), 1);
            assert_eq!(conversations[0].turns.first().map(|turn| turn.answer.as_str()), Some("The fixture answer."));
            assert!(conversations[0].pending_turn.is_none());
            assert!(harness.controller.agent_coordinator().running_threads().is_empty());
            if reason == Some(ModelStopReason::EndTurn) {
                assert_eq!(outcome, Some(DoOutcome::Completed { steps_run: 0 }));
                assert_eq!(history.first().map(|entry| entry.outcome), Some(TranscriptOutcome::Completed));
                assert_eq!(conversations[0].turns[0].outcome, Some(TurnOutcome::Completed));
            } else {
                assert!(
                    matches!(outcome, Some(DoOutcome::Failed { .. })),
                    "Expected provider failure, received {outcome:?}"
                );
                assert_eq!(history.first().map(|entry| entry.outcome), Some(TranscriptOutcome::Failed));
                assert_eq!(conversations[0].turns[0].outcome, Some(TurnOutcome::Failed));
            }
            harness.dismiss();
        });
    }
}

#[test]
fn test_production_agent_stop_preserves_partial_answer_without_reporting_success() {
    main_actor(async {
        let gate = Arc::new(Gate::default());
        let harness = Rc::new(Harness::new(AnswerProvider::gated(gate.clone()), Options::default()));
        let running = harness.clone();
        let run =
            tokio::task::spawn_local(async move { running.controller.debug_run("Read the synthetic fixture").await });
        gate.wait_for_entry().await;
        let displayed = wait_until(Duration::from_secs(3), || harness.preview() == "The fixture ").await;
        assert!(displayed);
        harness.controller.cancel();
        gate.release();
        let outcome = run.await.unwrap();
        assert!(matches!(outcome, Some(DoOutcome::Blocked { .. })), "Stopped execution must not complete");
        assert_eq!(harness.history().first().map(|entry| entry.outcome), Some(TranscriptOutcome::Stopped));
        let conversations = conversations(&harness);
        let turn = &conversations[0].turns[0];
        assert_eq!(turn.answer, "The fixture ");
        assert_eq!(turn.outcome, Some(TurnOutcome::Interrupted));
        assert_eq!(conversations[0].draft, "Read the synthetic fixture");
        assert!(conversations[0].pending_turn.is_none());
        assert!(harness.controller.agent_coordinator().running_threads().is_empty());
        assert!(!harness.controller.supervisor_active());
        harness.dismiss();
    });
}

#[test]
fn test_stale_agent_stream_cannot_finalize_replacement_execution() {
    main_actor(async {
        let gate = Arc::new(Gate::default());
        let harness = Rc::new(Harness::new(AnswerProvider::gated(gate.clone()), Options::default()));
        let running = harness.clone();
        let run = tokio::task::spawn_local(async move { running.controller.debug_run("Old fixture").await });
        gate.wait_for_entry().await;
        let displayed = wait_until(Duration::from_secs(3), || harness.preview() == "The fixture ").await;
        assert!(displayed);
        let SessionState::Executing(original) = harness.state() else { panic!("Missing execution") };
        let replacement_state = {
            let mut session = harness.session.borrow_mut();
            session
                .fail(SessionFailure {
                    task_id: Some(original.task_id),
                    goal: Some(original.goal.clone()),
                    message: "Worker retired".into(),
                })
                .unwrap();
            session.complete_dismissal().unwrap();
            start(&mut session, execution(Uuid::new_v4(), "Replacement fixture", "replacement"));
            session.set_execution_phase(ExecutionPhase::Running).unwrap();
            session.state().clone()
        };
        gate.release();
        let outcome = run.await.unwrap();
        assert_eq!(outcome, Some(DoOutcome::blocked("the execution session changed")));
        assert_eq!(harness.state(), replacement_state);
        assert_eq!(harness.preview(), "The fixture ");
        assert!(harness.history().is_empty());
        let settled =
            wait_until(Duration::from_secs(3), || harness.controller.agent_coordinator().running_threads().is_empty())
                .await;
        assert!(settled);
        harness.dismiss();
    });
}

#[test]
fn test_invocation_keeps_its_window_until_explicit_selection_or_new_invocation() {
    main_actor(async {
        let harness = Harness::new(AnswerProvider::new(None), Options::default());
        let selection: Rc<RefCell<Option<SpatialSelection>>> = Rc::new(RefCell::new(None));
        let reader = selection.clone();
        let probe = EnvironmentProbe::new(ProbeServices {
            spatial_selection: Rc::new(move || reader.borrow().clone()),
            permission_snapshot_loader: None,
            screen_context_loader: None,
            ..harness_services(&harness)
        });
        let target = ScreenTargetHint {
            bundle_id: Some("fixture.editor".into()),
            process_id: Some(4242),
            window_id: Some(1001),
            window_title: Some("Document".into()),
        };
        probe.pin_invocation_target(Some(target.clone()));
        probe.pin_invocation_target_if_needed();
        assert_eq!(probe.current_target_hint(), target);

        *selection.borrow_mut() = Some(SpatialSelection {
            window: Some(WindowContext { app_bundle_id: "fixture.preview".into(), title: "Selected PDF".into() }),
            rect: Default::default(),
            points: Vec::new(),
        });
        assert_eq!(probe.current_target_hint().process_id, None);
        assert_eq!(probe.current_target_hint().bundle_id.as_deref(), Some("fixture.preview"));
        assert_eq!(probe.current_target_hint().window_title.as_deref(), Some("Selected PDF"));
        *selection.borrow_mut() = None;
        assert_eq!(probe.current_target_hint(), target);

        probe.clear_invocation_target();
        let next = ScreenTargetHint {
            bundle_id: Some("fixture.notes".into()),
            process_id: Some(4343),
            window_id: Some(2002),
            window_title: None,
        };
        probe.pin_invocation_target(Some(next.clone()));
        assert_eq!(probe.current_target_hint(), next);
    });
}

fn harness_services(harness: &Harness) -> ProbeServices {
    foreground_support::probe_services(harness.directory.path())
}

#[test]
fn test_a_circle_drawn_while_perry_is_in_front_gives_a_typed_ask_no_target() {
    main_actor(async {
        let harness = Harness::new(AnswerProvider::new(None), Options::default());
        let perry = perry_platform::workspace::AppRef { id: "perry".into(), name: "Perry".into(), process_id: 4242 };
        let workspace = Arc::new(perry_platform::testing::workspace::MemoryWorkspace {
            front: std::sync::Mutex::new(Some(perry.clone())),
            process_id: 4242,
            ..Default::default()
        });
        let probe = EnvironmentProbe::new(ProbeServices {
            workspace,
            spatial_selection: Rc::new(|| {
                Some(SpatialSelection {
                    window: Some(WindowContext { app_bundle_id: "perry".into(), title: "Perry".into() }),
                    rect: Default::default(),
                    points: Vec::new(),
                })
            }),
            permission_snapshot_loader: None,
            screen_context_loader: None,
            ..harness_services(&harness)
        });
        assert_eq!(probe.process_id(Some("perry")), Some(4242));
        assert_eq!(probe.presentation_target(), None);
    });
}

#[test]
fn test_do_start_during_pending_invocation_adopts_it() {
    main_actor(async {
        let harness = Harness::new(AnswerProvider::new(Some(ModelStopReason::EndTurn)), Options::default());
        harness.wake();
        harness.controller.start("describe the screen", None, None);
        let finished = wait_until(Duration::from_secs(10), || harness.preview() == "The fixture answer.").await;
        assert!(
            finished,
            "Do goal submitted while .invoking never ran — state: {:?}, status: {}",
            harness.state(),
            harness.status()
        );
        harness.controller.join_start_task().await;
    });
}

#[test]
fn test_system_sleep_hands_an_active_run_to_the_user() {
    main_actor(async {
        let gate = Arc::new(Gate::default());
        let harness = Harness::new(AnswerProvider::gated(gate.clone()), Options::default());
        harness.controller.start("hold at the prompt", None, None);
        wait_for_running(&harness).await;

        harness.controller.take_over();
        let handed_off = wait_until(Duration::from_secs(3), || {
            matches!(harness.state(), SessionState::Executing(execution) if *execution.lifecycle() == ExecutionLifecycle::Paused)
        })
        .await;
        assert!(handed_off, "sleep did not settle the run — state: {:?}", harness.state());

        harness.dismiss();
        gate.release();
        harness.controller.join_start_task().await;
    });
}

#[test]
fn test_failed_foreground_task_retry_dispatches_the_replacement_once() {
    main_actor(async {
        let provider = AnswerProvider::fail_once();
        let harness = Harness::new(provider.clone(), Options::default());
        let first = harness.controller.debug_run("retry this task").await;
        assert!(matches!(first, Some(DoOutcome::Failed { .. })), "expected the first attempt to fail, got {first:?}");

        harness.controller.retry();
        let retried = wait_until(Duration::from_secs(10), || provider.call_count() == 2).await;
        assert!(retried, "session state after retry: {:?}, status: {}", harness.state(), harness.status());
        assert_eq!(provider.call_count(), 2);
        harness.controller.join_start_task().await;
    });
}

#[test]
fn test_a_started_task_that_failed_can_be_retried() {
    main_actor(async {
        let provider = AnswerProvider::fail_once();
        let harness = Harness::new(provider.clone(), Options::default());
        harness.controller.start("retry this task", None, None);
        let failed = wait_until(Duration::from_secs(10), || matches!(harness.state(), SessionState::Failed(_))).await;
        assert!(failed, "the first attempt never failed — state: {:?}", harness.state());
        assert_eq!(harness.controller.activity().phase(), ActivityPhase::Failed);

        harness.controller.retry();
        let retried = wait_until(Duration::from_secs(10), || provider.call_count() == 2).await;
        assert!(
            retried,
            "retry was refused — in flight: {}, supervisor: {}, state: {:?}, status: {}",
            harness.controller.start_is_in_flight(),
            harness.controller.supervisor_active(),
            harness.state(),
            harness.status()
        );
        harness.controller.join_start_task().await;
    });
}

#[test]
fn test_stopped_foreground_report_projects_as_stopped() {
    main_actor(async {
        let mut session = SessionController::new();
        start(&mut session, execution(Uuid::new_v4(), "stop this task", "perry-stopped-report"));
        session.set_execution_phase(ExecutionPhase::Running).unwrap();
        assert_eq!(session.request_dismissal(), DismissalDirective::StopExecution);
        let (_, outcome) = session.begin_finalization(DoOutcome::Completed { steps_run: 0 }).unwrap();
        assert_eq!(outcome, DoOutcome::blocked(STOPPED_WHILE_FINISHING));
        session.report("Stopped safely", ReportOutcome::Stopped).unwrap();

        let harness = Harness::with_session(session, AnswerProvider::new(None), Options::default());
        assert_eq!(harness.controller.activity().phase(), ActivityPhase::Reporting);
        assert_eq!(harness.controller.activity().slice.title, "Stopped");
    });
}

#[test]
fn test_stopping_during_foreground_finalization_reports_stopped() {
    main_actor(async {
        let gate = Arc::new(Gate::default());
        let harness = Rc::new(Harness::new(
            AnswerProvider::new(Some(ModelStopReason::EndTurn)),
            Options { finalization_barrier: Some(barrier(gate.clone())), ..Options::default() },
        ));
        let running = harness.clone();
        let operation =
            tokio::task::spawn_local(async move { running.controller.debug_run("stop during finalization").await });
        gate.wait_for_entry().await;
        harness.controller.invoke_activity_stop();
        gate.release();

        let outcome = operation.await.unwrap();
        assert_eq!(outcome, Some(DoOutcome::blocked(STOPPED_WHILE_FINISHING)));
        let SessionState::Reporting(report) = harness.state() else { panic!("expected a stopped report") };
        assert_eq!(report.outcome, ReportOutcome::Stopped);
        assert_eq!(harness.controller.activity().slice.title, "Stopped");
    });
}

#[test]
fn test_stop_during_finalization_persistence_keeps_committed_completion() {
    main_actor(async {
        let gate = Arc::new(Gate::default());
        let harness = Rc::new(Harness::new(
            AnswerProvider::new(Some(ModelStopReason::EndTurn)),
            Options { persistence_barrier: Some(persistence_barrier(gate.clone())), ..Options::default() },
        ));
        let running = harness.clone();
        let operation =
            tokio::task::spawn_local(async move { running.controller.debug_run("stop during persistence").await });
        gate.wait_for_entry().await;
        harness.controller.cancel();
        gate.release();

        let outcome = operation.await.unwrap();
        assert_eq!(outcome, Some(DoOutcome::Completed { steps_run: 0 }));
        let SessionState::Reporting(report) = harness.state() else { panic!("expected a completed report") };
        assert_eq!(report.outcome, ReportOutcome::Completed);
        assert_eq!(harness.history().first().map(|entry| entry.outcome), Some(TranscriptOutcome::Completed));
    });
}

#[derive(Default)]
struct StartupStreamGate {
    calls: AtomicUsize,
    first: Gate,
    second: Gate,
    saw_first_error: AtomicBool,
}

struct StaleErrorProvider {
    gate: Arc<StartupStreamGate>,
}

#[async_trait]
impl ModelProvider for StaleErrorProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("fixture.stale-error")
    }
    fn display_name(&self) -> String {
        "Fixture".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::STREAMING
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        let gate = self.gate.clone();
        let call = gate.calls.fetch_add(1, Ordering::SeqCst) + 1;
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        tokio::spawn(async move {
            if call == 1 {
                gate.first.pause().await;
                gate.saw_first_error.store(true, Ordering::SeqCst);
                let error = ModelProviderError::new(
                    ModelProviderErrorKind::Unavailable,
                    ProviderId::new("fixture"),
                    "first attempt",
                );
                let _ = sender.unbounded_send(Err(perry_brain::error::BrainError::Provider(error)));
            } else {
                gate.second.pause().await;
                let _ = sender.unbounded_send(Ok(ModelEvent::TextDelta("Done.".into())));
                let _ = sender.unbounded_send(Ok(ModelEvent::Done(ModelStopReason::EndTurn)));
            }
        });
        Box::pin(receiver)
    }
    async fn warm(&self) {}
}

#[test]
fn test_stale_startup_error_cannot_overwrite_replacement_attempt() {
    main_actor(async {
        let gate = Arc::new(StartupStreamGate::default());
        let harness = Harness::new(Arc::new(StaleErrorProvider { gate: gate.clone() }), Options::default());
        harness.controller.start("old attempt", None, None);
        let first_called = wait_until(Duration::from_secs(3), || gate.calls.load(Ordering::SeqCst) >= 1).await;
        assert!(first_called, "old attempt never streamed: {:?}", harness.state());
        harness.dismiss();
        let torn_down = wait_until(Duration::from_secs(3), || {
            !harness.controller.supervisor_active() && !harness.controller.start_is_in_flight()
        })
        .await;
        assert!(torn_down, "old attempt's supervisor did not clear: {:?}", harness.state());
        harness.controller.start("replacement attempt", None, None);
        let replacement_called = wait_until(Duration::from_secs(3), || gate.calls.load(Ordering::SeqCst) >= 2).await;
        if !replacement_called {
            gate.first.release();
            gate.second.release();
            panic!(
                "replacement never streamed: {:?}, supervisor active: {}",
                harness.state(),
                harness.controller.supervisor_active()
            );
        }
        let replacement_status = harness.status();
        gate.first.release();
        let first_errored = wait_until(Duration::from_secs(3), || gate.saw_first_error.load(Ordering::SeqCst)).await;
        assert!(first_errored, "stale first stream never errored");
        tokio::task::yield_now().await;

        assert_eq!(harness.status(), replacement_status);
        let SessionState::Executing(state) = harness.state() else {
            panic!("replacement attempt was lost: {:?}", harness.state())
        };
        assert_eq!(state.goal, "replacement attempt");
        harness.dismiss();
        gate.second.release();
        let replacement_cancelled = wait_until(Duration::from_secs(3), || match harness.state() {
            SessionState::Idle => true,
            SessionState::Reporting(report) => report.outcome == ReportOutcome::Stopped,
            _ => false,
        })
        .await;
        assert!(replacement_cancelled, "replacement state: {:?}", harness.state());
    });
}

#[test]
fn test_older_activity_retirement_cannot_clear_replacement_with_same_task_id() {
    main_actor(async {
        let task_id = Uuid::new_v4();
        let mut session = SessionController::new();
        start(&mut session, execution(task_id, "first task", "perry-retirement-race"));
        session.set_execution_phase(ExecutionPhase::Running).unwrap();
        session.set_execution_phase(ExecutionPhase::Verifying).unwrap();
        session.begin_finalization(DoOutcome::Completed { steps_run: 0 }).unwrap();
        session.report("First report", ReportOutcome::Completed).unwrap();
        let harness = Harness::with_session(session, AnswerProvider::new(None), Options::default());
        let old_generation = harness.controller.activity_generation();
        harness.controller.schedule_activity_retirement(task_id, old_generation, Duration::from_millis(20));
        {
            let mut session = harness.session.borrow_mut();
            session.complete_dismissal().unwrap();
            start(&mut session, execution(task_id, "replacement task", "perry-retirement-race"));
            session.set_execution_phase(ExecutionPhase::Running).unwrap();
            session.set_execution_phase(ExecutionPhase::Verifying).unwrap();
            session.begin_finalization(DoOutcome::Completed { steps_run: 0 }).unwrap();
            session.report("Replacement report", ReportOutcome::Completed).unwrap();
        }

        tokio::time::sleep(Duration::from_millis(100)).await;

        assert_eq!(
            harness.state(),
            SessionState::Reporting(ReportState::new(task_id, "Replacement report", ReportOutcome::Completed))
        );
    });
}

#[test]
fn test_typed_steering_still_reaches_the_running_task() {
    main_actor(async {
        let gate = Arc::new(Gate::default());
        let harness = Harness::new(AnswerProvider::gated(gate.clone()), Options::default());
        harness.controller.start("rename the downloads", None, None);
        let execution = wait_for_running(&harness).await;

        harness.controller.steer("rename it final-report instead");
        assert!(harness.status().contains("Steering: rename it final-report instead"));
        let SessionState::Executing(steered) = harness.state() else {
            panic!("typed steering dropped the run — state: {:?}", harness.state())
        };
        assert_eq!(steered.task_id, execution.task_id);

        harness.dismiss();
        gate.release();
        harness.controller.join_start_task().await;
    });
}

#[test]
fn test_capture_is_usable_only_for_a_real_screen_reference() {
    let context = |reference: Option<&str>| perry_runtimes::runtime_types::ScreenContext {
        screenshot_reference_id: reference.map(str::to_owned),
        ..perry_runtimes::runtime_types::ScreenContext::empty()
    };
    assert!(EnvironmentProbe::capture_is_usable(&context(Some("screen:fixture"))));
    assert!(!EnvironmentProbe::capture_is_usable(&context(Some("screen:failed:abc"))));
    assert!(!EnvironmentProbe::capture_is_usable(&context(Some("window:1"))));
    assert!(!EnvironmentProbe::capture_is_usable(&context(None)));
}
