mod brain_support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use brain_support::{FakeProcess, SharedProcess};
use perry_engine::brain::local::engine::{
    DLL_NOT_FOUND, EngineError, Lane, LocalEngine, MISSING_RUNTIME, Model, find_free_port,
};
use perry_platform::child_process::{ChildProcess, OutputStream, SignalTarget, StopSignal};

fn model() -> Model {
    Model {
        weights: PathBuf::from("/models/main.gguf"),
        projector: Some(PathBuf::from("/models/mmproj.gguf")),
        draft: Some(PathBuf::from("/models/mtp.gguf")),
    }
}

#[derive(Default)]
struct Launches {
    arguments: Mutex<Vec<Vec<String>>>,
    processes: Mutex<Vec<Arc<FakeProcess>>>,
}

impl Launches {
    fn count(&self) -> usize {
        self.arguments.lock().unwrap().len()
    }

    fn terminations(&self, index: usize) -> usize {
        self.processes.lock().unwrap()[index].terminations()
    }
}

fn engine(directory: &Path, healthy: bool) -> (LocalEngine, Arc<Launches>) {
    let launches = Arc::new(Launches::default());
    let recorder = launches.clone();
    let engine = LocalEngine::with(
        "/bin/llama-server",
        directory,
        Arc::new(move |_, arguments| {
            recorder.arguments.lock().unwrap().push(arguments.to_vec());
            let process = Arc::new(FakeProcess::default());
            recorder.processes.lock().unwrap().push(process.clone());
            Ok(Box::new(SharedProcess(process)))
        }),
        Arc::new(move |_| Box::pin(async move { healthy })),
        Duration::from_millis(300),
        Arc::new(|| Some(51234)),
    );
    (engine, launches)
}

#[test]
fn test_each_lane_gets_its_own_sampling_and_thinking_flags_on_loopback_only() {
    let key = Path::new("/tmp/key");
    let model = model();
    let interactive = LocalEngine::arguments(Lane::Interactive, &model, 9, key, Some(300));
    assert!(interactive.join(" ").contains("--host 127.0.0.1 --port 9 --api-key-file /tmp/key"));
    assert!(
        interactive.join(" ").contains(
            r#"--chat-template-kwargs {"enable_thinking":false} --temp 0.7 --top-p 0.8 --top-k 20 --min-p 0"#
        )
    );
    assert!(interactive.join(" ").contains("--sleep-idle-seconds 300"));
    assert!(!interactive.contains(&"--reasoning-effort".to_owned()));

    let deep = LocalEngine::arguments(Lane::Deep { use_mtp: false }, &model, 9, key, None);
    assert!(deep.join(" ").contains("--reasoning-effort medium --reasoning-budget 4096"));
    assert!(deep.join(" ").contains("--temp 1.0 --top-p 0.95"));
    assert!(!deep.contains(&"--sleep-idle-seconds".to_owned()));
    assert!(!deep.contains(&"--spec-type".to_owned()));
    let mtp = LocalEngine::arguments(Lane::Deep { use_mtp: true }, &model, 9, key, None);
    assert!(mtp.join(" ").contains("--model-draft /models/mtp.gguf --spec-type draft-mtp --spec-draft-n-max 2"));
}

