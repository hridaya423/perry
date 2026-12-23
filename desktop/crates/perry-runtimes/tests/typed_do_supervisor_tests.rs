use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use perry_core::action_policy::{ApprovalScope, IdempotencyPolicy};
use perry_core::activity_log::ActivityLog;
use perry_core::task_id::TaskId;
use perry_runtimes::agent_runtime::{ActionExecutionResult, ExecutableActionExecutor};
use perry_runtimes::do_supervisor::{ConfirmationRequest, Confirmer, DoOutcome, DoSupervisor, EventHandler};
use perry_runtimes::execution_approval_grant::{ApprovedExecutableAction, GrantScope};
use perry_runtimes::execution_plan::{
    ExecutableAction, ExecutionPlan, ExecutionScope, FileTransform, Operation, Postcondition,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::runtime_types::{DoEvent, ScreenContext, TypedActionVerifier, TypedDoEvent, VerificationStatus};
use perry_runtimes::{BoxFuture, CancellationToken, RuntimeError};
use tokio::sync::Notify;

struct StubTypedConfirmer;

impl Confirmer for StubTypedConfirmer {
    fn request_confirmation<'a>(
        &'a self,
        _request: &'a ConfirmationRequest,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async { true })
    }
}

struct DenyingConfirmer;

impl Confirmer for DenyingConfirmer {
    fn request_confirmation<'a>(
        &'a self,
        _request: &'a ConfirmationRequest,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }
}

#[derive(Default)]
struct RecordingConfirmer {
    requests: Mutex<Vec<ConfirmationRequest>>,
}

impl Confirmer for RecordingConfirmer {
    fn request_confirmation<'a>(
        &'a self,
        request: &'a ConfirmationRequest,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            self.requests.lock().unwrap().push(request.clone());
            true
        })
    }
}

#[derive(Default)]
struct RecordingTypedActionExecutor {
    received: Mutex<Option<ApprovedExecutableAction>>,
}

impl ExecutableActionExecutor for RecordingTypedActionExecutor {
    fn execute<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ActionExecutionResult, RuntimeError>> {
        Box::pin(async move {
            *self.received.lock().unwrap() = Some(approved_action.clone());
            Ok(ActionExecutionResult::new(&approved_action.action))
        })
    }
}

#[derive(Default)]
struct RecordingTypedActionVerifier {
    received_action: Mutex<Option<ExecutableAction>>,
    received_result: Mutex<Option<ActionExecutionResult>>,
}

impl TypedActionVerifier for RecordingTypedActionVerifier {
    fn verify<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        result: &'a ActionExecutionResult,
        _context: &'a ScreenContext,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, VerificationStatus> {
        Box::pin(async move {
            *self.received_action.lock().unwrap() = Some(approved_action.action.clone());
            *self.received_result.lock().unwrap() = Some(result.clone());
            VerificationStatus::verified("typed postcondition verified")
        })
    }
}

struct FailingTypedActionVerifier;

impl TypedActionVerifier for FailingTypedActionVerifier {
    fn verify<'a>(
        &'a self,
        _approved_action: &'a ApprovedExecutableAction,
        _result: &'a ActionExecutionResult,
        _context: &'a ScreenContext,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, VerificationStatus> {
        Box::pin(async { VerificationStatus::unverified("typed postcondition did not match") })
    }
}

#[derive(Default)]
struct SuspendedTypedActionVerifier {
    started: AtomicBool,
    cancellation_observed: AtomicBool,
}

impl TypedActionVerifier for SuspendedTypedActionVerifier {
    fn verify<'a>(
        &'a self,
        _approved_action: &'a ApprovedExecutableAction,
        _result: &'a ActionExecutionResult,
        _context: &'a ScreenContext,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, VerificationStatus> {
        Box::pin(async move {
            self.started.store(true, Ordering::SeqCst);
            cancel.cancelled().await;
            self.cancellation_observed.store(true, Ordering::SeqCst);
            VerificationStatus::unverified("verification cancelled")
        })
    }
}

#[derive(Default)]
struct CancellableTypedActionExecutor {
    started: Notify,
    cancellation_observed: AtomicBool,
}

impl CancellableTypedActionExecutor {
    async fn wait_until_started(&self) {
        self.started.notified().await;
    }
}

impl ExecutableActionExecutor for CancellableTypedActionExecutor {
    fn execute<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ActionExecutionResult, RuntimeError>> {
        Box::pin(async move {
            self.started.notify_one();
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(5)) => Ok(ActionExecutionResult::new(&approved_action.action)),
                () = cancel.cancelled() => {
                    self.cancellation_observed.store(true, Ordering::SeqCst);
                    Err(RuntimeError::Cancelled)
                }
            }
        })
    }
}

