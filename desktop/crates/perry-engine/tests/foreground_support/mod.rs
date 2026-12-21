#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::FutureExt;
use futures::future::BoxFuture;
use perry_brain::error::BrainError;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelEvent, ModelProvider, ModelProviderError, ModelProviderErrorKind,
    ModelRequest, ModelStopReason, ProviderId,
};
use perry_brain::thread_store::ThreadStore;
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::{PerryToolHost, ToolContext, ToolExecutor, ToolResult};
use perry_core::activity_log::ActivityLog;
use perry_core::permission_probe::PermissionSnapshot;
use perry_core::transcript_store::TranscriptStore;
use perry_drivers::models::screen::{ScreenCapturedWindow, ScreenDriverHealth, ScreenWindowTarget};
use perry_drivers::testing::FakeScreenWorker;
use perry_engine::agent::coordinator::{AgentCoordinator, ProviderSource};
use perry_engine::agent::worker_lease::ForegroundWorkerLease;
use perry_engine::agent::worker_lease::testing::FakeScreenWorkers;
use perry_engine::notch::presentation::NotchPresentation;
use perry_engine::session::controller::{DismissalDirective, SessionController, SessionState};
use perry_engine::tasks::environment::{CapturedContext, EnvironmentProbe, ProbeServices};
use perry_engine::tasks::finalizer::{Barrier, ExecutionFinalizer};
use perry_engine::tasks::foreground::{
    FinalizationBarrier, ForegroundServices, ForegroundTaskController, Hooks, RoutineObserver,
};
use perry_engine::tasks::typed_router::AskUser;
use perry_guide::app_skill_library::AppSkillLibrary;
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSnapshot, Role};
use perry_guide::guide_plan::GuideObservation;
use perry_guide::learned_routine::{LearnedRoutine, RoutineAction, RoutineStep};
use perry_guide::memory_store::{MemoryConfiguration, MemoryStore};
use perry_guide::task_notification::{Notifying, TaskNotification};
use perry_platform::PermissionStatus;
use perry_platform::defaults::{Defaults, MemoryDefaults};
use perry_platform::testing::workspace::MemoryWorkspace;
use perry_runtimes::CancellationToken;
use perry_runtimes::agent_runtime::ActionExecutionResult;
use perry_runtimes::do_supervisor::{ConfirmationRequest, Confirmer};
use perry_runtimes::execution_approval_grant::ApprovedExecutableAction;
use perry_runtimes::runtime_types::{
    ScreenContext, ScreenshotCoordinateSpace, TypedActionVerifier, VerificationStatus,
};
use tempfile::TempDir;
use tokio::sync::Notify;
use uuid::Uuid;

pub const ROUTINE_APP: &str = "fixture.routine";

/// Holds a provider or a barrier until the test releases it.
#[derive(Default)]
pub struct Gate {
    entered: Mutex<bool>,
    released: Mutex<bool>,
    entry: Notify,
    release: Notify,
}

impl Gate {
    pub async fn pause(&self) {
        *self.entered.lock().unwrap() = true;
        self.entry.notify_waiters();
        loop {
            let notified = self.release.notified();
            if *self.released.lock().unwrap() {
                return;
            }
            notified.await;
        }
    }

    pub async fn wait_for_entry(&self) {
        loop {
            let notified = self.entry.notified();
            if *self.entered.lock().unwrap() {
                return;
            }
            notified.await;
        }
    }

    pub fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.release.notify_waiters();
    }
}

/// `ForegroundAnswerProvider`: "The fixture " then "answer.", optionally held between the two.
pub struct AnswerProvider {
    pub reason: Option<ModelStopReason>,
    pub failure: Option<String>,
    pub gate: Option<Arc<Gate>>,
    pub fail_first: bool,
    pub calls: AtomicUsize,
}

impl AnswerProvider {
    pub fn new(reason: Option<ModelStopReason>) -> Arc<Self> {
        Arc::new(Self { reason, failure: None, gate: None, fail_first: false, calls: AtomicUsize::new(0) })
    }

    pub fn gated(gate: Arc<Gate>) -> Arc<Self> {
        Arc::new(Self {
            reason: Some(ModelStopReason::EndTurn),
            failure: None,
            gate: Some(gate),
            fail_first: false,
            calls: AtomicUsize::new(0),
        })
    }

