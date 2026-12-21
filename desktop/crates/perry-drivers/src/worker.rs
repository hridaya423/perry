//! `ScreenWorkerService`: hands each task its own driver client, enforces capacity and resource
//! claims, and retires workers within a deadline.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use perry_brain::cancel::{self, CancelToken};
use perry_platform::code_identity::{CodeIdentity, ExpectedIdentity, Identity, matches};
use perry_platform::service::{ServiceError, ServiceResult};
use perry_platform::workspace::Workspace;
use perry_runtimes::runtime_types::StepResult;
use tokio::sync::Notify;
use tokio::time::Instant;
use uuid::Uuid;

use crate::cua::client::{CuaClientOptions, CuaDriverClient, Discover, secure_field_needs_the_user};
use crate::cua::configuration::{CuaDriverConfiguration, running_app_identifier};
use crate::cua::manifest::CapabilityApp;
use crate::models::computer_action::{ComputerAction, Operation};
use crate::models::screen::{
    BackgroundTaskResource, DriverError, ScreenCapturedWindow, ScreenCodeIdentity, ScreenDriverError,
    ScreenDriverHealth, ScreenTargetHint, ScreenWindowTarget, ScreenWorkerError, ScreenWorkerScope, resolved_path,
};
use crate::screen_worker::{ScreenWorker, WorkerResult};

tokio::task_local! {
    static SERVICE_ID: Uuid;
}

/// Makes each worker's `CuaDriverClient`. It finds the bundled driver on first use; a worker
/// with none to find says so on its first call.
pub type CuaFactory = Arc<dyn Fn(CuaClientOptions) -> CuaDriverClient + Send + Sync>;

fn types_text(operation: &Operation) -> bool {
    match operation {
        Operation::TypeText { .. } | Operation::SetValue { .. } => true,
        Operation::Steps(operations) => operations.iter().any(types_text),
        _ => false,
    }
}

/// The client a worker controls the screen with: `cua-driver`. It tells a password field from its
/// role but has no focus, so this client types only into windows that show no password field.
pub struct ScreenDriver(CuaDriverClient);

impl ScreenDriver {
    pub async fn health(&self) -> ScreenDriverHealth {
        self.0.health().await
    }

    pub fn target(&self, session_id: &str) -> Option<ScreenWindowTarget> {
        self.0.target(session_id)
    }

    pub async fn resolve_target(
        &self,
        hint: Option<&ScreenTargetHint>,
        session_id: &str,
    ) -> Result<ScreenWindowTarget, DriverError> {
        self.0.resolve_target(hint, session_id).await
    }

    pub async fn capture_resolved(
        &self,
        target: &ScreenWindowTarget,
        session_id: &str,
        include_screenshot: bool,
    ) -> Result<ScreenCapturedWindow, DriverError> {
        self.0.capture_resolved(target, session_id, include_screenshot).await
    }

    pub async fn insert_text_resolved(
        &self,
        text: &str,
        target: &ScreenWindowTarget,
        session_id: &str,
    ) -> Result<ScreenWindowTarget, DriverError> {
        if self.0.shows_password_field(target, session_id).await? {
            return Err(secure_field_needs_the_user().into());
        }
        self.0.insert_text_resolved(text, target, session_id).await
    }

    pub async fn execute(&self, action: &ComputerAction, session_id: &str) -> Result<StepResult, DriverError> {
        if types_text(&action.operation)
            && let Some(target) = self.0.target(session_id)
            && self.0.shows_password_field(&target, session_id).await?
        {
            return Err(secure_field_needs_the_user().into());
        }
        self.0.execute(action, session_id).await
    }

    pub async fn retire(&self) -> Result<(), DriverError> {
        self.0.retire().await
    }
}

const MAX_READ_RETRIES: usize = 3;
const STOP_DEADLINE: Duration = Duration::from_millis(500);

type SharedResult<T> = Shared<BoxFuture<'static, T>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Admission {
    Accepting,
    Maintenance,
    Blocked,
    Closed,
}

