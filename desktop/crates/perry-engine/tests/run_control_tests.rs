mod foreground_support;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use foreground_support::{AnswerProvider, Gate, Harness, Options, main_actor, routine, wait_until};
use perry_core::transcript_store::TranscriptOutcome;
use perry_drivers::testing::FakeScreenWorker;
use perry_engine::session::controller::{ExecutionLifecycle, SessionState};
use tokio::sync::Semaphore;

fn executed(harness: &Harness) -> usize {
    harness.worker.executed.lock().unwrap().len()
}

fn supervisor_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
}

fn lifecycle(harness: &Harness) -> Option<ExecutionLifecycle> {
    match harness.state() {
        SessionState::Executing(execution) => Some(execution.lifecycle().clone()),
        _ => None,
    }
}

/// A harness whose status hook runs `press` once, from a fresh main-actor task, right after the
/// routine's strip says "Getting ready", the moment the person can first see the Stop button.
fn routine_harness(press: Rc<dyn Fn(&Harness)>, options: Options) -> Rc<Harness> {
    let slot: Rc<RefCell<Option<Rc<Harness>>>> = Rc::new(RefCell::new(None));
    let fired = Rc::new(Cell::new(false));
    let hook_slot = slot.clone();
    let on_status: Rc<dyn Fn(&str)> = Rc::new(move |status: &str| {
        if !status.starts_with("Getting ready with") || fired.replace(true) {
            return;
        }
        let harness = hook_slot.borrow().clone().expect("harness");
        let press = press.clone();
        tokio::task::spawn_local(async move { press(&harness) });
    });
    let harness = Rc::new(Harness::new(AnswerProvider::new(None), Options { on_status: Some(on_status), ..options }));
    *slot.borrow_mut() = Some(harness.clone());
    harness
}

async fn settle(harness: &Harness) {
    let settled = wait_until(Duration::from_secs(10), || !harness.controller.start_is_in_flight()).await;
    assert!(settled, "the routine never settled: {:?}", harness.state());
}

#[test]
fn test_stop_during_routine_setup_runs_no_action() {
    main_actor(async {
        let harness = routine_harness(Rc::new(|harness: &Harness| harness.dismiss()), Options::default());
        harness.controller.start_routine(routine(3), HashMap::new());
        settle(&harness).await;

        assert_eq!(executed(&harness), 0, "a Stop accepted during setup let the routine act");
        let history = harness.history();
        assert_eq!(history.first().map(|entry| entry.outcome), Some(TranscriptOutcome::Stopped));
        assert_eq!(history.first().map(|entry| entry.steps.len()), Some(executed(&harness)));
    });
}

#[test]
fn test_strip_stop_during_routine_setup_runs_no_action() {
    main_actor(async {
        let harness = routine_harness(Rc::new(|harness: &Harness| harness.controller.cancel()), Options::default());
        harness.controller.start_routine(routine(3), HashMap::new());
        settle(&harness).await;

        assert_eq!(executed(&harness), 0, "the strip's Stop during setup was lost");
        let history = harness.history();
        assert_eq!(history.first().map(|entry| entry.outcome), Some(TranscriptOutcome::Stopped));
    });
}

#[test]
fn test_pause_during_routine_setup_creates_supervisor_paused() {
    main_actor(async {
        let harness = routine_harness(Rc::new(|harness: &Harness| harness.controller.pause()), Options::default());
        harness.controller.start_routine(routine(3), HashMap::new());

        let paused =
            wait_until(Duration::from_secs(5), || lifecycle(&harness) == Some(ExecutionLifecycle::Paused)).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(paused, "a Pause pressed during setup did not pause the run: {:?}", harness.state());
        assert_eq!(executed(&harness), 0, "a run paused during setup acted before Resume");

        harness.controller.resume();
        settle(&harness).await;
        assert_eq!(executed(&harness), 3);
        assert!(matches!(harness.state(), SessionState::Reporting(_)), "{:?}", harness.state());
    });
}

