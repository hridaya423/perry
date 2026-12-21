mod foreground_support;

use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use foreground_support::{
    ApprovingConfirmer, Gate, Harness, Options, VerifiedVerifier, main_actor, routine_window, wait_until,
};
use futures::FutureExt;
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelEvent, ModelProvider, ModelRequest, ModelStopReason, ProviderId, ToolCall,
    ToolSpec,
};
use perry_brain::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};
use perry_core::TrustTier;
use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_core::transcript_store::TranscriptOutcome;
use perry_drivers::testing::FakeScreenWorker;
use perry_engine::tasks::typed_router::TypedActionRouter;
use perry_runtimes::do_supervisor::{Control, DoOutcome, DoSupervisor};
use perry_runtimes::execution_plan::{
    ComputerCommand, ExecutableAction, ExecutionPlan, KeyModifier, Operation, Postcondition, WindowIdentity,
};
use perry_runtimes::runtime_types::{ScreenContext, TypedDoEvent};

fn plan(steps: usize) -> ExecutionPlan {
    let target = routine_window().target;
    let window =
        WindowIdentity::new(target.bundle_id, target.process_id, target.window_id as u32, target.connection_generation);
    let actions: Vec<_> = (0..steps)
        .map(|index| {
            ExecutableAction::new(
                format!("step-{index}"),
                format!("press return {index}"),
                ApprovalScope::Plan,
                Operation::Computer {
                    window: window.clone(),
                    command: ComputerCommand::PressKey {
                        key: "return".into(),
                        modifiers: Vec::<KeyModifier>::new(),
                        target: None,
                    },
                },
                Postcondition::ElementValue(String::new()),
            )
            .unwrap()
        })
        .collect();
    let scopes: Vec<_> = actions.iter().flat_map(|action| action.operation.required_scopes()).collect();
    ExecutionPlan::new(TaskId::new("phantom"), "press return", actions, scopes).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_stop_after_an_action_is_announced_never_leaves_it_unrun() {
    let worker = Arc::new(FakeScreenWorker::default());
    worker.windows.lock().unwrap().push(routine_window());
    let slot: Arc<OnceLock<Weak<DoSupervisor>>> = Arc::new(OnceLock::new());
    let started = Arc::new(Mutex::new(0usize));
    let on_started = (slot.clone(), started.clone());
    let supervisor = Arc::new(
        DoSupervisor::new(Arc::new(ApprovingConfirmer))
            .with_typed_verifier(Arc::new(VerifiedVerifier))
            .with_typed_event_handler(Arc::new(move |event| {
                if matches!(event, TypedDoEvent::ActionStarted { .. }) {
                    *on_started.1.lock().unwrap() += 1;
                    if let Some(supervisor) = on_started.0.get().and_then(Weak::upgrade) {
                        supervisor.control(Control::Cancel);
                    }
                }
                async {}.boxed()
            })),
    );
    let _ = slot.set(Arc::downgrade(&supervisor));
    let router = TypedActionRouter { worker: Some(worker.clone()), ..TypedActionRouter::default() };

    let outcome = supervisor.run(&plan(2), &ScreenContext::empty(), None, &router).await;

    let announced = *started.lock().unwrap();
    let ran = worker.executed.lock().unwrap().len();
    assert_eq!(announced, 1, "only the first action may be announced");
    assert_eq!(ran, announced, "an action was announced as started but never ran");
    assert_eq!(outcome, DoOutcome::blocked("user cancelled the task"));
}

struct TrashThenWaitProvider {
    calls: std::sync::atomic::AtomicUsize,
    gate: Arc<Gate>,
}

#[async_trait::async_trait]
impl ModelProvider for TrashThenWaitProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("fixture.trash")
    }
    fn display_name(&self) -> String {
        "Fixture".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::STREAMING | ModelCapabilities::TOOLS
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        let gate = self.gate.clone();
        tokio::spawn(async move {
            if call == 0 {
                let trash = ToolCall::new("trash-1", "files.trash", JsonValue::object(Vec::<(&str, JsonValue)>::new()));
                let _ = sender.unbounded_send(Ok(ModelEvent::ToolCall(trash)));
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

struct TrashTool {
    spec: ToolSpec,
    ran: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl ToolExecutor for TrashTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        self.ran.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(ToolResult::text(call.id, "Trashed.", false))
    }
}

#[test]
fn test_a_stopped_run_whose_tool_was_refused_at_its_card_reports_no_step() {
    main_actor(async {
        let gate = Arc::new(Gate::default());
        let provider = Arc::new(TrashThenWaitProvider { calls: Default::default(), gate: gate.clone() });
        let tool = Arc::new(TrashTool {
            spec: ToolSpec::new("files.trash", "Moves a file to the trash.", JsonValue::empty_object())
                .tier(TrustTier::Orange),
            ran: Default::default(),
        });
        let harness = Harness::new(
            provider.clone(),
            Options { tools: vec![tool.clone() as Arc<dyn ToolExecutor>], ..Options::default() },
        );
        harness.controller.start("trash the draft", None, None);
        let asked_again =
            wait_until(Duration::from_secs(10), || provider.calls.load(std::sync::atomic::Ordering::SeqCst) >= 2).await;
        assert!(asked_again, "{:?} {}", harness.state(), harness.status());

        harness.controller.cancel();
        gate.release();
        let settled = wait_until(Duration::from_secs(10), || !harness.history().is_empty()).await;
        assert!(settled, "{:?}", harness.state());

        let entry = harness.history().first().cloned().unwrap();
        assert_eq!(tool.ran.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(entry.steps.is_empty(), "{:?}", entry.steps);
        assert!(entry.summary.contains("I didn’t change anything"), "{}", entry.summary);
        assert!(!entry.summary.contains("Check what changed"), "{}", entry.summary);
        assert_eq!(entry.outcome, TranscriptOutcome::Stopped);
    });
}
