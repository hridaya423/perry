mod foreground_support;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use foreground_support::{ApprovingConfirmer, VerifiedVerifier, routine_window};
use futures::FutureExt;
use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_drivers::ScreenWorker;
use perry_drivers::cua::client::CuaDriverClient;
use perry_drivers::models::computer_action::{ComputerCoordinates, ComputerTarget, Operation as DriverOperation};
use perry_drivers::models::screen::{BackgroundTaskResource, ScreenWorkerError, ScreenWorkerScope};
use perry_drivers::testing::FakeScreenWorker;
use perry_drivers::worker::ScreenWorkerService;
use perry_engine::agent::worker_lease::ScreenWorkers;
use perry_engine::integrations::catalog::RemoteIntegrationPermissionStore;
use perry_engine::integrations::client::RemoteIntegrationClient;
use perry_engine::integrations::writes::RemoteIntegrationActionRuntime;
use perry_engine::tasks::typed_router::TypedActionRouter;
use perry_engine::tasks::verifier::CompositeActionVerifier;
use perry_guide::routine_replay::RoutineStepBinding;
use perry_platform::defaults::MemoryDefaults;
use perry_runtimes::CancellationToken;
use perry_runtimes::agent_runtime::{ActionExecutionEvidence, ActionExecutionResult};
use perry_runtimes::do_supervisor::{DoOutcome, DoSupervisor};
use perry_runtimes::execution_approval_grant::{ApprovedExecutableAction, GrantScope};
use perry_runtimes::execution_approval_registry::ExecutionApprovalRegistry;
use perry_runtimes::execution_plan::{
    ComputerCommand, Direction, ExecutableAction, ExecutionPlan, FileTransform, IntegrationCommand, KeyModifier,
    Operation, Postcondition, ScrollUnit, Selector, WindowIdentity,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::runtime_types::{ScreenContext, TypedActionVerifier, VerificationStatus};
use sha2::{Digest, Sha256};

fn window() -> WindowIdentity {
    let target = routine_window().target;
    WindowIdentity::new(target.bundle_id, target.process_id, target.window_id as u32, target.connection_generation)
}

fn computer(id: &str, summary: &str, command: ComputerCommand, postcondition: Postcondition) -> ExecutableAction {
    ExecutableAction::new(
        id,
        summary,
        ApprovalScope::Action,
        Operation::Computer { window: window(), command },
        postcondition,
    )
    .unwrap()
}

fn plan(task: &str, goal: &str, actions: Vec<ExecutableAction>) -> ExecutionPlan {
    let scopes: Vec<_> = actions.iter().flat_map(|action| action.operation.required_scopes()).collect();
    ExecutionPlan::new(TaskId::new(task), goal, actions, scopes).unwrap()
}

fn supervisor(verifier: Arc<dyn TypedActionVerifier>) -> DoSupervisor {
    DoSupervisor::new(Arc::new(ApprovingConfirmer)).with_typed_verifier(verifier)
}

fn worker() -> Arc<FakeScreenWorker> {
    let worker = FakeScreenWorker::default();
    worker.windows.lock().unwrap().push(routine_window());
    Arc::new(worker)
}

fn executed(worker: &FakeScreenWorker) -> Vec<DriverOperation> {
    worker.executed.lock().unwrap().iter().map(|action| action.operation.clone()).collect()
}

#[derive(Default)]
struct EvidenceRecordingVerifier {
    recorded: Mutex<Vec<Option<ActionExecutionEvidence>>>,
}

impl TypedActionVerifier for EvidenceRecordingVerifier {
    fn verify<'a>(
        &'a self,
        _approved_action: &'a ApprovedExecutableAction,
        result: &'a ActionExecutionResult,
        _context: &'a ScreenContext,
        _cancel: CancellationToken,
    ) -> perry_runtimes::BoxFuture<'a, VerificationStatus> {
        self.recorded.lock().unwrap().push(result.evidence.clone());
        Box::pin(async { VerificationStatus::verified("fixture") })
    }
}

