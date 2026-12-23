mod agent_support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use agent_support::granted;
use async_trait::async_trait;
use base64::Engine;
use futures::{FutureExt, StreamExt};
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::mcp::server::{McpBridge, socket_auth};
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelProvider, ModelRequest, ModelStopReason,
    ProviderId, ToolCall, ToolExecutionHandler, ToolSpec, joined_text,
};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::thread_store::{ThreadStore, TurnOutcome};
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::{PerryToolHost, ToolContext, ToolExecutor, ToolResult};
use perry_drivers::cua::client::CuaDriverClient;
use perry_drivers::cua::configuration::{CuaDriverConfiguration, EXECUTABLE_NAME};
use perry_drivers::models::screen::{BackgroundTaskResource, ScreenTargetHint, ScreenWorkerError, ScreenWorkerScope};
use perry_drivers::worker::ScreenWorkerService;
use perry_engine::agent::approval::Approver;
use perry_engine::agent::coordinator::{AgentCoordinator, ProviderSource, RunKind};
use perry_engine::agent::mcp_socket::{AppMcpBridge, McpSocketParts, PerryMcpSocket};
use perry_engine::agent::observations::AgentObservationStore;
use perry_engine::agent::tools::screen::ScreenTools;
use perry_engine::agent::tools::ui::UiTools;
use perry_engine::agent::worker_context::ToolWorkerContext;
use perry_engine::agent::worker_lease::{ForegroundWorkerLease, with_screen_worker, with_worker, worker_error};
use perry_engine::browser::devtools::{BrowserError, ChromeDevTools};
use perry_engine::browser::lane::BrowserLane;
use perry_engine::executor::MainActor;
use perry_platform::child_process::process_exists;
use perry_platform::image_codec::RustImageCodec;
use perry_platform::testing::clipboard::MemoryClipboard;
use perry_platform::testing::local_socket::MemoryLocalSocket;
use perry_platform::testing::workspace::MemoryWorkspace;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::Notify;
use uuid::Uuid;

struct Fixture {
    service: ScreenWorkerService,
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new(shared_target: bool) -> Self {
        let directory = tempfile::Builder::new().prefix("perry-workers-").tempdir().unwrap();
        let fake = Path::new(env!("CARGO_BIN_EXE_perry-engine-cua-fake"));
        let executable = directory.path().join(EXECUTABLE_NAME);
        place_fake(fake, &executable);
        for (name, contents) in [("workers", ""), ("window-id", "1001"), ("window-title", "Fixture")] {
            std::fs::write(directory.path().join(name), contents).unwrap();
        }
        if shared_target {
            std::fs::write(directory.path().join("shared-target"), "").unwrap();
        }
        let finder = directory.path().join("finder");
        let shared = directory.path().join("shared-target");
        let mut configuration = CuaDriverConfiguration::new(
            executable,
            directory.path().join("capabilities.yaml"),
            "dev.perry.PerryTests",
        );
        configuration.bundle_identifier = Some(Arc::new(move |pid| {
            Some(if finder.exists() {
                "com.apple.finder".to_owned()
            } else if shared.exists() {
                "fixture.shared".to_owned()
            } else {
                format!("fixture.{pid}")
            })
        }));
        let service = ScreenWorkerService::new(Arc::new(move |options| {
            CuaDriverClient::new(Some(configuration.clone()), options)
        }));
        Self { service, directory }
    }

    fn path(&self) -> &Path {
        self.directory.path()
    }

    fn marker(&self, name: &str) {
        std::fs::write(self.path().join(name), "").unwrap();
    }

    fn request_files(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.path())
            .unwrap()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("requests-")))
            .collect()
    }

    fn requests(&self) -> String {
        self.request_files().iter().map(|path| std::fs::read_to_string(path).unwrap()).collect()
    }

    async fn assert_drivers_exited_after_shutdown(self) {
        self.service.shutdown().await.unwrap();
        self.assert_drivers_exited().await;
    }

    async fn teardown(self) {
        self.service.shutdown().await.unwrap();
        self.assert_drivers_exited().await;
    }

    async fn assert_drivers_exited(&self) {
        for entry in std::fs::read_dir(self.path()).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            let Some(pid) = name.strip_prefix("pid-") else { continue };
            let pid: u32 = pid.parse().unwrap();
            assert!(pid > 1 && pid != std::process::id());
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            while process_exists(pid) && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let state = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
            let state = state.lines().find(|line| line.starts_with("State")).unwrap_or_default().to_owned();
            assert!(!process_exists(pid), "driver process {pid} outlived shutdown ({state}); {}", self.requests());
        }
    }
}

/// The arguments of every `tools/call` of `tool` in the driver logs, in order.
fn calls(requests: &str, tool: &str) -> Vec<serde_json::Value> {
    requests
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|request| request.pointer("/params/name").and_then(serde_json::Value::as_str) == Some(tool))
        .map(|request| request.pointer("/params/arguments").cloned().unwrap_or_default())
        .collect()
}

fn text(argument: &serde_json::Value, key: &str) -> Option<String> {
    argument.get(key).and_then(serde_json::Value::as_str).map(str::to_owned)
}

fn host(
    service: &ScreenWorkerService,
    lease: Option<Arc<ForegroundWorkerLease>>,
    observations: Arc<AgentObservationStore>,
) -> Arc<PerryToolHost> {
    host_with(service, lease, observations, true)
}