#[test]
fn test_rapid_pause_resume_ends_in_the_last_pressed_state() {
    let supervisor = supervisor_runtime();
    for presses in [1usize, 2, 5, 16] {
        main_actor(async {
            let gate = Arc::new(Semaphore::new(1));
            let worker = FakeScreenWorker { gate: Some(gate.clone()), ..FakeScreenWorker::default() };
            let harness = Harness::new(
                AnswerProvider::new(None),
                Options {
                    worker: Some(worker),
                    supervisor_runtime: Some(supervisor.handle().clone()),
                    ..Options::default()
                },
            );
            harness.controller.start_routine(routine(3), HashMap::new());
            let running = wait_until(Duration::from_secs(5), || executed(&harness) == 1).await;
            assert!(running, "{:?}", harness.state());

            for _ in 0..presses {
                harness.controller.pause();
                harness.controller.resume();
            }
            gate.add_permits(10);
            settle(&harness).await;

            assert_eq!(executed(&harness), 3, "the run stopped short after the last press was Resume");
            assert!(matches!(harness.state(), SessionState::Reporting(_)), "{:?}", harness.state());
        });
    }

    for presses in [1usize, 2, 5, 16] {
        main_actor(async {
            let gate = Arc::new(Gate::default());
            let harness = Harness::new(AnswerProvider::gated(gate.clone()), Options::default());
            harness.controller.start("hold at the prompt", None, None);
            let running =
                wait_until(Duration::from_secs(5), || lifecycle(&harness) == Some(ExecutionLifecycle::Running)).await;
            assert!(running, "{:?}", harness.state());

            for _ in 0..presses {
                harness.controller.pause();
                harness.controller.resume();
            }
            assert_eq!(lifecycle(&harness), Some(ExecutionLifecycle::Running));
            gate.release();
            settle(&harness).await;
            assert!(matches!(harness.state(), SessionState::Reporting(_)), "{:?}", harness.state());
        });
    }
}

#[test]
fn test_action_admitted_after_pause_is_reported() {
    let supervisor = supervisor_runtime();
    main_actor(async {
        let slot: Rc<RefCell<Option<Rc<Harness>>>> = Rc::new(RefCell::new(None));
        let fired = Rc::new(Cell::new(false));
        let hook_slot = slot.clone();
        let on_session_change: Rc<dyn Fn(&SessionState)> = Rc::new(move |state: &SessionState| {
            let SessionState::Executing(execution) = state else { return };
            if execution.verification_evidence().len() != 1 || fired.replace(true) {
                return;
            }
            let harness = hook_slot.borrow().clone().expect("harness");
            tokio::task::spawn_local(async move {
                std::thread::sleep(Duration::from_millis(150));
                harness.controller.pause();
            });
        });
        let harness = Rc::new(Harness::new(
            AnswerProvider::new(None),
            Options {
                supervisor_runtime: Some(supervisor.handle().clone()),
                on_session_change: Some(on_session_change),
                ..Options::default()
            },
        ));
        *slot.borrow_mut() = Some(harness.clone());
        harness.controller.start_routine(routine(12), HashMap::new());

        let paused =
            wait_until(Duration::from_secs(5), || lifecycle(&harness) == Some(ExecutionLifecycle::Paused)).await;
        assert!(paused, "{:?}", harness.state());
        tokio::time::sleep(Duration::from_millis(200)).await;
        harness.controller.resume();
        settle(&harness).await;

        let history = harness.history();
        let reported = history.first().map(|entry| entry.steps.len()).unwrap_or(0);
        assert_eq!(reported, executed(&harness), "an action that ran is missing from the report: {history:?}");
    });
}

struct ObserveThenWaitProvider {
    calls: std::sync::atomic::AtomicUsize,
    gate: Arc<Gate>,
}