#[tokio::test]
async fn test_typed_computer_execution_reaches_the_driver() {
    let worker = worker();
    let plan = plan(
        "typed-computer",
        "exercise keyboard, scroll, and drag",
        vec![
            computer(
                "press-key",
                "press shift-command-return",
                ComputerCommand::PressKey {
                    key: "return".into(),
                    modifiers: vec![KeyModifier::Shift, KeyModifier::Command],
                    target: None,
                },
                Postcondition::ElementValue(String::new()),
            ),
            computer(
                "scroll-down",
                "scroll down",
                ComputerCommand::Scroll { direction: Direction::Down, amount: 1, unit: ScrollUnit::Line, target: None },
                Postcondition::ElementValue(String::new()),
            ),
            computer(
                "drag-window",
                "drag across the window",
                ComputerCommand::Drag {
                    from: Selector::WindowPixels { x: 2.0, y: 4.0 },
                    to: Selector::WindowPixels { x: 30.0, y: 40.0 },
                    duration_milliseconds: 250,
                    steps: 12,
                },
                Postcondition::ElementValue(String::new()),
            ),
        ],
    );
    let router = TypedActionRouter { worker: Some(worker.clone()), ..TypedActionRouter::default() };

    let outcome = supervisor(Arc::new(VerifiedVerifier)).run(&plan, &ScreenContext::empty(), None, &router).await;

    assert_eq!(outcome, DoOutcome::Completed { steps_run: 3 });
    let operations = executed(&worker);
    assert_eq!(operations.len(), 3);
    let DriverOperation::PressKey { key, modifiers, target: None } = &operations[0] else {
        panic!("{:?}", operations[0])
    };
    assert_eq!(key, "return");
    assert_eq!(modifiers.as_deref(), Some(&["shift".to_owned(), "cmd".to_owned()][..]));
    assert!(matches!(&operations[1], DriverOperation::Scroll { amount: 1, target: None, .. }), "{:?}", operations[1]);
    assert_eq!(
        operations[2],
        DriverOperation::Drag {
            from: ComputerCoordinates { x: 2.0, y: 4.0 },
            to: ComputerCoordinates { x: 30.0, y: 40.0 },
            duration_milliseconds: Some(250),
            steps: Some(12),
        }
    );
}

#[tokio::test]
async fn test_typed_router_dispatches_the_command_bound_just_before_the_step() {
    let worker = worker();
    let evidence = Arc::new(EvidenceRecordingVerifier::default());
    let plan = plan(
        "bound-click",
        "click where the control is now",
        vec![computer(
            "routine-step-0",
            "click the control",
            ComputerCommand::Click(Selector::WindowPixels { x: 1.0, y: 2.0 }),
            Postcondition::ElementValue(String::new()),
        )],
    );
    let router = TypedActionRouter {
        worker: Some(worker.clone()),
        bind_computer_command: Some(Arc::new(|_| {
            async {
                Ok(Some(RoutineStepBinding {
                    command: ComputerCommand::Click(Selector::WindowPixels { x: 40.0, y: 60.0 }),
                    baseline_sha256: Some("baseline-before-step".into()),
                }))
            }
            .boxed()
        })),
        ..TypedActionRouter::default()
    };

    let outcome = supervisor(evidence.clone()).run(&plan, &ScreenContext::empty(), None, &router).await;

    assert!(matches!(outcome, DoOutcome::Completed { .. }), "bound click did not complete: {outcome:?}");
    assert_eq!(
        executed(&worker),
        vec![DriverOperation::Click(ComputerTarget::Point(ComputerCoordinates { x: 40.0, y: 60.0 }))]
    );
    assert_eq!(
        *evidence.recorded.lock().unwrap(),
        vec![Some(ActionExecutionEvidence::WindowBaseline("baseline-before-step".into()))]
    );
}