#[tokio::test]
async fn test_the_key_file_is_private_and_matches_the_endpoint_key() {
    let directory = brain_support::temp_dir();
    let (engine, launches) = engine(directory.path(), true);
    let endpoint = engine.start(Lane::Interactive, model(), Some(300), None).await.unwrap();
    let key_file = directory.path().join("api-key");
    assert!(perry_platform::private_file::is_owner_only(&key_file).unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(std::fs::read_to_string(&key_file).unwrap(), endpoint.api_key);
    assert_eq!(endpoint.api_key.chars().count(), 64);
    assert_eq!(endpoint.base_url.as_str(), "http://127.0.0.1:51234/v1");
    engine.stop();
    assert!(!key_file.exists());
    assert_eq!(launches.terminations(0), 1);
}

#[tokio::test]
async fn test_a_server_that_never_gets_healthy_is_stopped_and_reported() {
    let directory = brain_support::temp_dir();
    let (engine, launches) = engine(directory.path(), false);
    match engine.start(Lane::Interactive, model(), None, None).await {
        Ok(_) => panic!("An unhealthy server was accepted"),
        Err(error) => assert_eq!(error, EngineError::Unhealthy),
    }
    assert_eq!(launches.terminations(0), 1);
    assert!(engine.endpoint().is_none());
    assert!(!directory.path().join("api-key").exists());
}

struct ExitedProcess(i32);

impl ChildProcess for ExitedProcess {
    fn id(&self) -> u32 {
        0
    }
    fn group(&self) -> Option<u32> {
        None
    }
    fn take_stdout(&self) -> Option<OutputStream> {
        None
    }
    fn take_stderr(&self) -> Option<OutputStream> {
        None
    }
    fn try_wait(&self) -> std::io::Result<Option<i32>> {
        Ok(Some(self.0))
    }
    fn wait(&self) -> std::io::Result<i32> {
        Ok(self.0)
    }
    fn group_is_running(&self) -> bool {
        false
    }
    fn send(&self, _target: SignalTarget, _signal: StopSignal) -> std::io::Result<()> {
        Ok(())
    }
    fn target_exists(&self, _target: SignalTarget) -> bool {
        false
    }
}

async fn start_exited(code: i32) -> Result<perry_engine::brain::local::engine::Endpoint, EngineError> {
    let directory = brain_support::temp_dir();
    let engine = LocalEngine::with(
        "/bin/llama-server",
        directory.path(),
        Arc::new(move |_, _| Ok(Box::new(ExitedProcess(code)))),
        Arc::new(|_| Box::pin(async { false })),
        Duration::from_secs(5),
        Arc::new(|| Some(51234)),
    );
    engine.start(Lane::Interactive, model(), None, None).await
}

#[tokio::test]
async fn test_a_server_windows_cannot_load_names_the_missing_runtime() {
    assert_eq!(start_exited(DLL_NOT_FOUND).await.unwrap_err(), EngineError::Failed(MISSING_RUNTIME.into()));
    assert_eq!(start_exited(1).await.unwrap_err(), EngineError::Unhealthy);
}

#[tokio::test]
async fn test_the_same_lane_is_reused_and_another_lane_replaces_it() {
    let directory = brain_support::temp_dir();
    let (engine, launches) = engine(directory.path(), true);
    engine.start(Lane::Interactive, model(), None, None).await.unwrap();
    engine.start(Lane::Interactive, model(), None, None).await.unwrap();
    assert_eq!(launches.count(), 1);
    engine.start(Lane::Deep { use_mtp: false }, model(), None, None).await.unwrap();
    assert_eq!(launches.count(), 2);
    assert_eq!(launches.terminations(0), 1);
    engine.stop();
}

#[tokio::test]
async fn test_memory_pressure_and_idle_both_stop_the_server() {
    let directory = brain_support::temp_dir();
    let (engine, launches) = engine(directory.path(), true);
    engine.start(Lane::Interactive, model(), None, None).await.unwrap();
    engine.memory_pressure();
    assert_eq!(launches.terminations(0), 1);
    engine.start(Lane::Interactive, model(), None, Some(Duration::from_millis(100))).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(launches.terminations(1), 1);
    assert!(engine.endpoint().is_none());
}

#[tokio::test]
async fn test_callers_that_arrive_while_the_server_starts_share_one_launch() {
    let directory = brain_support::temp_dir();
    let (engine, launches) = engine(directory.path(), true);
    let (first, second) = tokio::join!(
        engine.start(Lane::Interactive, model(), None, None),
        engine.start(Lane::Interactive, model(), None, None)
    );
    assert_eq!(launches.count(), 1);
    assert_eq!(first.unwrap(), second.unwrap());
    engine.stop();
}

#[test]
fn test_a_free_loopback_port_is_found() {
    let port = find_free_port();
    assert!(port.is_some());
    assert!(port.unwrap_or(0) > 1023);
}

#[tokio::test]
async fn dropping_the_engine_stops_its_server() {
    let directory = brain_support::temp_dir();
    let (engine, launches) = engine(directory.path(), true);
    engine.start(Lane::Interactive, model(), None, None).await.unwrap();
    drop(engine);
    assert_eq!(launches.terminations(0), 1);
    assert!(!directory.path().join("api-key").exists());
}