#[async_trait::async_trait]
impl perry_brain::model_types::ModelProvider for ObserveThenWaitProvider {
    fn id(&self) -> perry_brain::model_types::ProviderId {
        perry_brain::model_types::ProviderId::new("fixture.observe")
    }
    fn display_name(&self) -> String {
        "Fixture".into()
    }
    fn capabilities(&self) -> perry_brain::model_types::ModelCapabilities {
        perry_brain::model_types::ModelCapabilities::STREAMING | perry_brain::model_types::ModelCapabilities::TOOLS
    }
    fn stream(&self, _request: perry_brain::model_types::ModelRequest) -> perry_brain::model_types::EventStream {
        use perry_brain::model_types::{ModelEvent, ModelStopReason, ToolCall};
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        let gate = self.gate.clone();
        tokio::spawn(async move {
            if call == 0 {
                let observe = ToolCall::new(
                    "observe-1",
                    "screen.observe",
                    perry_brain::json_value::JsonValue::object(Vec::<(&str, perry_brain::json_value::JsonValue)>::new()),
                );
                let _ = sender.unbounded_send(Ok(ModelEvent::ToolCall(observe)));
                let _ = sender.unbounded_send(Ok(ModelEvent::Done(ModelStopReason::ToolUse)));
                return;
            }
            gate.pause().await;
            let _ = sender.unbounded_send(Ok(ModelEvent::Done(ModelStopReason::EndTurn)));
        });
        Box::pin(receiver)
    }
    async fn warm(&self) {}
}

#[test]
fn test_stopped_run_that_only_looked_does_not_say_something_changed() {
    main_actor(async {
        let gate = Arc::new(Gate::default());
        let provider = Arc::new(ObserveThenWaitProvider { calls: Default::default(), gate: gate.clone() });
        let harness = Harness::new(
            provider.clone(),
            Options { tools: vec![foreground_support::LookingTool::named("screen.observe")], ..Options::default() },
        );
        harness.controller.start("look at the window", None, None);
        let looked = wait_until(Duration::from_secs(10), || {
            provider.calls.load(std::sync::atomic::Ordering::SeqCst) >= 2 && harness.status() == "Looked."
        })
        .await;
        assert!(looked, "{:?} {}", harness.state(), harness.status());

        harness.controller.cancel();
        gate.release();
        settle(&harness).await;

        let history = harness.history();
        let summary = history.first().map(|entry| entry.summary.clone()).unwrap_or_default();
        assert!(!summary.contains("Check what changed"), "{summary}");
        assert!(summary.contains("I didn’t change anything"), "{summary}");
        assert_eq!(history.first().map(|entry| entry.outcome), Some(TranscriptOutcome::Stopped));
    });
}

#[test]
fn test_pause_as_the_agent_run_appears_creates_the_loop_paused() {
    main_actor(async {
        let gate = Arc::new(Gate::default());
        let provider = Arc::new(ObserveThenWaitProvider { calls: Default::default(), gate: gate.clone() });
        let slot: Rc<RefCell<Option<Rc<Harness>>>> = Rc::new(RefCell::new(None));
        let fired = Rc::new(Cell::new(false));
        let hook_slot = slot.clone();
        let on_status: Rc<dyn Fn(&str)> = Rc::new(move |status: &str| {
            if status != "Working…" || fired.replace(true) {
                return;
            }
            let harness = hook_slot.borrow().clone().expect("harness");
            harness.controller.pause();
        });
        let harness = Rc::new(Harness::new(
            provider.clone(),
            Options {
                on_status: Some(on_status),
                tools: vec![foreground_support::LookingTool::named("screen.observe")],
                ..Options::default()
            },
        ));
        *slot.borrow_mut() = Some(harness.clone());
        harness.controller.start("look at the window", None, None);

        let paused =
            wait_until(Duration::from_secs(5), || lifecycle(&harness) == Some(ExecutionLifecycle::Paused)).await;
        assert!(paused, "{:?}", harness.state());
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(
            provider.calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "the loop created paused asked the model before Resume"
        );

        harness.controller.resume();
        let resumed =
            wait_until(Duration::from_secs(5), || provider.calls.load(std::sync::atomic::Ordering::SeqCst) >= 2).await;
        assert!(resumed, "{:?}", harness.state());
        gate.release();
        settle(&harness).await;
        drop(slot.borrow_mut().take());
    });
}