struct Worker {
    scope: ScreenWorkerScope,
    client: Arc<ScreenDriver>,
    resources: HashSet<BackgroundTaskResource>,
    operation: Option<CancelToken>,
    operation_finished: bool,
    waiter: Arc<Notify>,
    retirement: Option<SharedResult<Result<(), DriverError>>>,
    completion: Option<SharedResult<Result<(), ScreenWorkerError>>>,
    stop_deadline: Option<Instant>,
    dropped_actions: usize,
}

struct State {
    admission: Admission,
    workers: HashMap<Uuid, Worker>,
    maintenance_completion: Option<SharedResult<()>>,
}

struct Inner {
    service_id: Uuid,
    cua: CuaFactory,
    state: Mutex<State>,
}

#[derive(Clone)]
pub struct ScreenWorkerService {
    inner: Arc<Inner>,
}

/// What a task holds while it controls the screen.
#[derive(Clone)]
pub struct ScreenWorkerHandle {
    service: ScreenWorkerService,
    allocation: Uuid,
}

/// Where the app's bundled drivers live and the services that judge them.
#[derive(Clone)]
pub struct BundledDrivers {
    pub host_directory: PathBuf,
    pub resources_directory: PathBuf,
    pub support_directory: Option<PathBuf>,
    pub host_bundle_id: Option<String>,
    pub workspace: Arc<dyn Workspace>,
    pub code_identity: Arc<dyn CodeIdentity>,
}

impl ScreenWorkerService {
    /// `init()`: each worker's `CuaDriverClient` discovers the bundled `cua-driver`, with a
    /// manifest listing the installed and running apps.
    pub fn bundled(mut drivers: BundledDrivers) -> Self {
        drivers.code_identity = Arc::new(RememberedIdentity { inner: drivers.code_identity, known: Mutex::default() });
        let discover: Discover = Arc::new(move || {
            let mut configuration = CuaDriverConfiguration::discover(
                &drivers.host_directory,
                &drivers.resources_directory,
                drivers.host_bundle_id.as_deref(),
                &|path| CuaDriverConfiguration::verify_identity(path, drivers.code_identity.as_ref()),
                &|path| ScreenCodeIdentity::read(path, drivers.code_identity.as_ref()),
            )?;
            configuration.bundle_identifier = Some(running_app_identifier(drivers.workspace.clone()));
            if let Some(support) = &drivers.support_directory {
                let running: Vec<CapabilityApp> =
                    drivers.workspace.running_apps().into_iter().map(|app| CapabilityApp::named(app.id)).collect();
                configuration = configuration.with_installed_apps(support, &running);
            }
            Some(configuration)
        });
        Self::new(Arc::new(move |options| CuaDriverClient::discovering(discover.clone(), options)))
    }