fn host_with(
    service: &ScreenWorkerService,
    lease: Option<Arc<ForegroundWorkerLease>>,
    observations: Arc<AgentObservationStore>,
    ui: bool,
) -> Arc<PerryToolHost> {
    let worker = ToolWorkerContext { workers: Arc::new(service.clone()), lease, observations, permissions: granted() };
    let mut executors: Vec<Arc<dyn ToolExecutor>> = ScreenTools {
        worker: worker.clone(),
        skills: None,
        codec: Arc::new(RustImageCodec),
        clipboard: Arc::new(MemoryClipboard::default()),
    }
    .executors();
    if ui {
        executors.extend(
            UiTools {
                worker,
                workspace: Arc::new(MemoryWorkspace::default()),
                codec: Arc::new(RustImageCodec),
                on_actuation: None,
                locate: None,
            }
            .executors(),
        );
    }
    Arc::new(PerryToolHost::new(executors))
}

fn call(id: &str, name: &str, arguments: serde_json::Value) -> ToolCall {
    ToolCall::new(id, name, JsonValue::from_serde(arguments))
}

async fn handle(
    host: &PerryToolHost,
    id: &str,
    name: &str,
    arguments: serde_json::Value,
    context: &ToolContext,
) -> ToolResult {
    host.handle(call(id, name, arguments), context.clone()).await
}

fn summary(result: &ToolResult) -> JsonValue {
    let Some(ModelContentPart::Text(text)) = result.content.first() else {
        panic!("missing observation index: {result:?}")
    };
    JsonValue::parse_str(text).unwrap()
}

fn first_element(result: &ToolResult) -> String {
    summary(result)
        .get("elements")
        .and_then(JsonValue::as_array)
        .and_then(|elements| elements.first())
        .and_then(|element| element.get("id"))
        .and_then(JsonValue::as_str)
        .unwrap()
        .to_owned()
}

async fn in_foreground_run<F, Fut>(
    fixture: &Fixture,
    lease: &Arc<ForegroundWorkerLease>,
    context: &ToolContext,
    body: F,
) where
    F: FnOnce() -> Fut,
    Fut: Future<Output = ()>,
{
    let run_id = context.run_id;
    with_worker(&fixture.service, ScreenWorkerScope::Foreground, BTreeSet::new(), |worker| async move {
        lease.set(Some(worker), run_id);
        body().await;
        lease.set(None, run_id);
        Ok::<_, BrainError>(())
    })
    .await
    .unwrap();
}

fn agent_context() -> ToolContext {
    ToolContext::new(ToolSurface::Agent)
}

const SHARED: &str = "fixture.shared";

