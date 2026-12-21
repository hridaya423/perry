mod agent_support;

use std::sync::Arc;
use std::time::Duration;

use agent_support::{FIXTURE_APP, fake_workers, granted};
use perry_brain::cancel;
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, joined_text};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::{PerryToolHost, ToolContext, ToolExecutor};
use perry_drivers::ScreenWorker;
use perry_drivers::testing::FakeScreenWorker;
use perry_engine::agent::observations::AgentObservationStore;
use perry_engine::agent::tools::screen::ScreenTools;
use perry_engine::agent::tools::ui::{OnActuation, UiTools};
use perry_engine::agent::worker_context::ToolWorkerContext;
use perry_engine::agent::worker_lease::ForegroundWorkerLease;
use perry_engine::agent::worker_lease::testing::FakeScreenWorkers;
use perry_platform::image_codec::RustImageCodec;
use perry_platform::testing::clipboard::MemoryClipboard;
use perry_platform::testing::workspace::MemoryWorkspace;
use tokio::sync::Semaphore;

struct Fixture {
    workers: Arc<FakeScreenWorkers>,
    host: Arc<PerryToolHost>,
    context: ToolContext,
}

fn fixture(gate: Option<Arc<Semaphore>>, on_actuation: Option<OnActuation>) -> Fixture {
    let workers = fake_workers(FakeScreenWorker { gate, ..FakeScreenWorker::default() });
    let lease = Arc::new(ForegroundWorkerLease::default());
    let context = ToolContext::new(ToolSurface::Agent);
    let worker: Arc<dyn ScreenWorker> = workers.worker.clone();
    lease.set(Some(worker), context.run_id);
    let worker_context = ToolWorkerContext {
        workers: workers.clone(),
        lease: Some(lease),
        observations: Arc::new(AgentObservationStore::default()),
        permissions: granted(),
    };
    let mut executors: Vec<Arc<dyn ToolExecutor>> = ScreenTools {
        worker: worker_context.clone(),
        skills: None,
        codec: Arc::new(RustImageCodec),
        clipboard: Arc::new(MemoryClipboard::default()),
    }
    .executors();
    executors.extend(
        UiTools {
            worker: worker_context,
            workspace: Arc::new(MemoryWorkspace::default()),
            codec: Arc::new(RustImageCodec),
            on_actuation,
            locate: None,
        }
        .executors(),
    );
    Fixture { workers, host: Arc::new(PerryToolHost::new(executors)), context }
}

fn steps(count: usize) -> JsonValue {
    let step = JsonValue::object([("action", JsonValue::string("key")), ("key", JsonValue::string("Return"))]);
    JsonValue::object([("steps", JsonValue::Array(vec![step; count]))])
}

async fn observe(fixture: &Fixture) {
    let call =
        ToolCall::new("observe", "screen.observe", JsonValue::object([("bundleID", JsonValue::string(FIXTURE_APP))]));
    let observed = fixture.host.handle(call, fixture.context.clone()).await;
    assert!(!observed.is_error, "{observed:?}");
}

fn presses(fixture: &Fixture) -> usize {
    fixture.workers.worker.executed.lock().unwrap().len()
}

#[tokio::test]
async fn test_stopping_mid_batch_runs_no_further_steps() {
    let gate = Arc::new(Semaphore::new(1));
    let fixture = fixture(Some(gate.clone()), None);
    observe(&fixture).await;
    let (host, context) = (fixture.host.clone(), fixture.context.clone());
    let batch = cancel::spawn(async move { host.handle(ToolCall::new("steps", "ui.steps", steps(3)), context).await });
    for _ in 0..300 {
        if presses(&fixture) > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(presses(&fixture), 1);
    batch.cancel();
    let result = tokio::time::timeout(Duration::from_secs(5), batch.join())
        .await
        .expect("Stop ends the step in flight")
        .expect("the batch finishes");
    assert!(result.is_error, "{result:?}");
    gate.add_permits(10);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(presses(&fixture), 1);
}

#[tokio::test]
async fn test_pointer_steps_stop_when_the_target_app_is_not_in_front() {
    let on_actuation: OnActuation = Arc::new(|_, _| {});
    let fixture = fixture(None, Some(on_actuation));
    observe(&fixture).await;
    let result = fixture.host.handle(ToolCall::new("steps", "ui.steps", steps(2)), fixture.context.clone()).await;
    assert!(result.is_error);
    let text = joined_text(&result.content);
    assert!(text.contains("The app I was using is no longer in front, so I stopped."), "{text}");
    assert_eq!(presses(&fixture), 0);
}

#[tokio::test]
async fn test_a_stopped_batch_starts_no_step() {
    let fixture = fixture(None, None);
    observe(&fixture).await;
    let (host, context) = (fixture.host.clone(), fixture.context.clone());
    let token = cancel::CancelToken::new();
    token.cancel();
    let result = token.scope(host.handle(ToolCall::new("steps", "ui.steps", steps(3)), context)).await;
    assert!(result.is_error, "{result:?}");
    assert_eq!(presses(&fixture), 0);
}

#[test]
fn observing_tools_are_read_only_and_acting_tools_are_not() {
    let fixture = fixture(None, None);
    let mut observing = Vec::new();
    for name in ["screen.observe", "screen.desktop", "screen.zoom", "clipboard.read"] {
        let spec = fixture.host.spec(name).unwrap_or_else(|| panic!("{name} is registered"));
        if spec.read_only {
            observing.push(name);
        }
    }
    assert_eq!(observing, ["screen.observe", "screen.desktop", "screen.zoom", "clipboard.read"]);
    let acting: Vec<String> = fixture
        .host
        .specs(ToolSurface::Agent)
        .into_iter()
        .filter(|spec| spec.name.starts_with("ui.") && spec.read_only)
        .map(|spec| spec.name.clone())
        .collect();
    assert!(acting.is_empty(), "ui tools change the screen: {acting:?}");
}