    /// Each worker drives the client `cua` makes for it.
    pub fn new(cua: CuaFactory) -> Self {
        Self {
            inner: Arc::new(Inner {
                service_id: Uuid::new_v4(),
                cua,
                state: Mutex::new(State {
                    admission: Admission::Accepting,
                    workers: HashMap::new(),
                    maintenance_completion: None,
                }),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn make_client(&self, scope: ScreenWorkerScope) -> ScreenDriver {
        ScreenDriver((self.inner.cua)(CuaClientOptions {
            allows_restart: true,
            allows_foreground_input: scope == ScreenWorkerScope::Foreground,
            ..CuaClientOptions::default()
        }))
    }

    /// Runs `operation` with a worker of `scope` holding `resources`. The worker retires when the
    /// operation returns or the caller is cancelled; a retirement that the operation does not
    /// honour within 500 ms fails with `OperationDidNotStop`, and the claims are freed anyway.
    pub async fn with_worker<T, F, Fut>(
        &self,
        scope: ScreenWorkerScope,
        resources: HashSet<BackgroundTaskResource>,
        operation: F,
    ) -> WorkerResult<T>
    where
        T: Send + 'static,
        F: FnOnce(ScreenWorkerHandle) -> Fut + Send + 'static,
        Fut: Future<Output = WorkerResult<T>> + Send + 'static,
    {
        if cancel::is_cancelled() {
            return Err(ScreenWorkerError::Cancelled);
        }
        let allocation = Uuid::new_v4();
        let resources = normalized(resources);
        {
            let mut state = self.lock();
            if state.admission != Admission::Accepting {
                return Err(ScreenWorkerError::AdmissionClosed);
            }
            if state.workers.values().filter(|worker| worker.scope == scope).count() >= scope.capacity() {
                return Err(ScreenWorkerError::CapacityReached);
            }
            require_available(&state, &resources, allocation)?;
            state.workers.insert(
                allocation,
                Worker {
                    scope,
                    client: Arc::new(self.make_client(scope)),
                    resources,
                    operation: None,
                    operation_finished: false,
                    waiter: Arc::new(Notify::new()),
                    retirement: None,
                    completion: None,
                    stop_deadline: None,
                    dropped_actions: 0,
                },
            );
        }
        let handle = ScreenWorkerHandle { service: self.clone(), allocation };
        let token = CancelToken::new();
        let service = self.clone();
        let service_id = self.inner.service_id;
        let task = cancel::spawn_with(
            token.clone(),
            SERVICE_ID.scope(service_id, async move {
                let _finished = OperationFinished { service, allocation };
                let result =
                    if cancel::is_cancelled() { Err(ScreenWorkerError::Cancelled) } else { operation(handle).await };
                match result {
                    Ok(_) if cancel::is_cancelled() => Err(ScreenWorkerError::Cancelled),
                    other => other,
                }
            }),
        );
        if let Some(worker) = self.lock().workers.get_mut(&allocation) {
            worker.operation = Some(token);
        }
        let caller = cancel::current();
        let body = async {
            self.wait_for_operation_or_retirement(allocation).await;
            self.complete_retirement(allocation).await?;
            if cancel::is_cancelled() {
                return Err(ScreenWorkerError::Cancelled);
            }
            task.join().await.unwrap_or(Err(ScreenWorkerError::Cancelled))
        };
        let mut body = std::pin::pin!(body);
        tokio::select! {
            biased;
            result = &mut body => result,
            _ = async { match &caller { Some(caller) => caller.cancelled().await, None => std::future::pending().await } } => {
                drop(self.begin_retirement(allocation));
                body.await
            }
        }
    }

    /// Stops every worker, holds admission closed while `operation` runs, then reopens it.
    pub async fn with_workers_stopped<T, F, Fut>(&self, operation: F) -> WorkerResult<T>
    where
        T: Send + 'static,
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = WorkerResult<T>> + Send + 'static,
    {
        self.require_outside_worker()?;
        if cancel::is_cancelled() {
            return Err(ScreenWorkerError::Cancelled);
        }
        {
            let mut state = self.lock();
            if !matches!(state.admission, Admission::Accepting | Admission::Blocked) {
                return Err(ScreenWorkerError::AdmissionClosed);
            }
            state.admission = Admission::Maintenance;
        }
        if let Err(error) = self.stop_workers().await {
            let mut state = self.lock();
            if state.admission == Admission::Maintenance {
                state.admission = Admission::Blocked;
            }
            return Err(error);
        }
        let _reopen = Reopen(self);
        if cancel::is_cancelled() {
            return Err(ScreenWorkerError::Cancelled);
        }
        if self.lock().admission != Admission::Maintenance {
            return Err(ScreenWorkerError::AdmissionClosed);
        }
        let (done, finished) = tokio::sync::oneshot::channel::<()>();
        let service_id = self.inner.service_id;
        let caller = cancel::current();
        let operation_token = caller.as_ref().map_or_else(CancelToken::new, CancelToken::child);
        let task = cancel::spawn_with(
            operation_token,
            SERVICE_ID.scope(service_id, async move {
                let result = if cancel::is_cancelled() { Err(ScreenWorkerError::Cancelled) } else { operation().await };
                let _ = done.send(());
                result
            }),
        );
        self.lock().maintenance_completion = Some(finished.map(drop).boxed().shared());
        let token = task.token().clone();
        let join = task.join();
        let mut join = std::pin::pin!(join);
        let result = tokio::select! {
            biased;
            result = &mut join => result,
            _ = async { match &caller { Some(caller) => caller.cancelled().await, None => std::future::pending().await } } => {
                token.cancel();
                join.await
            }
        };
        let value = result.unwrap_or(Err(ScreenWorkerError::Cancelled))?;
        if cancel::is_cancelled() {
            return Err(ScreenWorkerError::Cancelled);
        }
        Ok(value)
    }

    pub async fn shutdown(&self) -> WorkerResult<()> {
        self.require_outside_worker()?;
        self.lock().admission = Admission::Closed;
        self.stop_workers().await?;
        let maintenance = self.lock().maintenance_completion.clone();
        if let Some(maintenance) = maintenance {
            maintenance.await;
        }
        Ok(())
    }

    pub async fn reload_configuration(&self) -> WorkerResult<()> {
        self.with_workers_stopped(|| async { Ok(()) }).await
    }

    pub async fn health(&self) -> ScreenDriverHealth {
        let result = self
            .with_worker(ScreenWorkerScope::Health, HashSet::new(), |handle| async move {
                let client = handle.service.client(handle.allocation)?;
                Ok(client.health().await)
            })
            .await;
        result.unwrap_or_else(|_| ScreenDriverHealth {
            ready: false,
            summary: "Screen control isn’t responding. Try again.".into(),
        })
    }

    fn claim(&self, resources: HashSet<BackgroundTaskResource>, allocation: Uuid) -> WorkerResult<()> {
        if cancel::is_cancelled() {
            return Err(ScreenWorkerError::Cancelled);
        }
        self.client(allocation)?;
        let resources = normalized(resources);
        let mut state = self.lock();
        require_available(&state, &resources, allocation)?;
        if let Some(worker) = state.workers.get_mut(&allocation) {
            worker.resources.extend(resources);
        }
        Ok(())
    }

    async fn retrying_read<T, Fut>(&self, allocation: Uuid, read: impl Fn(Arc<ScreenDriver>) -> Fut) -> WorkerResult<T>
    where
        Fut: Future<Output = WorkerResult<T>>,
    {
        let mut retries_left = MAX_READ_RETRIES;
        loop {
            let result = match self.client(allocation) {
                Ok(client) => read(client).await,
                Err(error) => Err(error),
            };
            match result {
                Ok(value) => return Ok(value),
                Err(ScreenWorkerError::Driver(ScreenDriverError::NoTargetWindow | ScreenDriverError::AppBusy)) => {
                    return result;
                }
                Err(ScreenWorkerError::Driver(error)) if error.is_respawnable_read_failure() && retries_left > 0 => {
                    retries_left -= 1;
                }
                Err(error) => {
                    drop(self.begin_retirement(allocation));
                    return Err(error);
                }
            }
        }
    }

    async fn capture(
        &self,
        hint: Option<ScreenTargetHint>,
        include_screenshot: bool,
        allocation: Uuid,
    ) -> WorkerResult<ScreenCapturedWindow> {
        let session = allocation.to_string();
        self.retrying_read(allocation, |client| {
            let (hint, session) = (hint.clone(), session.clone());
            async move {
                let target = client.resolve_target(hint.as_ref(), &session).await?;
                self.claim(HashSet::from([BackgroundTaskResource::Application(target.bundle_id.clone())]), allocation)?;
                Ok(client.capture_resolved(&target, &session, include_screenshot).await?)
            }
        })
        .await
    }

    async fn probe_target(&self, hint: Option<ScreenTargetHint>, allocation: Uuid) -> WorkerResult<ScreenWindowTarget> {
        let session = allocation.to_string();
        self.retrying_read(allocation, |client| {
            let (hint, session) = (hint.clone(), session.clone());
            async move { Ok(client.resolve_target(hint.as_ref(), &session).await?) }
        })
        .await
    }

    async fn insert_text(
        &self,
        text: &str,
        hint: &ScreenTargetHint,
        allocation: Uuid,
    ) -> WorkerResult<ScreenWindowTarget> {
        let session = allocation.to_string();
        let result = async {
            let client = self.client(allocation)?;
            let target = client.resolve_target(Some(hint), &session).await?;
            self.claim(HashSet::from([BackgroundTaskResource::Application(target.bundle_id.clone())]), allocation)?;
            Ok(client.insert_text_resolved(text, &target, &session).await?)
        }
        .await;
        if result.is_err() {
            drop(self.begin_retirement(allocation));
        }
        result
    }

    async fn execute(&self, action: &ComputerAction, allocation: Uuid) -> WorkerResult<StepResult> {
        let session = allocation.to_string();
        let result = async {
            if cancel::is_cancelled() {
                return Err(ScreenWorkerError::Cancelled);
            }
            let client = self.client(allocation)?;
            let target = client.target(&session).ok_or(ScreenDriverError::TargetNotFound)?;
            self.claim(HashSet::from([BackgroundTaskResource::Application(target.bundle_id)]), allocation)?;
            let result = client.execute(action, &session).await?;
            if let Some(worker) = self.lock().workers.get_mut(&allocation) {
                worker.dropped_actions = 0;
            }
            Ok(result)
        }
        .await;
        match result {
            Err(ScreenWorkerError::Driver(error)) if error.is_target_fact() => Err(ScreenWorkerError::Driver(error)),
            Err(ScreenWorkerError::Driver(error))
                if error.is_respawnable_read_failure() && self.drop_action(allocation) =>
            {
                Err(ScreenDriverError::ActionUnanswered.into())
            }
            Err(error) => {
                drop(self.begin_retirement(allocation));
                Err(error)
            }
            ok => ok,
        }
    }

    fn drop_action(&self, allocation: Uuid) -> bool {
        let mut state = self.lock();
        let Some(worker) = state.workers.get_mut(&allocation) else { return false };
        if worker.dropped_actions >= MAX_READ_RETRIES {
            return false;
        }
        worker.dropped_actions += 1;
        true
    }

    async fn retire(&self, allocation: Uuid) -> WorkerResult<()> {
        if !self.lock().workers.contains_key(&allocation) {
            return Err(ScreenWorkerError::Retired);
        }
        Ok(self.begin_retirement(allocation).await?)
    }

    fn client(&self, allocation: Uuid) -> WorkerResult<Arc<ScreenDriver>> {
        match self.lock().workers.get(&allocation) {
            Some(worker) if worker.retirement.is_none() => Ok(worker.client.clone()),
            _ => Err(ScreenWorkerError::Retired),
        }
    }

    fn operation_finished(&self, allocation: Uuid) {
        if let Some(worker) = self.lock().workers.get_mut(&allocation) {
            worker.operation_finished = true;
            worker.waiter.notify_one();
        }
    }

    async fn wait_for_operation_or_retirement(&self, allocation: Uuid) {
        let waiter = match self.lock().workers.get(&allocation) {
            Some(worker) if !worker.operation_finished && worker.retirement.is_none() => worker.waiter.clone(),
            _ => return,
        };
        waiter.notified().await;
    }

    fn begin_retirement(&self, allocation: Uuid) -> SharedResult<Result<(), DriverError>> {
        let (retirement, stop) = Self::start_retirement(&mut self.lock(), allocation);
        stop.fire();
        retirement
    }

    fn start_retirement(state: &mut State, allocation: Uuid) -> (SharedResult<Result<(), DriverError>>, Stop) {
        let Some(worker) = state.workers.get_mut(&allocation) else {
            return (async { Ok(()) }.boxed().shared(), Stop::default());
        };
        if let Some(retirement) = &worker.retirement {
            return (retirement.clone(), Stop::default());
        }
        let client = worker.client.clone();
        let retirement =
            tokio::spawn(async move { client.retire().await }).map(|joined| joined.unwrap_or(Ok(()))).boxed().shared();
        worker.stop_deadline = Some(Instant::now() + STOP_DEADLINE);
        worker.retirement = Some(retirement.clone());
        (retirement, Stop { operation: worker.operation.clone(), waiter: Some(worker.waiter.clone()) })
    }

    async fn wait_for_stopped_operation(&self, allocation: Uuid) -> WorkerResult<()> {
        loop {
            let deadline = match self.lock().workers.get(&allocation) {
                Some(worker) if !worker.operation_finished => worker.stop_deadline,
                _ => return Ok(()),
            };
            let now = Instant::now();
            let Some(deadline) = deadline.filter(|deadline| now < *deadline) else {
                return Err(ScreenWorkerError::OperationDidNotStop);
            };
            tokio::time::sleep_until(deadline.min(now + Duration::from_millis(5))).await;
        }
    }

    fn complete_retirement(&self, allocation: Uuid) -> SharedResult<Result<(), ScreenWorkerError>> {
        let (completion, stop) = {
            let mut state = self.lock();
            if let Some(worker) = state.workers.get(&allocation)
                && let Some(completion) = &worker.completion
                && !worker.operation_finished
            {
                return completion.clone();
            }
            let (retirement, stop) = Self::start_retirement(&mut state, allocation);
            let service = self.clone();
            let completion = tokio::spawn(async move {
                let retired = retirement.await;
                let stopped = service.wait_for_stopped_operation(allocation).await;
                service.lock().workers.remove(&allocation);
                stopped?;
                match retired {
                    Err(DriverError::Screen(ScreenDriverError::TerminationUnconfirmed)) | Ok(()) => Ok(()),
                    Err(error) => Err(error.into()),
                }
            })
            .map(|joined| joined.unwrap_or(Err(ScreenWorkerError::OperationDidNotStop)))
            .boxed()
            .shared();
            if let Some(worker) = state.workers.get_mut(&allocation) {
                worker.completion = Some(completion.clone());
            }
            (completion, stop)
        };
        stop.fire();
        completion
    }

    async fn stop_workers(&self) -> WorkerResult<()> {
        let allocations: Vec<Uuid> = self.lock().workers.keys().copied().collect();
        let completions: Vec<_> =
            allocations.into_iter().map(|allocation| self.complete_retirement(allocation)).collect();
        let mut first_failure = None;
        for completion in completions {
            if let Err(error) = completion.await
                && first_failure.is_none()
            {
                first_failure = Some(error);
            }
        }
        first_failure.map_or(Ok(()), Err)
    }

    fn require_outside_worker(&self) -> WorkerResult<()> {
        if SERVICE_ID.try_with(|id| *id == self.inner.service_id).unwrap_or(false) {
            return Err(ScreenWorkerError::MaintenanceInsideWorker);
        }
        Ok(())
    }
}

struct Reopen<'a>(&'a ScreenWorkerService);

impl Drop for Reopen<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.maintenance_completion = None;
        if state.admission == Admission::Maintenance {
            state.admission = Admission::Accepting;
        }
    }
}

fn require_available(state: &State, resources: &HashSet<BackgroundTaskResource>, allocation: Uuid) -> WorkerResult<()> {
    let busy = state.workers.iter().filter(|(id, _)| **id != allocation).any(|(_, worker)| {
        resources.iter().any(|requested| worker.resources.iter().any(|occupied| conflicts(requested, occupied)))
    });
    if busy { Err(ScreenWorkerError::ResourceBusy) } else { Ok(()) }
}

fn normalized(resources: HashSet<BackgroundTaskResource>) -> HashSet<BackgroundTaskResource> {
    resources
        .into_iter()
        .map(|resource| match resource {
            BackgroundTaskResource::Application(id) => BackgroundTaskResource::Application(id.to_lowercase()),
            BackgroundTaskResource::Integration(id) => BackgroundTaskResource::Integration(id.to_lowercase()),
            BackgroundTaskResource::Workspace(path) => {
                BackgroundTaskResource::Workspace(resolved_path(Path::new(&path)).to_string_lossy().into_owned())
            }
        })
        .collect()
}

fn conflicts(left: &BackgroundTaskResource, right: &BackgroundTaskResource) -> bool {
    if let (BackgroundTaskResource::Workspace(left), BackgroundTaskResource::Workspace(right)) = (left, right) {
        let left: Vec<_> = Path::new(left).components().collect();
        let right: Vec<_> = Path::new(right).components().collect();
        return left.starts_with(&right) || right.starts_with(&left);
    }
    left == right
}

impl ScreenWorkerHandle {
    pub fn allocation(&self) -> Uuid {
        self.allocation
    }
}

impl ScreenWorker for ScreenWorkerHandle {
    fn capture<'a>(
        &'a self,
        target: Option<&'a ScreenTargetHint>,
        include_screenshot: bool,
    ) -> BoxFuture<'a, WorkerResult<ScreenCapturedWindow>> {
        self.service.capture(target.cloned(), include_screenshot, self.allocation).boxed()
    }

    fn execute<'a>(&'a self, action: &'a ComputerAction) -> BoxFuture<'a, WorkerResult<StepResult>> {
        self.service.execute(action, self.allocation).boxed()
    }

    fn insert_text<'a>(
        &'a self,
        text: &'a str,
        target: &'a ScreenTargetHint,
    ) -> BoxFuture<'a, WorkerResult<ScreenWindowTarget>> {
        self.service.insert_text(text, target, self.allocation).boxed()
    }

    fn probe_target<'a>(
        &'a self,
        target: Option<&'a ScreenTargetHint>,
    ) -> BoxFuture<'a, WorkerResult<ScreenWindowTarget>> {
        self.service.probe_target(target.cloned(), self.allocation).boxed()
    }

    fn claim_resources<'a>(
        &'a self,
        resources: &'a std::collections::BTreeSet<BackgroundTaskResource>,
    ) -> BoxFuture<'a, WorkerResult<()>> {
        let result = self.service.claim(resources.iter().cloned().collect(), self.allocation);
        async move { result }.boxed()
    }

    fn retire(&self) -> BoxFuture<'_, WorkerResult<()>> {
        self.service.retire(self.allocation).boxed()
    }
}