#[tokio::test(flavor = "multi_thread")]
async fn test_point_clicks_are_screenshot_pixels_and_reach_the_driver_as_screen_points() {
    let fixture = Fixture::new(true);
    std::fs::write(fixture.path().join("window-origin"), "100,50").unwrap();
    let retina = base64::engine::general_purpose::STANDARD.encode(agent_support::png(1600, 1200));
    std::fs::write(fixture.path().join("image.b64"), retina).unwrap();
    let lease = Arc::new(ForegroundWorkerLease::default());
    let host = host(&fixture.service, Some(lease.clone()), Arc::default());
    let context = agent_context();
    in_foreground_run(&fixture, &lease, &context, || async {
        handle(&host, "observe", "screen.observe", serde_json::json!({"bundleID": SHARED}), &context).await;
        let result = handle(&host, "click", "ui.click", serde_json::json!({"x": 98, "y": 98}), &context).await;
        assert!(!result.is_error, "{result:?}");
    })
    .await;
    let requests = fixture.requests();
    let click = calls(&requests, "click").pop().unwrap_or_else(|| panic!("{requests}"));
    let coordinate = |key: &str| click.get(key).and_then(serde_json::Value::as_f64).unwrap_or(f64::NAN);
    assert!((coordinate("x") - 100.0).abs() < 0.01 && (coordinate("y") - 100.0).abs() < 0.01, "{click} in {requests}");
    assert!(click.get("element_token").is_none(), "{requests}");
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_type_without_target_goes_to_the_focused_field() {
    let fixture = Fixture::new(true);
    let lease = Arc::new(ForegroundWorkerLease::default());
    let host = host(&fixture.service, Some(lease.clone()), Arc::default());
    let context = agent_context();
    in_foreground_run(&fixture, &lease, &context, || async {
        handle(&host, "observe", "screen.observe", serde_json::json!({"bundleID": SHARED}), &context).await;
        let unconfirmed = handle(
            &host,
            "unconfirmed",
            "ui.type",
            serde_json::json!({"bundleID": SHARED, "text": "unconfirmed"}),
            &context,
        )
        .await;
        assert!(!unconfirmed.is_error, "{unconfirmed:?}");
        let result =
            handle(&host, "type", "ui.type", serde_json::json!({"bundleID": SHARED, "text": "cedar-a.txt"}), &context)
                .await;
        assert!(!result.is_error, "{result:?}");
    })
    .await;
    let requests = fixture.requests();
    let typed = calls(&requests, "type_text");
    assert_eq!(typed.iter().filter_map(|call| text(call, "text")).collect::<Vec<_>>(), ["unconfirmed", "cedar-a.txt"]);
    for call in &typed {
        assert!(
            call.get("element_token").is_none() && call.get("x").is_none() && call.get("y").is_none(),
            "text goes only to the focused field, with no element or point: {call}"
        );
    }
    assert!(calls(&requests, "click").is_empty(), "{requests}");
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_fields_without_press_are_clicked_by_reference_and_show_their_value() {
    let fixture = Fixture::new(false);
    fixture.marker("finder");
    let lease = Arc::new(ForegroundWorkerLease::default());
    let host = host(&fixture.service, Some(lease.clone()), Arc::default());
    let context = agent_context();
    in_foreground_run(&fixture, &lease, &context, || async {
        let observed =
            handle(&host, "observe", "screen.observe", serde_json::json!({"bundleID": "com.apple.finder"}), &context)
                .await;
        assert!(!observed.is_error, "{observed:?}");
        let text = joined_text(&observed.content);
        assert!(text.contains(r#""value":"draft-a.txt""#), "{text}");
        let field = handle(&host, "field", "ui.click", serde_json::json!({"elementID": "e2"}), &context).await;
        assert!(!field.is_error, "{field:?}");
        let button = handle(&host, "button", "ui.click", serde_json::json!({"elementID": "v2e1"}), &context).await;
        assert!(!button.is_error, "{button:?}");
    })
    .await;
    let requests = fixture.requests();
    let clicks = calls(&requests, "click");
    assert_eq!(clicks.iter().filter_map(|call| text(call, "element_token")).collect::<Vec<_>>(), ["s2", "s1"], "{requests}");
    assert!(clicks.iter().all(|call| call.get("x").is_none() && call.get("y").is_none()), "{requests}");
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_set_value_replaces_the_whole_value_through_the_driver() {
    let fixture = Fixture::new(true);
    let lease = Arc::new(ForegroundWorkerLease::default());
    let host = host(&fixture.service, Some(lease.clone()), Arc::default());
    let context = agent_context();
    in_foreground_run(&fixture, &lease, &context, || async {
        handle(&host, "observe", "screen.observe", serde_json::json!({"bundleID": SHARED}), &context).await;
        let set = handle(
            &host,
            "set",
            "ui.setValue",
            serde_json::json!({"elementID": "e1", "value": "cedar-a.txt"}),
            &context,
        )
        .await;
        assert!(!set.is_error, "{set:?}");
    })
    .await;
    let requests = fixture.requests();
    let set = calls(&requests, "set_value").pop().unwrap_or_else(|| panic!("{requests}"));
    assert_eq!(text(&set, "element_token").as_deref(), Some("s1"));
    assert_eq!(text(&set, "value").as_deref(), Some("cedar-a.txt"));
    assert!(set.get("delivery_mode").is_none(), "{requests}");
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_dropped_action_is_reported_and_the_run_carries_on_with_a_respawned_driver() {
    let fixture = Fixture::new(true);
    fixture.marker("die-on-set");
    fixture.marker("stable-app");
    let lease = Arc::new(ForegroundWorkerLease::default());
    let host = host(&fixture.service, Some(lease.clone()), Arc::default());
    let context = agent_context();
    in_foreground_run(&fixture, &lease, &context, || async {
        handle(&host, "observe", "screen.observe", serde_json::json!({"bundleID": SHARED}), &context).await;
        let dropped =
            handle(&host, "set", "ui.setValue", serde_json::json!({"elementID": "e1", "value": "cedar"}), &context)
                .await;
        assert!(dropped.is_error);
        assert!(format!("{dropped:?}").contains("didn’t answer in time"), "{dropped:?}");
        let again =
            handle(&host, "observe2", "screen.observe", serde_json::json!({"bundleID": SHARED}), &context).await;
        assert!(!again.is_error, "{again:?}");
        let retried =
            handle(&host, "set2", "ui.setValue", serde_json::json!({"elementID": "v2e1", "value": "cedar"}), &context)
                .await;
        assert!(!retried.is_error, "{retried:?}");
    })
    .await;
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_foreground_steps_run_one_at_a_time_so_the_pointer_can_follow() {
    let fixture = Fixture::new(true);
    let lease = Arc::new(ForegroundWorkerLease::default());
    let host = host(&fixture.service, Some(lease.clone()), Arc::default());
    let context = agent_context();
    in_foreground_run(&fixture, &lease, &context, || async {
        handle(&host, "observe", "screen.observe", serde_json::json!({"bundleID": SHARED}), &context).await;
        let steps =
            serde_json::json!({"steps": [{"action": "click", "elementID": "e1"}, {"action": "key", "key": "Return"}]});
        let result = handle(&host, "steps", "ui.steps", steps, &context).await;
        assert!(!result.is_error, "{result:?}");
    })
    .await;
    let requests = fixture.requests();
    assert_eq!(calls(&requests, "click").len(), 1, "{requests}");
    assert_eq!(calls(&requests, "press_key").first().and_then(|call| text(call, "key")).as_deref(), Some("return"), "{requests}");
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_unattended_steps_run_in_order() {
    let fixture = Fixture::new(true);
    let lease = Arc::new(ForegroundWorkerLease::default());
    let host = host(&fixture.service, Some(lease.clone()), Arc::default());
    let context = ToolContext { unattended: true, ..agent_context() };
    in_foreground_run(&fixture, &lease, &context, || async {
        handle(&host, "observe", "screen.observe", serde_json::json!({"bundleID": SHARED}), &context).await;
        let steps = serde_json::json!({"steps": [
            {"action": "click", "elementID": "e1"},
            {"action": "key", "key": "Return"},
            {"action": "type", "text": "cedar"},
        ]});
        let batch = handle(&host, "steps", "ui.steps", steps, &context).await;
        assert!(!batch.is_error, "{batch:?}");
        let unknown = handle(
            &host,
            "bad",
            "ui.steps",
            serde_json::json!({"steps": [{"action": "click", "elementID": "e99"}]}),
            &context,
        )
        .await;
        assert!(unknown.is_error);
    })
    .await;
    let requests = fixture.requests();
    let batches = calls(&requests, "run_steps");
    assert_eq!(batches.len(), 1, "an unattended batch is one run_steps call: {requests}");
    let steps = batches[0].get("steps").and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
    let tool = |step: &serde_json::Value| text(step, "tool");
    let argument = |step: &serde_json::Value, key: &str| step.get("args").and_then(|args| text(args, key));
    assert_eq!(
        steps.iter().filter_map(tool).collect::<Vec<_>>(),
        ["click", "press_key", "type_text"],
        "{requests}"
    );
    assert_eq!(argument(&steps[0], "element_token").as_deref(), Some("s1"));
    assert_eq!(argument(&steps[1], "key").as_deref(), Some("return"));
    assert_eq!(argument(&steps[2], "text").as_deref(), Some("cedar"));
    assert!(calls(&requests, "click").is_empty() && calls(&requests, "type_text").is_empty(), "{requests}");
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_unrelated_tool_run_cannot_borrow_foreground_worker() {
    let fixture = Fixture::new(false);
    let lease = Arc::new(ForegroundWorkerLease::default());
    let permissions = granted();
    let (service, lease, permissions) = (&fixture.service, &lease, &permissions);
    with_worker(service, ScreenWorkerScope::Foreground, BTreeSet::new(), |foreground| async move {
        let run_id = Uuid::new_v4();
        lease.set(Some(foreground.clone()), run_id);
        let original = foreground.capture(None, true).await.unwrap();
        let owned = with_screen_worker(
            service,
            Some(lease.as_ref()),
            permissions.as_ref(),
            run_id,
            BTreeSet::new(),
            |worker| async move { worker.capture(None, true).await.map_err(worker_error) },
        )
        .await
        .unwrap();
        assert_eq!(owned.target.process_id, original.target.process_id);
        let unrelated = with_screen_worker(
            service,
            Some(lease.as_ref()),
            permissions.as_ref(),
            Uuid::new_v4(),
            BTreeSet::new(),
            |worker| async move { worker.capture(None, true).await.map_err(worker_error) },
        )
        .await
        .unwrap();
        assert_ne!(unrelated.target.process_id, original.target.process_id);
        lease.set(None, run_id);
        Ok::<_, BrainError>(())
    })
    .await
    .unwrap();
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_another_run_cannot_bypass_application_lock_through_foreground_lease() {
    let fixture = Fixture::new(true);
    let lease = Arc::new(ForegroundWorkerLease::default());
    let permissions = granted();
    let application = BTreeSet::from([BackgroundTaskResource::Application(SHARED.into())]);
    let (service, lease, permissions, claimed) = (&fixture.service, &lease, &permissions, &application);
    with_worker(service, ScreenWorkerScope::Foreground, application.clone(), |foreground| async move {
        let run_id = Uuid::new_v4();
        lease.set(Some(foreground), run_id);
        let bypass = with_screen_worker(
            service,
            Some(lease.as_ref()),
            permissions.as_ref(),
            Uuid::new_v4(),
            claimed.clone(),
            |worker| async move { worker.capture(None, true).await.map_err(worker_error) },
        )
        .await;
        lease.set(None, run_id);
        let error = bypass.expect_err("an unrelated run bypassed the application's resource lock");
        assert_eq!(error.to_string(), worker_error(ScreenWorkerError::ResourceBusy).to_string());
        Ok::<_, BrainError>(())
    })
    .await
    .unwrap();
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_screen_observation_returns_pixels_and_index_from_the_same_capture() {
    let fixture = Fixture::new(true);
    let observations = Arc::new(AgentObservationStore::default());
    let host = host_with(&fixture.service, None, observations.clone(), false);
    let context = ToolContext { thread_id: Some("screen-test".into()), ..agent_context() };
    let result = handle(&host, "capture", "screen.observe", serde_json::json!({"bundleID": SHARED}), &context).await;
    assert!(!result.is_error, "{result:?}");
    assert_eq!(result.call_id, "capture");
    assert!(result.content.contains(&ModelContentPart::Image { data: vec![1, 2], mime_type: "image/png".into() }));
    let summary = summary(&result);
    assert_eq!(summary.get("app").and_then(JsonValue::as_str), Some(SHARED));
    let first =
        summary.get("elements").and_then(JsonValue::as_array).and_then(|elements| elements.first().cloned()).unwrap();
    assert_eq!(first.get("label").and_then(JsonValue::as_str), Some("Save"));
    assert_eq!(observations.snapshot(context.run_id).and_then(|snapshot| snapshot.screenshot_data), Some(vec![1, 2]));
    assert!(observations.snapshot(Uuid::new_v4()).is_none());
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_new_run_cannot_resolve_previous_runs_elements_in_the_same_conversation() {
    let fixture = Fixture::new(true);
    let host = host(&fixture.service, None, Arc::default());
    let conversation = || ToolContext { thread_id: Some("same-conversation".into()), ..agent_context() };
    let observed =
        handle(&host, "observe", "screen.observe", serde_json::json!({"bundleID": SHARED}), &conversation()).await;
    let element = first_element(&observed);
    let result = handle(&host, "click", "ui.click", serde_json::json!({"elementID": element}), &conversation()).await;
    assert!(result.is_error);
    assert!(joined_text(&result.content).contains("stale or unknown"), "{result:?}");
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_mcp_connections_keep_independent_observation_scopes() {
    let fixture = Fixture::new(true);
    let observations = Arc::new(AgentObservationStore::default());
    let host = host(&fixture.service, None, observations.clone());
    let first = AppMcpBridge { run_id: Uuid::new_v4(), host: host.clone(), approve: None };
    let second = AppMcpBridge { run_id: Uuid::new_v4(), host, approve: None };
    let capture =
        first.call("screen.observe", JsonValue::from_serde(serde_json::json!({"bundleID": SHARED}))).await.unwrap();
    assert!(!capture.is_error, "{capture:?}");
    let snapshot = observations.snapshot(first.run_id).unwrap();
    let element = snapshot.index.entries.first().unwrap().compact_id.clone();
    assert!(observations.snapshot(second.run_id).is_none());
    let result =
        second.call("ui.click", JsonValue::from_serde(serde_json::json!({"elementID": element}))).await.unwrap();
    assert!(result.is_error);
    assert!(joined_text(&result.content).contains("stale or unknown"), "{result:?}");
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_observation_without_captured_or_explicit_target_does_not_choose_another_window() {
    let fixture = Fixture::new(true);
    let host = host_with(&fixture.service, None, Arc::default(), false);
    let result = handle(&host, "unscoped", "screen.observe", serde_json::json!({}), &agent_context()).await;
    assert!(result.is_error);
    assert!(fixture.request_files().is_empty());
    fixture.teardown().await;
}

fn fixture_window() -> i64 {
    1001
}

#[tokio::test(flavor = "multi_thread")]
async fn test_failed_retarget_discards_prior_element_index_and_does_not_return_to_old_window() {
    let fixture = Fixture::new(true);
    let observations = Arc::new(AgentObservationStore::default());
    let context = agent_context();
    observations.set_target(
        ScreenTargetHint {
            bundle_id: Some(SHARED.into()),
            window_id: Some(fixture_window()),
            window_title: Some("Fixture".into()),
            ..ScreenTargetHint::default()
        },
        context.run_id,
    );
    let lease = Arc::new(ForegroundWorkerLease::default());
    let host = host_with(&fixture.service, Some(lease.clone()), observations.clone(), false);
    lease
        .with_run(context.run_id, &fixture.service, || async {
            let initial = handle(&host, "first", "screen.observe", serde_json::json!({}), &context).await;
            assert!(!initial.is_error, "{initial:?}");
            assert!(observations.resolve_element("e1", context.run_id).is_some());
            let missing = handle(
                &host,
                "missing",
                "screen.observe",
                serde_json::json!({"windowTitle": "Closed document"}),
                &context,
            )
            .await;
            assert!(missing.is_error);
            assert!(observations.resolve_element("e1", context.run_id).is_none());
            let retry = handle(&host, "retry", "screen.observe", serde_json::json!({}), &context).await;
            assert!(retry.is_error);
            let recovered =
                handle(&host, "recover", "screen.observe", serde_json::json!({"windowTitle": "Fixture"}), &context)
                    .await;
            assert!(!recovered.is_error, "{recovered:?}");
            assert!(observations.resolve_element("v2e1", context.run_id).is_some());
            assert!(
                observations.resolve_element("e1", context.run_id).is_none(),
                "an id from an earlier observation must not resolve against a newer one"
            );
            Ok::<_, BrainError>(())
        })
        .await
        .unwrap();
    fixture.teardown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_captured_window_id_cannot_fall_back_to_another_window_in_the_same_app() {
    let fixture = Fixture::new(true);
    let observations = Arc::new(AgentObservationStore::default());
    let context = agent_context();
    observations.set_target(
        ScreenTargetHint { bundle_id: Some(SHARED.into()), window_id: Some(999), ..ScreenTargetHint::default() },
        context.run_id,
    );
    let host = host_with(&fixture.service, None, observations, false);
    let result = handle(&host, "closed", "screen.observe", serde_json::json!({}), &context).await;
    assert!(result.is_error);
    let blank = handle(&host, "blank", "screen.observe", serde_json::json!({"windowTitle": " "}), &context).await;
    assert!(blank.is_error);
    let requests = fixture.requests();
    assert!(calls(&requests, "get_window_state").is_empty(), "{requests}");
    fixture.teardown().await;
}

struct Socket {
    directory: tempfile::TempDir,
    sockets: Arc<MemoryLocalSocket>,
    server: PerryMcpSocket,
}

impl Socket {
    fn new(
        fixture: &Fixture,
        host: Arc<PerryToolHost>,
        lease: Arc<ForegroundWorkerLease>,
        observations: Arc<AgentObservationStore>,
    ) -> Self {
        let directory = tempfile::Builder::new().prefix("perry-mcp-").tempdir().unwrap();
        let sockets = Arc::new(MemoryLocalSocket::default());
        let browser = Arc::new(BrowserLane::new(
            ChromeDevTools::new(Arc::new(|| Box::pin(async { Err(BrowserError::NotRunning) }))),
            None,
        ));
        let server = PerryMcpSocket::new(McpSocketParts {
            host,
            directory: directory.path().to_path_buf(),
            socket: sockets.clone(),
            workers: Arc::new(fixture.service.clone()),
            lease,
            observations,
            browser,
            approver: Approver::denying(),
            version: "test".into(),
        })
        .unwrap();
        server.start().unwrap();
        Self { directory, sockets, server }
    }

    async fn client(&self, token: Option<&str>) -> Client {
        let token = token.map_or_else(
            || {
                std::fs::read_to_string(self.directory.path().join(socket_auth::TOKEN_FILE_NAME))
                    .unwrap()
                    .trim()
                    .to_owned()
            },
            str::to_owned,
        );
        let stream = self.sockets.connect(self.server.endpoint()).unwrap();
        let (read, write) = tokio::io::split(stream);
        let mut client = Client { lines: BufReader::new(read).lines(), write };
        client.send(&JsonValue::object([("token", JsonValue::string(token))]).to_json_string()).await;
        client
    }
}

struct Client {
    lines: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
    write: WriteHalf<DuplexStream>,
}

impl Client {
    async fn send(&mut self, line: &str) {
        let _ = self.write.write_all(format!("{line}\n").as_bytes()).await;
    }

    async fn request(&mut self, line: &str) -> Option<JsonValue> {
        self.send(line).await;
        let line = tokio::time::timeout(Duration::from_secs(10), self.lines.next_line()).await.ok()?.ok()??;
        Some(JsonValue::parse(line.as_bytes()).unwrap())
    }

    async fn closed_by_server(&mut self) -> bool {
        matches!(tokio::time::timeout(Duration::from_secs(5), self.lines.next_line()).await, Ok(Ok(None) | Err(_)))
    }
}

fn result_is_error(response: &JsonValue) -> Option<bool> {
    response.get("result").and_then(|result| result.get("isError")).and_then(JsonValue::as_bool)
}

fn result_content(response: &JsonValue) -> Vec<JsonValue> {
    response
        .get("result")
        .and_then(|result| result.get("content"))
        .and_then(JsonValue::as_array)
        .cloned()
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn test_mcp_socket_observes_clicks_and_retires_worker_on_stop() {
    let fixture = Fixture::new(true);
    let observations = Arc::new(AgentObservationStore::default());
    let lease = Arc::new(ForegroundWorkerLease::default());
    let host = host(&fixture.service, Some(lease.clone()), observations.clone());
    let socket = Socket::new(&fixture, host, lease, observations);
    let mut client = socket.client(None).await;
    let observed = client
        .request(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"screen.observe","arguments":{"bundleID":"fixture.shared"}}}"#)
        .await
        .expect("a reply");
    assert_eq!(result_is_error(&observed), Some(false), "{}", observed.to_json_string());
    let content = result_content(&observed);
    assert_eq!(content.last().and_then(|part| part.get("data")).and_then(JsonValue::as_str), Some("AQI="));
    let text = content.first().and_then(|part| part.get("text")).and_then(JsonValue::as_str).unwrap();
    let element = JsonValue::parse_str(text)
        .unwrap()
        .get("elements")
        .and_then(JsonValue::as_array)
        .and_then(|elements| elements.first().cloned())
        .and_then(|element| element.get("id").and_then(JsonValue::as_str).map(str::to_owned))
        .unwrap();
    let clicked = client
        .request(&format!(r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"ui.click","arguments":{{"elementID":"{element}"}}}}}}"#))
        .await
        .expect("a reply");
    assert_eq!(result_is_error(&clicked), Some(false), "{}", clicked.to_json_string());
    socket.server.stop().await;
    assert!(client.closed_by_server().await);
    assert_eq!(fixture.request_files().len(), 1);
    fixture.assert_drivers_exited_after_shutdown().await;
}

/// The intent of `test_mcp_socket_observes_clicks_and_retires_worker_on_stop` before shutdown:
/// stopping the socket retires the connection's worker. `serve` must not drop the `process`
/// future when the client's token is cancelled, or `with_run` never reaches its release and the
/// lease keeps the worker (and its cua-driver process) until the service shuts down. With
/// agent-desktop, a process per command, the old assertion held trivially.
#[tokio::test(flavor = "multi_thread")]
async fn test_stopping_the_mcp_socket_retires_the_connections_worker_before_shutdown() {
    let fixture = Fixture::new(true);
    let observations = Arc::new(AgentObservationStore::default());
    let lease = Arc::new(ForegroundWorkerLease::default());
    let host = host(&fixture.service, Some(lease.clone()), observations.clone());
    let socket = Socket::new(&fixture, host, lease, observations);
    let mut client = socket.client(None).await;
    client
        .request(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"screen.observe","arguments":{"bundleID":"fixture.shared"}}}"#)
        .await
        .expect("a reply");
    socket.server.stop().await;
    drop(client);
    fixture.assert_drivers_exited().await;
    fixture.teardown().await;
}

struct WaitingTool {
    spec: ToolSpec,
    entered: Arc<Notify>,
    cancelled: Arc<Notify>,
    effects: std::sync::atomic::AtomicUsize,
}

struct SignalOnDrop(Arc<Notify>, bool);

impl Drop for SignalOnDrop {
    fn drop(&mut self) {
        if self.1 {
            self.0.notify_one();
        }
    }
}

#[async_trait]
impl ToolExecutor for WaitingTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        if call.arguments.get("effect").and_then(JsonValue::as_bool) == Some(true) {
            self.effects.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Ok(ToolResult::text(call.id, "effect", false));
        }
        self.entered.notify_one();
        let mut cancelled = SignalOnDrop(self.cancelled.clone(), true);
        tokio::time::sleep(Duration::from_secs(60)).await;
        cancelled.1 = false;
        Ok(ToolResult::text(call.id, "finished", false))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_mcp_disconnect_and_server_stop_cancel_pending_work_and_drop_queued_effects() {
    for disconnect in [true, false] {
        let fixture = Fixture::new(true);
        let schema =
            JsonValue::from_serde(serde_json::json!({"type": "object", "properties": {"effect": {"type": "boolean"}}}));
        let waiting = Arc::new(WaitingTool {
            spec: ToolSpec::new("fixture.wait", "Wait", schema).surfaces(&[ToolSurface::Agent]),
            entered: Arc::default(),
            cancelled: Arc::default(),
            effects: Default::default(),
        });
        let observations = Arc::new(AgentObservationStore::default());
        let lease = Arc::new(ForegroundWorkerLease::default());
        let worker = ToolWorkerContext {
            workers: Arc::new(fixture.service.clone()),
            lease: Some(lease.clone()),
            observations: observations.clone(),
            permissions: granted(),
        };
        let mut executors: Vec<Arc<dyn ToolExecutor>> = ScreenTools {
            worker,
            skills: None,
            codec: Arc::new(RustImageCodec),
            clipboard: Arc::new(MemoryClipboard::default()),
        }
        .executors();
        executors.push(waiting.clone());
        let socket = Socket::new(&fixture, Arc::new(PerryToolHost::new(executors)), lease, observations);
        let mut client = socket.client(None).await;
        client
            .request(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"screen.observe","arguments":{"bundleID":"fixture.shared"}}}"#)
            .await
            .expect("a reply");
        let entered = waiting.entered.notified();
        let cancelled = waiting.cancelled.notified();
        client.send(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fixture.wait"}}"#).await;
        tokio::time::timeout(Duration::from_secs(5), entered).await.expect("the tool started");
        client.send(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"fixture.wait","arguments":{"effect":true}}}"#).await;
        if disconnect {
            drop(client);
        } else {
            socket.server.close_admission();
            assert!(socket.server.start().is_err());
            fixture.service.shutdown().await.unwrap();
        }
        tokio::time::timeout(Duration::from_secs(5), cancelled).await.expect("the tool was cancelled");
        socket.server.stop().await;
        assert_eq!(waiting.effects.load(std::sync::atomic::Ordering::SeqCst), 0);
        fixture.teardown().await;
    }
}

struct ImageTool {
    spec: ToolSpec,
    payload: Vec<u8>,
}

#[async_trait]
impl ToolExecutor for ImageTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        Ok(ToolResult::new(
            call.id,
            vec![ModelContentPart::Image { data: self.payload.clone(), mime_type: "image/png".into() }],
            false,
        ))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_mcp_socket_preserves_large_image_responses_and_rejects_invalid_authentication_after_restart() {
    let fixture = Fixture::new(false);
    let payload = vec![0xAB; 524_288];
    let image = Arc::new(ImageTool {
        spec: ToolSpec::new("fixture.image", "Image", JsonValue::from_serde(serde_json::json!({"type": "object"})))
            .surfaces(&[ToolSurface::Agent]),
        payload: payload.clone(),
    });
    let socket = Socket::new(
        &fixture,
        Arc::new(PerryToolHost::new(vec![image as Arc<dyn ToolExecutor>])),
        Arc::default(),
        Arc::default(),
    );
    let mut client = socket.client(None).await;
    let response = client
        .request(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fixture.image"}}"#)
        .await
        .expect("a reply");
    let encoded = result_content(&response)
        .first()
        .and_then(|part| part.get("data"))
        .and_then(JsonValue::as_str)
        .map(str::to_owned)
        .unwrap();
    assert_eq!(base64::engine::general_purpose::STANDARD.decode(encoded).unwrap(), payload);
    socket.server.stop().await;
    socket.server.start().unwrap();
    let mut unauthorized = socket.client(Some("invalid-token")).await;
    assert!(unauthorized.closed_by_server().await);
    socket.server.stop().await;
    fixture.teardown().await;
}

struct EchoBridge;

#[async_trait]
impl McpBridge for EchoBridge {
    async fn tools(&self) -> Result<Vec<ToolSpec>, BrainError> {
        let schema = JsonValue::from_serde(serde_json::json!({"type": "object", "properties": {}}));
        Ok(vec![ToolSpec::new("probe_echo", "Returns a secret word.", schema).read_only(true)])
    }

    async fn call(&self, _name: &str, _arguments: JsonValue) -> Result<ToolResult, BrainError> {
        Ok(ToolResult::text(Uuid::new_v4().to_string(), "The secret word is pelican.", false))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_scoped_token_serves_only_its_turn_tools_until_closed() {
    let fixture = Fixture::new(true);
    let socket = Socket::new(&fixture, Arc::new(PerryToolHost::new(Vec::new())), Arc::default(), Arc::default());
    let scope = socket.server.open_scope(Arc::new(EchoBridge)).unwrap();
    let mut client = socket.client(Some(&scope.token)).await;
    let listed = client.request(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await.expect("a reply");
    let names: Vec<String> = listed
        .get("result")
        .and_then(|result| result.get("tools"))
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .filter_map(|tool| tool.get("name").and_then(JsonValue::as_str).map(str::to_owned))
        .collect();
    assert_eq!(names, ["probe_echo"]);
    let called = client
        .request(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"probe_echo","arguments":{}}}"#)
        .await
        .expect("a reply");
    assert_eq!(
        result_content(&called).first().and_then(|part| part.get("text")).and_then(JsonValue::as_str),
        Some("The secret word is pelican.")
    );
    scope.close();
    assert!(
        client.request(r#"{"jsonrpc":"2.0","id":4,"method":"tools/list"}"#).await.is_none(),
        "an open connection must lose access when its turn ends"
    );
    let mut refused = socket.client(Some(&scope.token)).await;
    assert!(refused.request(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#).await.is_none());
    socket.server.stop().await;
    fixture.teardown().await;
}

struct ObserveThenClick {
    pause_before_click: bool,
    explicit_target: bool,
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[async_trait]
impl ModelProvider for ObserveThenClick {
    fn id(&self) -> ProviderId {
        ProviderId::new(ProviderId::CODEX)
    }

    fn display_name(&self) -> String {
        "Observe then click fixture".into()
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::VISION | ModelCapabilities::TOOLS | ModelCapabilities::STREAMING
    }

    fn executes_tools(&self) -> bool {
        true
    }

    fn stream(&self, _request: ModelRequest) -> EventStream {
        Box::pin(futures::stream::once(async { Err(BrainError::Cancelled) }))
    }

    fn stream_with_tools(&self, _request: ModelRequest, execute_tool: ToolExecutionHandler) -> EventStream {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let (pause, explicit) = (self.pause_before_click, self.explicit_target);
        let task = tokio::spawn(async move {
            let outcome = async {
                let arguments = if explicit { serde_json::json!({"bundleID": SHARED}) } else { serde_json::json!({}) };
                let observation = execute_tool(call("observe", "screen.observe", arguments)).await?;
                let Some(ModelContentPart::Text(text)) = observation.content.first().cloned() else {
                    return Err(BrainError::Cancelled);
                };
                if pause {
                    let _ = sender.send(Ok(ModelEvent::TextDelta("Observed.".into())));
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
                let element = JsonValue::parse_str(&text)?
                    .get("elements")
                    .and_then(JsonValue::as_array)
                    .and_then(|elements| {
                        elements
                            .first()
                            .and_then(|element| element.get("id"))
                            .and_then(JsonValue::as_str)
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| "missing".into());
                execute_tool(call("click", "ui.click", serde_json::json!({"elementID": element}))).await?;
                Ok(())
            }
            .await;
            let _ = sender.send(outcome.map(|()| ModelEvent::Done(ModelStopReason::EndTurn)));
        });
        Box::pin(futures::stream::unfold((receiver, AbortOnDrop(task)), |(mut receiver, task)| async move {
            receiver.recv().await.map(|event| (event, (receiver, task)))
        }))
    }

    async fn warm(&self) {}
}

fn coordinator(
    fixture: &Fixture,
    provider: ObserveThenClick,
    host: Arc<PerryToolHost>,
    threads: Arc<ThreadStore>,
    observations: Arc<AgentObservationStore>,
    lease: Arc<ForegroundWorkerLease>,
) -> AgentCoordinator {
    let provider: Arc<dyn ModelProvider> = Arc::new(provider);
    let source: ProviderSource = Rc::new(move |_| {
        let provider = provider.clone();
        async move { Ok(provider) }.boxed_local()
    });
    AgentCoordinator::builder(source, host, threads, Arc::new(ToolConsentStore::new(None)))
        .observations(observations)
        .workers(Arc::new(fixture.service.clone()), lease)
        .build()
}

#[test]
fn test_agent_run_keeps_observation_worker_through_action_and_retires_it() {
    MainActor::new().unwrap().block_on(async {
        let fixture = Fixture::new(true);
        let observations = Arc::new(AgentObservationStore::default());
        let lease = Arc::new(ForegroundWorkerLease::default());
        let host = host(&fixture.service, Some(lease.clone()), observations.clone());
        let threads = Arc::new(ThreadStore::new(fixture.path().join("threads")));
        let coordinator = coordinator(
            &fixture,
            ObserveThenClick { pause_before_click: false, explicit_target: false },
            host,
            threads,
            observations,
            lease,
        );
        let target = ScreenTargetHint {
            bundle_id: Some(SHARED.into()),
            window_id: Some(fixture_window()),
            ..ScreenTargetHint::default()
        };
        let mut results = Vec::new();
        coordinator
            .run(Uuid::new_v4(), "Click the fixture Save button", RunKind::Chat, Uuid::new_v4(), Some(target), None)
            .to_end(|event| {
                if let AgentLoopEvent::ToolCallFinished(result) = event {
                    results.push(result.clone());
                }
            })
            .await;
        assert_eq!(results.len(), 2, "{results:?}");
        assert!(results.iter().all(|result| !result.is_error), "{results:?}");
        assert_eq!(fixture.request_files().len(), 1);
        let requests = fixture.requests();
        assert_eq!(calls(&requests, "click").len(), 1, "{requests}");
        fixture.assert_drivers_exited().await;
        fixture.teardown().await;
    });
}

#[test]
fn test_stop_retires_run_worker_and_preserves_delivered_text_without_clicking() {
    MainActor::new().unwrap().block_on(async {
        let fixture = Fixture::new(true);
        let observations = Arc::new(AgentObservationStore::default());
        let lease = Arc::new(ForegroundWorkerLease::default());
        let host = host(&fixture.service, Some(lease.clone()), observations.clone());
        let threads = Arc::new(ThreadStore::new(fixture.path().join("threads")));
        let coordinator = coordinator(
            &fixture,
            ObserveThenClick { pause_before_click: true, explicit_target: true },
            host,
            threads.clone(),
            observations.clone(),
            lease.clone(),
        );
        let (thread_id, run_id) = (Uuid::new_v4(), Uuid::new_v4());
        let mut events = coordinator.run(thread_id, "Observe, then wait", RunKind::Chat, run_id, None, None);
        let mut finish = None;
        while let Some(event) =
            tokio::time::timeout(Duration::from_secs(10), events.next()).await.expect("the run went quiet")
        {
            match event {
                AgentLoopEvent::TextDelta(_) => coordinator.stop(thread_id),
                AgentLoopEvent::Finished(done) => finish = Some(done),
                _ => {}
            }
        }
        assert_eq!(finish, Some(AgentFinish::Interrupted));
        let saved =
            threads.thread(thread_id).and_then(|thread| thread.turns.last().cloned()).expect("the turn was saved");
        assert_eq!(saved.answer, "Observed.");
        assert_eq!(saved.outcome, Some(TurnOutcome::Interrupted));
        assert!(lease.worker(run_id).is_none());
        assert!(observations.snapshot(run_id).is_none());
        let requests = fixture.requests();
        assert!(calls(&requests, "click").is_empty(), "{requests}");
        fixture.assert_drivers_exited().await;
        fixture.teardown().await;
    });
}

/// Places the fake at `executable`. A copy made in this process can fail to exec with ETXTBSY
/// while a concurrent fork still holds its write descriptor, so a temp folder on another file
/// system gets one copy written by a separate `cp` process, and each fixture hard-links to it.
fn place_fake(fake: &Path, executable: &Path) {
    if cfg!(target_os = "macos") {
        std::fs::copy(fake, executable).unwrap();
        return;
    }
    if std::fs::hard_link(fake, executable).is_ok() {
        return;
    }
    static STAGED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let staged = STAGED.get_or_init(|| {
        let folder = std::env::temp_dir().join(format!("perry-fake-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let staged = folder.join(fake.file_name().unwrap());
        if cfg!(unix) {
            assert!(std::process::Command::new("cp").arg(fake).arg(&staged).status().unwrap().success());
        } else {
            std::fs::copy(fake, &staged).unwrap();
        }
        staged
    });
    if std::fs::hard_link(staged, executable).is_err() {
        std::fs::copy(staged, executable).unwrap();
    }
}