    pub fn failing(message: &str) -> Arc<Self> {
        Arc::new(Self {
            reason: None,
            failure: Some(message.into()),
            gate: None,
            fail_first: false,
            calls: AtomicUsize::new(0),
        })
    }

    pub fn fail_once() -> Arc<Self> {
        Arc::new(Self {
            reason: Some(ModelStopReason::EndTurn),
            failure: None,
            gate: None,
            fail_first: true,
            calls: AtomicUsize::new(0),
        })
    }

    pub fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

fn provider_error(message: &str) -> BrainError {
    BrainError::Provider(ModelProviderError::new(
        ModelProviderErrorKind::Unavailable,
        ProviderId::new("fixture"),
        message,
    ))
}

#[async_trait]
impl ModelProvider for AnswerProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("fixture.foreground-answer")
    }
    fn display_name(&self) -> String {
        "Fixture".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::STREAMING
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        if let Some(failure) = &self.failure {
            let _ = sender.unbounded_send(Err(provider_error(failure)));
            return Box::pin(receiver);
        }
        if self.fail_first && call == 1 {
            let _ = sender.unbounded_send(Err(provider_error("first attempt failed")));
            return Box::pin(receiver);
        }
        if self.fail_first {
            let _ = sender.unbounded_send(Ok(ModelEvent::TextDelta("Retried.".into())));
            let _ = sender.unbounded_send(Ok(ModelEvent::Done(ModelStopReason::EndTurn)));
            return Box::pin(receiver);
        }
        let gate = self.gate.clone();
        let reason = self.reason.clone();
        tokio::spawn(async move {
            let _ = sender.unbounded_send(Ok(ModelEvent::TextDelta("The fixture ".into())));
            if let Some(gate) = gate {
                gate.pause().await;
            }
            if sender.is_closed() {
                return;
            }
            let _ = sender.unbounded_send(Ok(ModelEvent::TextDelta("answer.".into())));
            if let Some(reason) = reason {
                let _ = sender.unbounded_send(Ok(ModelEvent::Done(reason)));
            }
        });
        Box::pin(receiver)
    }
    async fn warm(&self) {}
}

pub fn source(provider: Arc<dyn ModelProvider>) -> ProviderSource {
    Rc::new(move |_| {
        let provider = provider.clone();
        async move { Ok(provider) }.boxed_local()
    })
}

pub fn coordinator(
    provider: Arc<dyn ModelProvider>,
    threads: &Path,
    tools: Vec<Arc<dyn ToolExecutor>>,
) -> AgentCoordinator {
    AgentCoordinator::builder(
        source(provider),
        Arc::new(PerryToolHost::new(tools)),
        Arc::new(ThreadStore::new(threads)),
        Arc::new(ToolConsentStore::new(None)),
    )
    .build()
}

pub struct ApprovingConfirmer;

impl Confirmer for ApprovingConfirmer {
    fn request_confirmation<'a>(
        &'a self,
        _request: &'a ConfirmationRequest,
        _cancel: CancellationToken,
    ) -> perry_runtimes::BoxFuture<'a, bool> {
        Box::pin(async { true })
    }
}

pub struct VerifiedVerifier;

impl TypedActionVerifier for VerifiedVerifier {
    fn verify<'a>(
        &'a self,
        _approved_action: &'a ApprovedExecutableAction,
        _result: &'a ActionExecutionResult,
        _context: &'a ScreenContext,
        _cancel: CancellationToken,
    ) -> perry_runtimes::BoxFuture<'a, VerificationStatus> {
        Box::pin(async { VerificationStatus::verified("fixture") })
    }
}

pub struct QuietNotifier;