#[tokio::test]
async fn test_visual_change_is_measured_against_the_screen_before_that_step() {
    let worker = worker();
    let capture = worker.capture(None, true).await.unwrap();
    let screen_now = hex(&Sha256::digest(&capture.screenshot_data));
    let stale_baseline = "0".repeat(64);
    let action = computer(
        "routine-step-1",
        "click the control",
        ComputerCommand::Click(Selector::WindowPixels { x: 1.0, y: 2.0 }),
        Postcondition::VisualChange { baseline_sha256: stale_baseline.clone() },
    );
    let plan = plan("per-step-baseline", "judge each click against its own before-screen", vec![action.clone()]);
    let grant = ExecutionApprovalRegistry::new().issue(&plan, GrantScope::Action(action.id.clone())).unwrap();
    let approved = ApprovedExecutableAction::new(&plan, &action.id, grant).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let verifier = CompositeActionVerifier::new(directory.path(), Some(worker.clone()));

    let unchanged = verifier
        .verify(
            &approved,
            &ActionExecutionResult::with_evidence(
                &action,
                Some(ActionExecutionEvidence::WindowBaseline(screen_now)),
                false,
            ),
            &ScreenContext::empty(),
            CancellationToken::new(),
        )
        .await;
    let changed = verifier
        .verify(
            &approved,
            &ActionExecutionResult::with_evidence(
                &action,
                Some(ActionExecutionEvidence::WindowBaseline(stale_baseline)),
                false,
            ),
            &ScreenContext::empty(),
            CancellationToken::new(),
        )
        .await;

    assert!(
        matches!(unchanged, VerificationStatus::Unverified { .. }),
        "a step that left the screen as it found it was verified: {unchanged:?}"
    );
    assert!(
        matches!(changed, VerificationStatus::Verified { .. }),
        "a step that changed the screen was not verified: {changed:?}"
    );
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[tokio::test]
async fn test_transform_action_without_bound_workspace_fails_closed() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path().join("unbound-workspace");
    let action = ExecutableAction::new(
        "unbound-create",
        "create an unbound file",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: FileUrl::from_native(&workspace, true),
            command: FileTransform::CreateUtf8File { path: "must-not-be-created.txt".into(), contents: "x".into() },
        },
        Postcondition::FileContents("x".into()),
    )
    .unwrap();
    let plan = plan("unbound-transform", "create a file without a bound workspace", vec![action]);
    let worker = worker();
    let router = TypedActionRouter { worker: None, ..TypedActionRouter::default() };

    let outcome = supervisor(Arc::new(VerifiedVerifier)).run(&plan, &ScreenContext::empty(), None, &router).await;

    let DoOutcome::Failed { reason, .. } = outcome else {
        panic!("a transform without a bound workspace completed: {outcome:?}")
    };
    assert_eq!(reason, "execution error: typed transform is not bound to this executor's workspace");
    assert!(!workspace.join("must-not-be-created.txt").exists());
    assert!(executed(&worker).is_empty());
}

#[tokio::test]
async fn test_unknown_integration_id_fails_before_provider_call() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let permissions = RemoteIntegrationPermissionStore::new(Arc::new(MemoryDefaults::default()));
    let client = RemoteIntegrationClient::new(
        perry_core::keychain_store::KeychainStore::new(
            "perry.tests.unknown-integration",
            Arc::new(perry_platform::testing::MemorySecretStore::default()),
        ),
        Some(Arc::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            async { Err(perry_brain::error::BrainError::Cancelled) }.boxed()
        })),
        permissions.clone(),
    );
    let remote = RemoteIntegrationActionRuntime::new(Arc::new(client), permissions);
    let action = ExecutableAction::new(
        "unknown-integration",
        "write to an unknown integration",
        ApprovalScope::Action,
        Operation::Integration {
            account_id: "not-in-catalog".into(),
            command: IntegrationCommand::SlackSendMessage { channel_id: "C1".into(), text: "hello".into() },
        },
        Postcondition::IntegrationResource { identifier: "C1".into(), expected_text: "hello".into() },
    )
    .unwrap();
    let plan = plan("unknown-integration", "write to an unknown integration", vec![action]);
    let router = TypedActionRouter { remote_integrations: Some(remote), ..TypedActionRouter::default() };

    let outcome = supervisor(Arc::new(VerifiedVerifier)).run(&plan, &ScreenContext::empty(), None, &router).await;

    let DoOutcome::Failed { reason, .. } = outcome else {
        panic!("an unknown integration action completed: {outcome:?}")
    };
    assert!(reason.contains("not available"), "unexpected failure reason: {reason}");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn test_supported_integration_conflict_fails_before_provider_call() {
    let service = ScreenWorkerService::new(Arc::new(|options| CuaDriverClient::new(None, options)));
    let slack = BTreeSet::from([BackgroundTaskResource::Integration("slack".into())]);
    let holder = service.acquire(ScreenWorkerScope::Background, slack.clone()).await.unwrap();

    let conflict = service.acquire(ScreenWorkerScope::Background, slack.clone()).await.map(|_| ());
    assert_eq!(conflict, Err(ScreenWorkerError::ResourceBusy));

    service.release(holder).await;
    let reacquired = service.acquire(ScreenWorkerScope::Background, slack).await.unwrap();
    service.release(reacquired).await;
    service.shutdown().await.unwrap();
}