/// Marks the operation finished however its task ends, so a panic or an abort never leaves the caller waiting.
#[derive(Default)]
struct Stop {
    operation: Option<CancelToken>,
    waiter: Option<Arc<Notify>>,
}

impl Stop {
    fn fire(self) {
        if let Some(operation) = self.operation {
            operation.cancel();
        }
        if let Some(waiter) = self.waiter {
            waiter.notify_one();
        }
    }
}

struct OperationFinished {
    service: ScreenWorkerService,
    allocation: Uuid,
}

impl Drop for OperationFinished {
    fn drop(&mut self) {
        self.service.operation_finished(self.allocation);
    }
}

type Stamp = (u64, Option<std::time::SystemTime>, u64, i64);

fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let (inode, changed) = {
        use std::os::unix::fs::MetadataExt;
        (metadata.ino(), metadata.ctime() * 1_000_000_000 + metadata.ctime_nsec())
    };
    #[cfg(not(unix))]
    let (inode, changed) = (0, 0);
    Some((metadata.len(), metadata.modified().ok(), inode, changed))
}

struct RememberedIdentity {
    inner: Arc<dyn CodeIdentity>,
    known: Mutex<HashMap<PathBuf, (Stamp, Identity)>>,
}

impl CodeIdentity for RememberedIdentity {
    fn identity(&self, path: &Path) -> ServiceResult<Identity> {
        let stamp = stamp(path);
        let known = self.known.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(path).cloned();
        if let (Some(stamp), Some((known_stamp, identity))) = (stamp, known)
            && stamp == known_stamp
        {
            return Ok(identity);
        }
        let identity = self.inner.identity(path)?;
        if let Some(stamp) = stamp {
            self.known
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(path.to_owned(), (stamp, identity.clone()));
        }
        Ok(identity)
    }