impl Notifying for QuietNotifier {
    fn deliver(&self, _notification: TaskNotification) -> perry_runtimes::BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

pub fn fixture_context() -> CapturedContext {
    CapturedContext {
        context: ScreenContext {
            front_app_bundle_id: Some("fixture.app".into()),
            front_window_title: Some("Fixture window".into()),
            screenshot_reference_id: Some("screen:fixture".into()),
            screenshot_coordinate_space: ScreenshotCoordinateSpace::WindowPixels,
            ..ScreenContext::empty()
        },
        target: None,
    }
}

pub fn routine_window() -> ScreenCapturedWindow {
    ScreenCapturedWindow {
        target: ScreenWindowTarget {
            bundle_id: ROUTINE_APP.into(),
            process_id: 4242,
            window_id: 1001,
            connection_generation: 7,
            session_id: "s1".into(),
            title: "Routine window".into(),
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
            z_index: Some(0),
            is_on_screen: true,
            is_on_current_space: true,
        },
        screenshot_data: vec![1, 2, 3],
        screenshot_mime_type: "image/png".into(),
        accessibility_snapshot: Some("window Routine".into()),
        accessibility_snapshot_model: None,
        snapshot_id: Some("s1".into()),
        element_details: BTreeMap::new(),
        tree_complete: true,
    }
}

pub fn routine_observation() -> GuideObservation {
    GuideObservation {
        observation_id: "observation".into(),
        snapshot: AXSnapshot::new(
            ROUTINE_APP,
            "Routine window",
            vec![AXElement::new(
                "save",
                Role::Button,
                Some("Save"),
                AXElementFrame { x: 20.0, y: 20.0, width: 80.0, height: 30.0 },
                true,
            )],
        ),
        process_id: Some(4242),
        window_id: Some(1001),
        connection_generation: Some(7),
        window_bounds: None,
        screenshot_data: Some(vec![1, 2, 3]),
        screenshot_mime_type: "image/png".into(),
    }
}

/// A routine of `steps` Return presses in the fixture app.
pub fn routine(steps: usize) -> LearnedRoutine {
    let steps = (0..steps)
        .map(|index| {
            RoutineStep::new(format!("Press Return {}", index + 1), None, RoutineAction::PressKey("return".into()))
        })
        .collect();
    LearnedRoutine::new("Fixture routine", vec![ROUTINE_APP.into()], steps).unwrap()
}

pub fn observer() -> RoutineObserver {
    Arc::new(|_, _| async { Ok(routine_observation()) }.boxed())
}

pub type StatusHook = Rc<dyn Fn(&str)>;
pub type SessionHook = Rc<dyn Fn(&SessionState)>;

#[derive(Default)]
pub struct Options {
    pub finalization_barrier: Option<FinalizationBarrier>,
    pub persistence_barrier: Option<Barrier>,
    pub ask_user: Option<AskUser>,
    pub supervisor_runtime: Option<tokio::runtime::Handle>,
    pub unsavable_history: bool,
    pub on_status: Option<StatusHook>,
    pub worker: Option<FakeScreenWorker>,
    pub workspace: Option<Arc<MemoryWorkspace>>,
    pub on_session_change: Option<SessionHook>,
    pub tools: Vec<Arc<dyn ToolExecutor>>,
}

pub fn probe_services(directory: &Path) -> ProbeServices {
    let defaults: Arc<dyn Defaults> = Arc::new(MemoryDefaults::default());
    ProbeServices {
        permissions: Arc::new(perry_platform::testing::FixedPermissionProbe {
            accessibility: true,
            screen_recording: PermissionStatus::Granted,
            input_monitoring: true,
            microphone: PermissionStatus::Granted,
            microphone_request_result: true,
            platform: Default::default(),
        }),
        workspace: Arc::new(MemoryWorkspace::default()),
        memory: Arc::new(MemoryStore::new(Some(directory), MemoryConfiguration::default())),
        skills: Arc::new(AppSkillLibrary::new(Some(directory.to_path_buf()), defaults)),
        screen_health: Rc::new(|| {
            async { ScreenDriverHealth { ready: true, summary: "Fixture screen control is ready.".into() } }
                .boxed_local()
        }),
        integration_context: Rc::new(|| async { "No remote integrations are connected.".to_owned() }.boxed_local()),
        spatial_selection: Rc::new(|| None),
        permission_snapshot_loader: Some(Rc::new(|| {
            async {
                PermissionSnapshot {
                    accessibility: true,
                    screen_recording: PermissionStatus::Granted,
                    microphone: PermissionStatus::Granted,
                    input_monitoring: true,
                }
            }
            .boxed_local()
        })),
        screen_context_loader: Some(Rc::new(|_, _| async { fixture_context() }.boxed_local())),
    }
}

pub struct Harness {
    pub directory: TempDir,
    pub session: Rc<RefCell<SessionController>>,
    pub controller: ForegroundTaskController,
    pub worker: Arc<FakeScreenWorker>,
    pub status: Rc<RefCell<String>>,
    pub preview: Rc<RefCell<String>>,
    pub transcripts: Arc<Mutex<TranscriptStore>>,
    pub notch: NotchPresentation,
    pub probe: Rc<EnvironmentProbe>,
}

impl Harness {
    pub fn new(provider: Arc<dyn ModelProvider>, options: Options) -> Self {
        Self::with_session(SessionController::new(), provider, options)
    }

