//! `LocalBrain`: the private model Perry downloads and runs on this machine, plus the machine
//! facts (`MachineProfile`), memory-pressure handling and model-list lines its settings show.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use futures::StreamExt;
use futures::stream::BoxStream;
use perry_brain::error::BrainError;
use perry_brain::grounding::click_grounder::{self, ClickGrounder};
use perry_brain::model_fit::{
    Chip, ChipKind, MachineProfile, MemoryBudget, ModelFit, ModelOffer, ModelRung, PowerSource, ThermalState,
};
use perry_contract::state::brain::LocalPhase;
use perry_platform::child_process::is_executable_file;
use perry_platform::defaults::Defaults;
use perry_platform::machine_probe::{self, MachineProbe};
use tokio::sync::watch;

use super::downloader::{DownloadError, FreeSpace, ModelDownloader};
use super::engine::{self, Endpoint, Lane, LocalEngine, Model};
use super::provider::LocalEngineProvider;
use crate::brain::runtime_install::{InstallError, RuntimeInstaller};
use crate::preferences;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalBrainError {
    NoEngine,
    NotInstalled,
}

impl std::fmt::Display for LocalBrainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let computer = perry_core::machine::COMPUTER;
        match self {
            Self::NoEngine => write!(f, "This copy of Perry can’t run a model on this {computer}."),
            Self::NotInstalled => {
                write!(f, "This {computer}’s model isn’t downloaded. Download it in Settings > Brain.")
            }
        }
    }
}