fn make_action(timeout: f64) -> ExecutableAction {
    ExecutableAction::new(
        "write-report",
        "Write report",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: FileUrl::from_path("/tmp/perry-typed-supervisor", false),
            command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: "hello".into() },
        },
        Postcondition::FileContents("hello".into()),
    )
    .unwrap()
    .with_timeout(timeout)
    .unwrap()
}

fn make_plan(action: ExecutableAction) -> ExecutionPlan {
    ExecutionPlan::new(
        TaskId::new("typed-supervisor-task"),
        "Write report",
        vec![action],
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap()
}

async fn run(supervisor: &DoSupervisor, plan: &ExecutionPlan, executor: &dyn ExecutableActionExecutor) -> DoOutcome {
    supervisor.run(plan, &ScreenContext::empty(), None, executor).await
}

fn spawn_run(
    supervisor: Arc<DoSupervisor>,
    plan: ExecutionPlan,
    executor: Arc<dyn ExecutableActionExecutor>,
) -> tokio::task::JoinHandle<DoOutcome> {
    tokio::spawn(async move { run(&supervisor, &plan, executor.as_ref()).await })
}

fn activity_log() -> Arc<Mutex<ActivityLog>> {
    Arc::new(Mutex::new(ActivityLog::new(None)))
}

#[tokio::test]
async fn test_typed_run_delivers_exact_operation_and_verifies_typed_result() {
    let action = make_action(30.0);
    let plan = make_plan(action.clone());
    let executor = RecordingTypedActionExecutor::default();
    let verifier = Arc::new(RecordingTypedActionVerifier::default());
    let events = Arc::new(Mutex::new(Vec::<TypedDoEvent>::new()));
    let recorder = events.clone();
    let on_typed_event: EventHandler<TypedDoEvent> = Arc::new(move |event| {
        recorder.lock().unwrap().push(event);
        Box::pin(async {})
    });
    let supervisor = DoSupervisor::new(Arc::new(StubTypedConfirmer))
        .with_activity_log(activity_log())
        .with_typed_verifier(verifier.clone())
        .with_typed_event_handler(on_typed_event);

    let outcome = run(&supervisor, &plan, &executor).await;
    let received_action = executor.received.lock().unwrap().clone();
    let received_verifier_action = verifier.received_action.lock().unwrap().clone();
    let received_result = verifier.received_result.lock().unwrap().clone();
    let received_events = events.lock().unwrap().clone();

    assert_eq!(outcome, DoOutcome::Completed { steps_run: 1 });
    assert_eq!(received_action.as_ref().map(|approved| &approved.action.id), Some(&action.id));
    assert_eq!(received_action.as_ref().map(|approved| &approved.action.operation), Some(&action.operation));
    assert_eq!(
        received_action.as_ref().map(|approved| &approved.grant.scope),
        Some(&GrantScope::Action(action.id.clone()))
    );
    assert_eq!(
        received_action.as_ref().map(|approved| approved.grant.plan_digest.clone()),
        Some(plan.approval_digest())
    );
    assert_eq!(received_verifier_action.as_ref().map(|received| &received.id), Some(&action.id));
    assert_eq!(received_verifier_action.as_ref().map(|received| &received.operation), Some(&action.operation));
    assert_eq!(received_result, Some(ActionExecutionResult::new(&action)));
    assert_eq!(received_events.len(), 2);
    if let TypedDoEvent::ActionStarted { index, action: event_action, .. } = &received_events[0] {
        assert_eq!(*index, 0);
        assert_eq!(event_action.id, action.id);
        assert_eq!(event_action.operation, action.operation);
    } else {
        panic!("expected typed action progress event");
    }
    if let TypedDoEvent::Verification { action: event_action, status: VerificationStatus::Verified { evidence } } =
        &received_events[1]
    {
        assert_eq!(event_action.id, action.id);
        assert_eq!(event_action.operation, action.operation);
        assert_eq!(evidence, "typed postcondition verified");
    } else {
        panic!("expected typed verification event");
    }
}

#[tokio::test]
async fn test_typed_run_rejects_no_op_verification_for_action_postcondition() {
    let executor = RecordingTypedActionExecutor::default();
    let supervisor = DoSupervisor::new(Arc::new(StubTypedConfirmer));

    let outcome = run(&supervisor, &make_plan(make_action(30.0)), &executor).await;

    let DoOutcome::Failed { reason, .. } = outcome else {
        panic!("expected no-op verification failure, got {outcome:?}");
    };
    assert!(reason.contains("verification"), "{reason}");
}

#[tokio::test]
async fn test_typed_run_rejects_failed_verification() {
    let executor = RecordingTypedActionExecutor::default();
    let supervisor =
        DoSupervisor::new(Arc::new(StubTypedConfirmer)).with_typed_verifier(Arc::new(FailingTypedActionVerifier));

    let outcome = run(&supervisor, &make_plan(make_action(30.0)), &executor).await;

    let DoOutcome::Failed { reason, .. } = outcome else {
        panic!("expected verifier failure, got {outcome:?}");
    };
    assert!(reason.contains("verification failed"), "{reason}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_typed_run_cancellation_reaches_executor() {
    let executor = Arc::new(CancellableTypedActionExecutor::default());
    let supervisor = Arc::new(DoSupervisor::new(Arc::new(StubTypedConfirmer)));
    let task = spawn_run(supervisor.clone(), make_plan(make_action(30.0)), executor.clone());

    executor.wait_until_started().await;

    supervisor.cancel().await;
    let outcome = task.await.unwrap();
    assert_eq!(outcome, DoOutcome::Blocked { reason: "user cancelled the task".into() });
    assert!(executor.cancellation_observed.load(Ordering::SeqCst));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_typed_run_timeout_cancels_executor_and_fails_closed() {
    let executor = Arc::new(CancellableTypedActionExecutor::default());
    let supervisor = Arc::new(DoSupervisor::new(Arc::new(StubTypedConfirmer)));

    let task = spawn_run(supervisor, make_plan(make_action(0.03)), executor.clone());
    executor.wait_until_started().await;
    let outcome = task.await.unwrap();

    let DoOutcome::Failed { reason, .. } = outcome else {
        panic!("expected typed timeout failure, got {outcome:?}");
    };
    assert!(reason.contains("exceeded"), "{reason}");
    assert!(executor.cancellation_observed.load(Ordering::SeqCst));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_typed_run_cancellation_during_verification_returns_promptly_without_recording() {
    let executor: Arc<dyn ExecutableActionExecutor> = Arc::new(RecordingTypedActionExecutor::default());
    let verifier = Arc::new(SuspendedTypedActionVerifier::default());
    let log = activity_log();
    let supervisor = Arc::new(
        DoSupervisor::new(Arc::new(StubTypedConfirmer))
            .with_activity_log(log.clone())
            .with_typed_verifier(verifier.clone()),
    );
    let task = spawn_run(supervisor.clone(), make_plan(make_action(30.0)), executor);

    for _ in 0..20 {
        if verifier.started.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(verifier.started.load(Ordering::SeqCst));

    let started = Instant::now();
    supervisor.cancel().await;
    let outcome = task.await.unwrap();
    let elapsed = started.elapsed();
    let entries = log.lock().unwrap().snapshot();

    assert_eq!(outcome, DoOutcome::Blocked { reason: "user cancelled the task".into() });
    assert!(verifier.cancellation_observed.load(Ordering::SeqCst));
    assert!(elapsed < Duration::from_millis(500));
    assert!(entries.is_empty());
}

#[tokio::test]
async fn test_run_asks_nothing_for_local_actions() {
    let rename = ExecutableAction::new(
        "rename-report",
        "Rename report",
        ApprovalScope::Action,
        Operation::Transform {
            workspace: FileUrl::from_path("/tmp/perry-typed-supervisor", false),
            command: FileTransform::Rename { path: "report.txt".into(), destination: "done.txt".into() },
        },
        Postcondition::RenamedItem { device: 1, inode: 2 },
    )
    .unwrap();
    let plan = ExecutionPlan::new(
        TaskId::new("user-requested-task"),
        "Write report",
        vec![make_action(30.0), rename],
        [ExecutionScope::WorkspaceWrite],
    )
    .unwrap();
    let confirmer = Arc::new(RecordingConfirmer::default());
    let executor = RecordingTypedActionExecutor::default();
    let supervisor = DoSupervisor::new(confirmer.clone())
        .with_activity_log(activity_log())
        .with_typed_verifier(Arc::new(RecordingTypedActionVerifier::default()));

    let outcome = run(&supervisor, &plan, &executor).await;
    let requests = confirmer.requests.lock().unwrap().len();

    assert_eq!(outcome, DoOutcome::Completed { steps_run: 2 });
    assert_eq!(requests, 0);
}

#[tokio::test]
async fn test_denied_question_blocks_without_dispatching() {
    let ask = ExecutableAction::new(
        "ask",
        "Ask which folder",
        ApprovalScope::Action,
        Operation::AskUser { prompt: "Which folder?".into(), choices: vec!["A".into(), "B".into()] },
        Postcondition::Answered,
    )
    .unwrap();
    let executor = RecordingTypedActionExecutor::default();
    let supervisor = DoSupervisor::new(Arc::new(DenyingConfirmer));

    let plan = ExecutionPlan::new(TaskId::new("ask-task"), "Ask", vec![ask], []).unwrap();

    let outcome = run(&supervisor, &plan, &executor).await;
    let received = executor.received.lock().unwrap().clone();

    assert_eq!(outcome, DoOutcome::Blocked { reason: "user denied Ask which folder".into() });
    assert!(received.is_none());
}

#[derive(Default)]
struct CountingTypedActionExecutor {
    calls: AtomicUsize,
}

impl ExecutableActionExecutor for CountingTypedActionExecutor {
    fn execute<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ActionExecutionResult, RuntimeError>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(ActionExecutionResult::new(&approved_action.action))
        })
    }
}

fn verifying_supervisor() -> DoSupervisor {
    DoSupervisor::new(Arc::new(StubTypedConfirmer))
        .with_activity_log(activity_log())
        .with_typed_verifier(Arc::new(RecordingTypedActionVerifier::default()))
}

fn failure_reason(outcome: DoOutcome) -> String {
    match outcome {
        DoOutcome::Failed { reason, .. } => reason,
        other => panic!("expected a failed run, got {other:?}"),
    }
}

#[tokio::test]
async fn test_repeated_non_idempotent_action_is_refused_without_a_second_execution() {
    let action = make_action(30.0);
    assert_eq!(action.idempotency, IdempotencyPolicy::NonIdempotent);
    let plan = make_plan(action);
    let executor = CountingTypedActionExecutor::default();
    let supervisor = verifying_supervisor();

    assert_eq!(run(&supervisor, &plan, &executor).await, DoOutcome::Completed { steps_run: 1 });
    let reason = failure_reason(run(&supervisor, &plan, &executor).await);

    assert_eq!(reason, "action write-report cannot be executed again under nonIdempotent");
    assert_eq!(executor.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_reused_idempotency_key_for_another_action_is_refused_without_execution() {
    let keyed = |id: &str, summary: &str| {
        ExecutableAction::new(
            id,
            summary,
            ApprovalScope::Action,
            Operation::Transform {
                workspace: FileUrl::from_path("/tmp/perry-typed-supervisor", false),
                command: FileTransform::CreateUtf8File { path: format!("{id}.txt"), contents: "hello".into() },
            },
            Postcondition::FileContents("hello".into()),
        )
        .unwrap()
        .with_idempotency(IdempotencyPolicy::Keyed("report-key".into()))
        .unwrap()
    };
    let first = make_plan(keyed("write-report", "Write report"));
    let executor = CountingTypedActionExecutor::default();
    let supervisor = verifying_supervisor();

    assert_eq!(run(&supervisor, &first, &executor).await, DoOutcome::Completed { steps_run: 1 });
    assert_eq!(run(&supervisor, &first, &executor).await, DoOutcome::Completed { steps_run: 1 });
    let reason = failure_reason(run(&supervisor, &make_plan(keyed("write-summary", "Write summary")), &executor).await);

    assert_eq!(reason, "idempotency key report-key was reused for a different action");
    assert_eq!(executor.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancel_reports_the_user_stop_reason() {
    let events = Arc::new(Mutex::new(Vec::<DoEvent>::new()));
    let recorder = events.clone();
    let on_event: EventHandler<DoEvent> = Arc::new(move |event| {
        recorder.lock().unwrap().push(event);
        Box::pin(async {})
    });
    let executor = Arc::new(CancellableTypedActionExecutor::default());
    let supervisor = Arc::new(DoSupervisor::new(Arc::new(StubTypedConfirmer)).with_event_handler(on_event));
    let task = spawn_run(supervisor.clone(), make_plan(make_action(30.0)), executor.clone());

    executor.wait_until_started().await;
    supervisor.cancel().await;
    assert_eq!(task.await.unwrap(), DoOutcome::Blocked { reason: "user cancelled the task".into() });

    let stops: Vec<String> = events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            DoEvent::Stopped { reason } => Some(reason.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(stops, vec!["user cancelled the task"]);
}

struct YieldingTypedActionExecutor;

impl ExecutableActionExecutor for YieldingTypedActionExecutor {
    fn execute<'a>(
        &'a self,
        approved_action: &'a ApprovedExecutableAction,
        _cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ActionExecutionResult, RuntimeError>> {
        Box::pin(async move {
            tokio::task::yield_now().await;
            Ok(ActionExecutionResult::new(&approved_action.action))
        })
    }
}

#[tokio::test(start_paused = true)]
async fn test_sub_nanosecond_timeout_still_waits_one_nanosecond() {
    let outcome = run(&verifying_supervisor(), &make_plan(make_action(1e-12)), &YieldingTypedActionExecutor).await;

    assert_eq!(outcome, DoOutcome::Completed { steps_run: 1 });
}