    pub fn with_session(session: SessionController, provider: Arc<dyn ModelProvider>, options: Options) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let session = Rc::new(RefCell::new(session));
        let fake = options.worker.unwrap_or_default();
        fake.windows.lock().unwrap().push(routine_window());
        let worker = Arc::new(fake);
        let workers = Arc::new(FakeScreenWorkers::new(worker.clone()));
        let memory = Arc::new(MemoryStore::new(Some(directory.path()), MemoryConfiguration::default()));
        let probe = Rc::new(EnvironmentProbe::new(ProbeServices {
            workspace: options.workspace.clone().unwrap_or_default(),
            memory: memory.clone(),
            ..probe_services(directory.path())
        }));
        let transcripts = Arc::new(Mutex::new(if options.unsavable_history {
            unsavable_transcripts(directory.path())
        } else {
            TranscriptStore::new(Some(directory.path()))
        }));
        let mut finalizer = ExecutionFinalizer::new(transcripts.clone(), memory, Arc::new(QuietNotifier));
        finalizer.before_transcript_append = options.persistence_barrier;
        let status = Rc::new(RefCell::new(String::new()));
        let preview = Rc::new(RefCell::new(String::new()));
        let notch = NotchPresentation::new();
        let hooks = Hooks {
            set_status: {
                let status = status.clone();
                let on_status = options.on_status.clone();
                Rc::new(move |text| {
                    *status.borrow_mut() = text.to_owned();
                    if let Some(on_status) = &on_status {
                        on_status(text);
                    }
                })
            },
            set_transcript_preview: {
                let preview = preview.clone();
                Rc::new(move |text| *preview.borrow_mut() = text.to_owned())
            },
            ..Hooks::default()
        };
        let services = ForegroundServices {
            session: session.clone(),
            workers,
            probe: probe.clone(),
            remote_integrations: None,
            activity_log: Arc::new(Mutex::new(ActivityLog::new(None))),
            finalizer,
            overlay: perry_engine::overlay_cell::SharedOverlay::shared(),
            notch: notch.clone(),
            workspace_coordinator: None,
            worker_lease: Arc::new(ForegroundWorkerLease::default()),
            workspace_root: {
                let root = directory.path().join("PerryDemo");
                Arc::new(move || root.clone())
            },
            observe_routine: observer(),
            run_coding_task: None,
            supervisor_runtime: options.supervisor_runtime.unwrap_or_else(tokio::runtime::Handle::current),
            finalization_barrier: options.finalization_barrier,
            confirmer: Some(Arc::new(ApprovingConfirmer)),
            ask_user: Some(options.ask_user.unwrap_or_else(|| Arc::new(|_, _, _| async { Ok(()) }.boxed()))),
            typed_verifier: Some(Arc::new(VerifiedVerifier)),
        };
        let controller = ForegroundTaskController::new(
            services,
            hooks,
            coordinator(provider, &directory.path().join("agent-threads"), options.tools),
        );
        let observer = controller.clone();
        let on_session_change = options.on_session_change.clone();
        session.borrow_mut().set_on_change(move |state| {
            observer.handle_session_state(state);
            if let Some(on_change) = &on_session_change {
                on_change(state);
            }
        });
        let current = session.borrow().state().clone();
        controller.handle_session_state(&current);
        Self { directory, session, controller, worker, status, preview, transcripts, notch, probe }
    }

    pub fn state(&self) -> SessionState {
        self.session.borrow().state().clone()
    }

    pub fn status(&self) -> String {
        self.status.borrow().clone()
    }

    pub fn preview(&self) -> String {
        self.preview.borrow().clone()
    }

    pub fn wake(&self) {
        self.session.borrow_mut().wake(perry_core::date::Date::now(), Uuid::new_v4()).unwrap();
    }