    fn verify(&self, path: &Path, expected: &ExpectedIdentity) -> ServiceResult<()> {
        if matches(&self.identity(path)?, expected) {
            Ok(())
        } else {
            Err(ServiceError::Denied(format!("{} does not match its expected identity", path.display())))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use perry_platform::code_identity::SystemCodeIdentity;

    use super::*;

    struct Counting(AtomicUsize);

    impl CodeIdentity for Counting {
        fn identity(&self, path: &Path) -> ServiceResult<Identity> {
            self.0.fetch_add(1, Ordering::SeqCst);
            SystemCodeIdentity.identity(path)
        }

        fn verify(&self, _path: &Path, _expected: &ExpectedIdentity) -> ServiceResult<()> {
            unreachable!()
        }
    }

    #[test]
    fn a_file_is_hashed_once_until_it_changes() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("driver");
        std::fs::write(&path, b"first build").unwrap();
        let counting = Arc::new(Counting(AtomicUsize::new(0)));
        let remembered = RememberedIdentity { inner: counting.clone(), known: Mutex::default() };
        let first = remembered.identity(&path).unwrap();
        let expected = ExpectedIdentity { signer: None, sha256: Some(first.sha256.clone()) };
        assert!(remembered.verify(&path, &expected).is_ok());
        assert_eq!(counting.0.load(Ordering::SeqCst), 1);
        std::fs::write(&path, b"replaced build").unwrap();
        assert!(remembered.verify(&path, &expected).is_err());
        assert_eq!(counting.0.load(Ordering::SeqCst), 2);
    }
}