impl From<LocalBrainError> for BrainError {
    fn from(error: LocalBrainError) -> Self {
        BrainError::other(error.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Budget {
    Nothing,
    UpTo2Gb,
    KeepMainReady,
}

impl Budget {
    pub const ALL: [Budget; 3] = [Self::Nothing, Self::UpTo2Gb, Self::KeepMainReady];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Nothing => "nothing",
            Self::UpTo2Gb => "upTo2GB",
            Self::KeepMainReady => "keepMainReady",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|budget| budget.raw_value() == raw)
    }

    pub fn memory_budget(self) -> MemoryBudget {
        match self {
            Self::Nothing => MemoryBudget::Nothing,
            Self::UpTo2Gb => MemoryBudget::UpTo2Gb,
            Self::KeepMainReady => MemoryBudget::KeepMainReady,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Nothing => "Unload when idle",
            Self::UpTo2Gb => "Keep the small brain (up to 2 GB)",
            Self::KeepMainReady => "Keep the main brain",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudFallback {
    Ask,
    Never,
}

impl CloudFallback {
    pub const ALL: [CloudFallback; 2] = [Self::Ask, Self::Never];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Never => "never",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Ask => "Ask before using the cloud",
            Self::Never => "Never use the cloud",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdlePolicy {
    pub sleep_idle_seconds: Option<i64>,
    pub exit_after_idle: Option<Duration>,
}

pub fn idle_policy(budget: Budget) -> IdlePolicy {
    match budget {
        Budget::Nothing | Budget::UpTo2Gb => {
            IdlePolicy { sleep_idle_seconds: Some(300), exit_after_idle: Some(Duration::from_secs(30 * 60)) }
        }
        Budget::KeepMainReady => IdlePolicy { sleep_idle_seconds: None, exit_after_idle: None },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPressureLevel {
    Normal,
    Warning,
    Critical,
}

/// The system's memory pressure, sampled every `interval`: the first level, then each change.
#[cfg(any(windows, target_os = "linux"))]
pub fn system_memory_pressure(interval: Duration) -> std::io::Result<BoxStream<'static, MemoryPressureLevel>> {
    let receiver = machine_probe::memory_pressure(interval)?;
    Ok(futures::stream::unfold(receiver, |mut receiver| async move {
        let level = match receiver.recv().await? {
            machine_probe::MemoryPressure::Normal => MemoryPressureLevel::Normal,
            machine_probe::MemoryPressure::Warning => MemoryPressureLevel::Warning,
            machine_probe::MemoryPressure::Critical => MemoryPressureLevel::Critical,
        };
        Some((level, receiver))
    })
    .boxed())
}

/// `MemoryPressureMonitor`: hands each level from the system's memory-pressure source to
/// `handler` until dropped.
pub struct MemoryPressureMonitor {
    task: tokio::task::JoinHandle<()>,
}

impl MemoryPressureMonitor {
    pub fn new(
        mut levels: BoxStream<'static, MemoryPressureLevel>,
        handler: impl Fn(MemoryPressureLevel) + Send + 'static,
    ) -> Self {
        Self {
            task: tokio::spawn(async move {
                while let Some(level) = levels.next().await {
                    handler(level);
                }
            }),
        }
    }
}

impl Drop for MemoryPressureMonitor {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `MachineProfile.current()`. Windows and Linux have no GPU core count or low-power mode, and
/// Windows no thermal state, which reads as nominal; the model's working set is the GPU's memory
/// when the probe reports one, else three quarters of RAM, as Metal reports for unified memory.
pub fn current_profile(probe: &dyn MachineProbe, on_device_model_available: bool) -> MachineProfile {
    let memory = probe.total_memory();
    MachineProfile {
        memory_bytes: memory,
        working_set_bytes: probe.gpu_memory().map_or(memory / 4 * 3, |gpu| gpu.min(memory)),
        chip: Chip::from_brand_string(&probe.cpu_brand().unwrap_or_default()),
        gpu_cores: None,
        power_source: if probe.on_battery() { PowerSource::Battery } else { PowerSource::Ac },
        low_power_mode: false,
        thermal_state: match probe.thermal_state() {
            None | Some(machine_probe::ThermalState::Nominal) => ThermalState::Nominal,
            Some(machine_probe::ThermalState::Fair) => ThermalState::Fair,
            Some(machine_probe::ThermalState::Serious) => ThermalState::Serious,
            Some(machine_probe::ThermalState::Critical) => ThermalState::Critical,
        },
        apple_intelligence_available: on_device_model_available,
    }
}

/// `LocalBrainView.machineLine`.
pub fn machine_line(profile: &MachineProfile) -> String {
    let memory = (profile.memory_bytes as f64 / (1u64 << 30) as f64).round() as i64;
    if profile.chip.generation <= 0 {
        return format!("This {}: {memory} GB", perry_core::machine::COMPUTER);
    }
    let kind = match profile.chip.kind {
        ChipKind::Base => "",
        ChipKind::Pro => " Pro",
        ChipKind::Max => " Max",
        ChipKind::Ultra => " Ultra",
    };
    format!("This {}: M{}{kind}, {memory} GB", perry_core::machine::COMPUTER, profile.chip.generation)
}

/// `LocalBrainView.isSmall`.
pub fn is_small(profile: &MachineProfile) -> bool {
    profile.memory_bytes <= 8 << 30
}

/// `LocalModelList.gigabytes`.
pub fn gigabytes(value: f64) -> String {
    if value < 10.0 { format!("{value:.1} GB") } else { format!("{:.0} GB", value.round()) }
}

/// `LocalModelList.machineLine`.
pub fn machine_line_with_disk(profile: &MachineProfile, free_gb: f64) -> String {
    format!("{} memory, {} free on disk.", machine_line(profile), gigabytes(free_gb))
}

/// `ByteCountFormatter` with its default file count style, as in the en-US locale.
pub fn byte_count(bytes: i64) -> String {
    let value = bytes.unsigned_abs() as f64;
    let sign = if bytes < 0 { "-" } else { "" };
    if bytes == 0 {
        return "Zero KB".into();
    }
    if value < 1000.0 {
        return format!("{sign}{value} byte{}", if value == 1.0 { "" } else { "s" });
    }
    let units = [("KB", 0usize), ("MB", 1), ("GB", 2), ("TB", 2), ("PB", 2)];
    let mut scaled = value / 1000.0;
    let mut index = 0;
    while index + 1 < units.len() && scaled.round() >= 1000.0 {
        scaled /= 1000.0;
        index += 1;
    }
    let (unit, digits) = units[index];
    let text = format!("{scaled:.digits$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text };
    format!("{sign}{text} {unit}")
}

/// Where the brain's engine comes from.
pub enum EngineSource {
    Ready(LocalEngine),
    /// Not installed yet: setup downloads it, then runs it from `runtime`.
    Download {
        installer: Box<RuntimeInstaller>,
        runtime: PathBuf,
    },
    Missing,
}

struct Inner {
    engine: Mutex<Option<LocalEngine>>,
    installer: Option<(RuntimeInstaller, PathBuf)>,
    downloader: ModelDownloader,
    models_directory: PathBuf,
    bench_path: PathBuf,
    defaults: Arc<dyn Defaults>,
    phase: watch::Sender<LocalPhase>,
    pressure_monitor: Mutex<Option<MemoryPressureMonitor>>,
}

#[derive(Clone)]
pub struct LocalBrain {
    inner: Arc<Inner>,
}

impl LocalBrain {
    pub fn new(
        engine: Option<LocalEngine>,
        downloader: ModelDownloader,
        models_directory: impl Into<PathBuf>,
        bench_path: impl Into<PathBuf>,
        defaults: Arc<dyn Defaults>,
    ) -> Self {
        let source = engine.map_or(EngineSource::Missing, EngineSource::Ready);
        Self::with_source(source, downloader, models_directory, bench_path, defaults)
    }

    pub fn with_source(
        source: EngineSource,
        downloader: ModelDownloader,
        models_directory: impl Into<PathBuf>,
        bench_path: impl Into<PathBuf>,
        defaults: Arc<dyn Defaults>,
    ) -> Self {
        let (engine, installer) = match source {
            EngineSource::Ready(engine) => (Some(engine), None),
            EngineSource::Download { installer, runtime } => (None, Some((*installer, runtime))),
            EngineSource::Missing => (None, None),
        };
        let brain = Self {
            inner: Arc::new(Inner {
                engine: Mutex::new(engine),
                installer,
                downloader,
                models_directory: models_directory.into(),
                bench_path: bench_path.into(),
                defaults,
                phase: watch::channel(LocalPhase::NotSetUp).0,
                pressure_monitor: Mutex::new(None),
            }),
        };
        let engine_to_fetch = brain.engine().is_none() && brain.inner.installer.is_some();
        if brain.installed().is_some() && !engine_to_fetch {
            brain.inner.phase.send_replace(LocalPhase::Ready);
        }
        brain
    }

    pub fn phase(&self) -> LocalPhase {
        self.inner.phase.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<LocalPhase> {
        self.inner.phase.subscribe()
    }

    pub fn engine(&self) -> Option<LocalEngine> {
        self.inner.engine.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn bench_path(&self) -> &Path {
        &self.inner.bench_path
    }

    pub fn installed(&self) -> Option<ModelRung> {
        let preferred = preferences::LOCAL_MODEL.get(self.inner.defaults.as_ref());
        let lineup = ModelFit::lineup();
        let first = lineup.iter().filter(|rung| Some(rung.id()) == preferred);
        first.chain(lineup.iter()).find(|rung| self.model(rung).is_some()).cloned()
    }

    pub fn model(&self, rung: &ModelRung) -> Option<Model> {
        let directory = self.inner.models_directory.join(rung.id());
        let paths: Vec<PathBuf> = rung.files.iter().map(|file| directory.join(file)).collect();
        if !paths.iter().all(|path| path.exists()) {
            return None;
        }
        Some(Model::new(paths[0].clone(), paths.get(1).cloned()))
    }

    pub fn substitute(&self, rung: &ModelRung) -> Option<ModelRung> {
        if self.model(rung).is_none() { self.installed() } else { None }
    }

    pub async fn endpoint(&self) -> Result<Endpoint, BrainError> {
        let Some(engine) = self.engine() else { return Err(LocalBrainError::NoEngine.into()) };
        let Some(model) = self.installed().and_then(|rung| self.model(&rung)) else {
            return Err(LocalBrainError::NotInstalled.into());
        };
        let budget = Budget::from_raw(&preferences::LOCAL_MEMORY_BUDGET.get(self.inner.defaults.as_ref()))
            .unwrap_or(Budget::Nothing);
        let policy = idle_policy(budget);
        engine
            .start(Lane::Interactive, model, policy.sleep_idle_seconds, policy.exit_after_idle)
            .await
            .map_err(|error| BrainError::other(error.to_string()))
    }

    /// `LocalBrain.bundledEngine`: the server in Perry's resources, when it is there and runnable.
    pub fn bundled_engine(resources: &Path, storage: &Path) -> Option<LocalEngine> {
        let binary = resources.join("LocalEngine").join(engine::binary_name());
        is_executable_file(&binary).then(|| LocalEngine::new(binary, storage.join("LocalEngine")))
    }

    /// The engine Perry downloaded into `storage`, else one in `resources`, else the pinned
    /// build for this system to download at setup. Never a server found on `PATH`.
    pub fn find_engine(resources: Option<&Path>, storage: &Path, downloader: ModelDownloader) -> EngineSource {
        let runtime = storage.join("LocalEngine");
        let installer = RuntimeInstaller::engine(storage, downloader);
        if let Some(binary) = installer.as_ref().and_then(RuntimeInstaller::installed) {
            return EngineSource::Ready(LocalEngine::new(binary, runtime));
        }
        if let Some(engine) = resources.and_then(|resources| Self::bundled_engine(resources, storage)) {
            return EngineSource::Ready(engine);
        }
        installer.map_or(EngineSource::Missing, |installer| EngineSource::Download {
            installer: Box::new(installer),
            runtime,
        })
    }

    pub fn has_engine(&self) -> bool {
        self.engine().is_some()
    }

    pub fn free_disk_bytes(&self, free_space: &FreeSpace) -> i64 {
        let volume = self.inner.models_directory.parent().unwrap_or(&self.inner.models_directory);
        free_space(volume).unwrap_or(0)
    }

    pub fn offers(&self, profile: &MachineProfile, free_space: &FreeSpace) -> Vec<ModelOffer> {
        ModelFit::offers(profile, self.free_disk_bytes(free_space))
    }

    pub fn chosen(&self, offers: &[ModelOffer]) -> Option<ModelOffer> {
        let preferred = preferences::LOCAL_MODEL.get(self.inner.defaults.as_ref());
        offers
            .iter()
            .find(|offer| Some(offer.rung.id()) == preferred && offer.blocker.is_none())
            .cloned()
            .or_else(|| ModelFit::recommended(offers))
    }

    pub fn choose(&self, offer: &ModelOffer) {
        preferences::LOCAL_MODEL.set(self.inner.defaults.as_ref(), Some(offer.rung.id()));
        self.inner.phase.send_modify(|_| {});
    }

    fn weak_endpoint(&self) -> impl Fn() -> futures::future::BoxFuture<'static, Result<Endpoint, BrainError>> + use<> {
        let brain: Weak<Inner> = Arc::downgrade(&self.inner);
        move || {
            let brain = brain.upgrade().map(|inner| LocalBrain { inner });
            Box::pin(async move {
                match brain {
                    Some(brain) => brain.endpoint().await,
                    None => Err(LocalBrainError::NoEngine.into()),
                }
            })
        }
    }

    pub fn provider(&self) -> Option<LocalEngineProvider> {
        self.engine()?;
        let rung = self.installed()?;
        Some(LocalEngineProvider::new(&rung, Arc::new(self.weak_endpoint())))
    }

    /// `LocalBrain.clicker`: the grounder that finds a described control on a screenshot.
    pub fn clicker(&self) -> ClickGrounder {
        let endpoint = self.weak_endpoint();
        ClickGrounder::new(
            Arc::new(move || {
                let live = endpoint();
                Box::pin(async move {
                    let live = live.await?;
                    Ok(click_grounder::Endpoint { base_url: live.base_url, api_key: Some(live.api_key) })
                })
            }),
            None,
        )
    }

    pub fn start_watching_memory_pressure(&self, levels: BoxStream<'static, MemoryPressureLevel>) {
        let mut monitor = self.inner.pressure_monitor.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if monitor.is_some() {
            return;
        }
        let brain: Weak<Inner> = Arc::downgrade(&self.inner);
        *monitor = Some(MemoryPressureMonitor::new(levels, move |level| {
            if let Some(inner) = brain.upgrade() {
                LocalBrain { inner }.memory_pressure(level);
            }
        }));
    }

    pub fn memory_pressure(&self, level: MemoryPressureLevel) {
        if level == MemoryPressureLevel::Normal {
            return;
        }
        if let Some(engine) = self.engine() {
            engine.memory_pressure();
        }
    }

    pub async fn set_up(&self, rung: &ModelRung) {
        let fetch_engine = match (self.engine(), &self.inner.installer) {
            (Some(_), _) => None,
            (None, Some((installer, runtime))) => Some((installer.clone(), runtime.clone())),
            (None, None) => {
                self.inner.phase.send_replace(LocalPhase::Failed {
                    message: format!(
                        "This copy of Perry can’t run a brain on this {} yet, so nothing was downloaded.",
                        perry_core::machine::COMPUTER
                    ),
                });
                return;
            }
        };
        let inner = self.inner.clone();
        let directory = self.inner.models_directory.join(rung.id());
        let repo = rung.repo.clone();
        let paths = rung.files.clone();
        let task = tokio::spawn(async move {
            let phase = inner.phase.clone();
            let files = inner.downloader.files(&repo, "main", &paths).await?;
            let model_total: i64 = files.iter().map(|file| file.size).sum();
            phase.send_replace(LocalPhase::Downloading { received: 0, total: model_total });
            let last_percent = Arc::new(AtomicI64::new(-1));
            let report = {
                let (phase, last_percent) = (phase.clone(), last_percent.clone());
                move |received: i64, total: i64| {
                    let percent = if total > 0 { received * 100 / total } else { 0 };
                    if last_percent.swap(percent, Ordering::SeqCst) != percent {
                        phase.send_replace(LocalPhase::Downloading { received, total });
                    }
                }
            };
            let mut engine_bytes = 0;
            if let Some((installer, runtime)) = fetch_engine {
                let engine_total = AtomicI64::new(0);
                let binary = installer
                    .install(|received, total| {
                        engine_total.store(total, Ordering::SeqCst);
                        report(received, total + model_total);
                    })
                    .await?;
                engine_bytes = engine_total.load(Ordering::SeqCst);
                *inner.engine.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some(LocalEngine::new(binary, runtime));
            }
            inner
                .downloader
                .download(
                    &files,
                    &directory,
                    Arc::new(move |received, total| report(engine_bytes + received, engine_bytes + total)),
                )
                .await?;
            Ok::<_, SetupError>(())
        });
        let result = task.await.unwrap_or_else(|error| Err(DownloadError::Failed(error.to_string()).into()));
        self.inner.phase.send_replace(match result {
            Ok(()) => LocalPhase::Ready,
            Err(SetupError::Model(DownloadError::NotEnoughSpace { needed, available })) => LocalPhase::Failed {
                message: format!("This needs {} free and the disk has {}.", byte_count(needed), byte_count(available)),
            },
            Err(SetupError::Model(_)) => {
                LocalPhase::Failed { message: "The download stopped. Choose Download to resume.".into() }
            }
            Err(SetupError::Engine(error)) => {
                LocalPhase::Failed { message: format!("{} Choose Download to try again.", error.message("engine")) }
            }
        });
    }
}

enum SetupError {
    Model(DownloadError),
    Engine(InstallError),
}

impl From<DownloadError> for SetupError {
    fn from(error: DownloadError) -> Self {
        Self::Model(error)
    }
}

impl From<InstallError> for SetupError {
    fn from(error: InstallError) -> Self {
        Self::Engine(error)
    }
}