    /// The foreground half of `AppController.dismiss()` (`App/AppController.swift:305-330`).
    pub fn dismiss(&self) {
        let directive = self.session.borrow_mut().request_dismissal();
        let controller = self.controller.clone();
        if directive == DismissalDirective::StopExecution {
            *self.status.borrow_mut() = "Stopping safely…".into();
            controller.cancel_active_supervisor();
            return;
        }
        self.controller.cancel_start_task();
        if let SessionState::Invoking(invocation) = self.state() {
            self.controller.cancel_invocation_if_current(invocation.id);
        }
        *self.status.borrow_mut() = "Ready when you are.".into();
        self.probe.clear_invocation_target();
        controller.cancel_active_supervisor();
    }

    pub fn history(&self) -> Vec<perry_core::transcript_store::TranscriptEntry> {
        TranscriptStore::new(Some(self.directory.path())).snapshot()
    }
}

/// Polls `condition` every 10 ms until it holds or `timeout` passes.
pub async fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if condition() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    condition()
}

pub fn main_actor<F: std::future::Future>(future: F) -> F::Output {
    perry_engine::executor::MainActor::new().unwrap().block_on(future)
}

pub fn barrier(gate: Arc<Gate>) -> FinalizationBarrier {
    Rc::new(move || {
        let gate = gate.clone();
        async move { gate.pause().await }.boxed_local()
    })
}

pub fn persistence_barrier(gate: Arc<Gate>) -> Barrier {
    Arc::new(move || {
        let gate = gate.clone();
        async move { gate.pause().await }.boxed() as BoxFuture<'static, ()>
    })
}

/// `RejectingExecutionMoveFileManager`: the real file system, except that every move fails.
pub struct RejectingMoveFileSystem;

impl perry_platform::FileSystem for RejectingMoveFileSystem {
    fn exists(&self, path: &Path) -> bool {
        perry_platform::StdFileSystem.exists(path)
    }
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        perry_platform::StdFileSystem.read(path)
    }
    fn write_atomic(&self, path: &Path, data: &[u8]) -> std::io::Result<()> {
        perry_platform::StdFileSystem.write_atomic(path, data)
    }
    fn append(&self, path: &Path, data: &[u8]) -> std::io::Result<()> {
        perry_platform::StdFileSystem.append(path, data)
    }
    fn create_dir_all(&self, path: &Path) -> std::io::Result<()> {
        perry_platform::StdFileSystem.create_dir_all(path)
    }
    fn move_item(&self, _from: &Path, _to: &Path) -> std::io::Result<()> {
        Err(std::io::Error::other("move rejected"))
    }
    fn copy_file(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        perry_platform::StdFileSystem.copy_file(from, to)
    }
    fn remove(&self, path: &Path) -> std::io::Result<()> {
        perry_platform::StdFileSystem.remove(path)
    }
    fn list_dir(&self, path: &Path) -> std::io::Result<Vec<std::path::PathBuf>> {
        perry_platform::StdFileSystem.list_dir(path)
    }
}

/// A transcript store over `directory` whose index is corrupt and cannot be moved aside, so
/// every append fails, as the Swift tests arrange with a corrupt index the store cannot replace.
pub fn unsavable_transcripts(directory: &Path) -> TranscriptStore {
    let transcripts = directory.join("Transcripts");
    std::fs::create_dir_all(&transcripts).unwrap();
    std::fs::write(transcripts.join("index.json"), "{ corrupt").unwrap();
    TranscriptStore::with_file_system(Some(directory), Arc::new(RejectingMoveFileSystem), chrono::Local)
}

/// A tool that answers every call with "Looked." and changes nothing.
pub struct LookingTool {
    pub spec: perry_brain::model_types::ToolSpec,
}

impl LookingTool {
    pub fn named(name: &str) -> Arc<dyn ToolExecutor> {
        Arc::new(Self {
            spec: perry_brain::model_types::ToolSpec::new(
                name,
                "Looks at the window.",
                perry_brain::json_value::JsonValue::empty_object(),
            )
            .read_only(true),
        })
    }
}

#[async_trait]
impl ToolExecutor for LookingTool {
    fn spec(&self) -> &perry_brain::model_types::ToolSpec {
        &self.spec
    }
    async fn run(
        &self,
        call: perry_brain::model_types::ToolCall,
        _context: ToolContext,
    ) -> Result<ToolResult, BrainError> {
        Ok(ToolResult::new(call.id, vec![perry_brain::model_types::ModelContentPart::Text("Looked.".into())], false))
    }
}
