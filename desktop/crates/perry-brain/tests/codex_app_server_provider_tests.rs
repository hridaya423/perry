mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{
    RecordingExecutor, drain, fake_binary, fixtures, sample_request, sample_tool, stop_reason, text, tool_calls,
    with_timeout,
};
use futures::StreamExt;
use perry_brain::brain_model_defaults::BrainModelDefaults;
use perry_brain::cancel;
use perry_brain::codex::account::{CodexAccount, CodexAccountStatus, CodexLoginEvent};
use perry_brain::codex::process::{CodexAppServerConfiguration, CodexAppServerProcess};
use perry_brain::codex::provider::CodexAppServerProvider;
use perry_brain::error::BrainError;
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError, ModelProviderErrorKind,
    ModelRequest, ModelStopReason, ModelTier, ProviderId, ToolCall, ToolSpec,
};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoop, AgentLoopEvent, Budgets};
use perry_brain::tools::tool_host::{PerryToolHost, ToolApproval, ToolContext, ToolResult};
use perry_core::{Date, TrustTier};

struct Fake {
    process: CodexAppServerProcess,
    _root: tempfile::TempDir,
}

fn make_process(scenario: &str, log: Option<&Path>, state: Option<&Path>) -> Fake {
    let root = tempfile::tempdir().unwrap();
    let temp = std::env::temp_dir();
    let mut extra = BTreeMap::from([
        ("SCENARIO".to_owned(), scenario.to_owned()),
        (
            "PERRY_FAKE_STDERR".to_owned(),
            temp.join(format!("fake-{scenario}-stderr.log")).to_string_lossy().into_owned(),
        ),
        (
            "FAKE_LOG".to_owned(),
            log.map(Path::to_path_buf)
                .unwrap_or_else(|| temp.join(format!("fake-{scenario}-{}.jsonl", uuid::Uuid::new_v4())))
                .to_string_lossy()
                .into_owned(),
        ),
    ]);
    if let Some(state) = state {
        extra.insert("FAKE_STATE".into(), state.to_string_lossy().into_owned());
    }
    let mut configuration =
        CodexAppServerConfiguration::new(fake_binary(), root.path().join("codex-home"), root.path().join("work"));
    configuration.process_arguments = Some(vec!["codex".into()]);
    configuration.handshake_timeout = Duration::from_secs(10);
    configuration.extra_environment = extra;
    let process = CodexAppServerProcess::with(
        configuration,
        std::env::vars().collect(),
        Arc::new(Date::now),
        Arc::new(|_| Box::pin(async { Ok(()) })),
    );
    Fake { process, _root: root }
}

fn log_lines(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log).unwrap().split('\n').filter(|line| !line.is_empty()).map(str::to_owned).collect()
}

fn parse(line: &str) -> JsonValue {
    JsonValue::parse(line.as_bytes()).unwrap()
}

fn count(lines: &[String], needle: &str) -> usize {
    lines.iter().filter(|line| line.contains(needle)).count()
}

fn first_with<'a>(lines: &'a [String], needle: &str) -> &'a str {
    lines.iter().find(|line| line.contains(needle)).unwrap_or_else(|| panic!("no line with {needle}"))
}

async fn timed<T>(operation: impl Future<Output = T>) -> T {
    with_timeout(15.0, operation).await.unwrap_or_else(|_| panic!("timed out"))
}

fn blocked_pid(log: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(log).ok()?;
    text.split('\n')
        .filter(|line| !line.is_empty())
        .find_map(|line| parse(line).at("blocked_pid").num().map(|pid| pid as u32))
}

fn provider_error(result: Result<Vec<ModelEvent>, BrainError>) -> ModelProviderError {
    match result {
        Err(BrainError::Provider(error)) => error,
        other => panic!("expected a provider error, got {other:?}"),
    }
}

#[test]
fn test_turn_failures_become_plain_error_kinds() {
    let raw = "unexpected status 401 Unauthorized: Missing bearer or basic authentication in header, url: https://api.openai.com/v1/responses";
    assert_eq!(CodexAppServerProvider::kind(&raw.to_lowercase()), ModelProviderErrorKind::Unauthenticated);
    assert_eq!(
        CodexAppServerProvider::kind("unexpected status 400 bad request: model not found"),
        ModelProviderErrorKind::Http(400)
    );
    assert_eq!(CodexAppServerProvider::kind("error sending request for url"), ModelProviderErrorKind::Network);
    assert_eq!(CodexAppServerProvider::kind("something else"), ModelProviderErrorKind::Unavailable);
    let error =
        ModelProviderError::new(ModelProviderErrorKind::Unauthenticated, ProviderId::new(ProviderId::CODEX), raw);
    assert_eq!(AgentLoop::describe(&error), "ChatGPT isn’t signed in. Connect it in Settings > Brain.");
}

#[test]
fn test_launch_sweep_removes_only_dead_owners_image_directories() {
    let temp = tempfile::tempdir().unwrap();
    let image_dir = |name: String| {
        let dir = temp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("leftover.png"), b"screenshot").unwrap();
        dir
    };

    let mut crashed = std::process::Command::new(fake_binary()).arg("exit").spawn().unwrap();
    let dead_pid = crashed.id();
    crashed.wait().unwrap();
    assert!(!perry_platform::process::is_alive(dead_pid));

    #[cfg(unix)]
    let (running_pid, mut running_child) = (1u32, None::<std::process::Child>);
    #[cfg(windows)]
    let (running_pid, mut running_child) = {
        let child =
            std::process::Command::new(fake_binary()).arg("mcp").stdin(std::process::Stdio::piped()).spawn().unwrap();
        (child.id(), Some(child))
    };
    assert!(perry_platform::process::is_alive(running_pid));

    let crashed_dir = image_dir(format!("perry-brain-images-{dead_pid}-crash"));
    let own_dir = image_dir(format!("perry-brain-images-{}-live", std::process::id()));
    let running_dir = image_dir(format!("perry-brain-images-{running_pid}-launchd"));

    CodexAppServerProvider::prune_image_directories_in(temp.path());

    assert!(!crashed_dir.exists(), "dead owner's leftover images must be swept");
    assert!(own_dir.exists(), "this process's image directory is still in use");
    assert!(running_dir.exists(), "another live process's images are not ours to delete");
    if let Some(child) = running_child.as_mut() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_concurrent_connections_share_one_initialization() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("shared.jsonl");
    let fake = make_process("b", Some(&log), None);
    let mut tasks = Vec::new();
    for _ in 0..12 {
        let process = fake.process.clone();
        tasks.push(tokio::spawn(async move { process.connection().await }));
    }
    let mut connections = Vec::new();
    for task in tasks {
        connections.push(task.await.unwrap().unwrap());
    }
    assert!(connections.iter().all(|connection| connection == &connections[0]));
    assert_eq!(count(&log_lines(&log), r#""method": "initialize""#), 1);
    fake.process.terminate().await;
    assert!(connections[0].is_closed());
    let late_events = connections[0].events();
    let late_count = with_timeout(15.0, late_events.count()).await.unwrap_or_else(|_| panic!("timed out"));
    assert_eq!(late_count, 0);
    match fake.process.connection().await {
        Err(BrainError::Cancelled) => {}
        other => panic!("A retired process must not respawn: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancelling_one_connection_waiter_preserves_other_requests() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("cancel-waiter.jsonl");
    let fake = make_process("delayed-initialize", Some(&log), None);
    let first = {
        let process = fake.process.clone();
        cancel::spawn(async move { process.connection().await })
    };
    let second = {
        let process = fake.process.clone();
        cancel::spawn(async move { process.connection().await })
    };
    timed(async {
        while !std::fs::read_to_string(&log).is_ok_and(|text| text.contains("initialize")) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    first.cancel();
    match first.join().await {
        Some(Err(BrainError::Cancelled)) => {}
        other => panic!("Cancellation must release this caller: {other:?}"),
    }
    std::fs::write(format!("{}.release", log.display()), "").unwrap();
    let connection = second.join().await.unwrap().unwrap();
    assert!(!connection.is_closed());
    assert_eq!(count(&log_lines(&log), r#""method": "initialize""#), 1);
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_unresponsive_initialization_expires_and_reaps_its_child() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("deadline.jsonl");
    let fake = make_process("blocked-initialize", Some(&log), None);
    match with_timeout(15.0, fake.process.connection()).await {
        Ok(Err(BrainError::JsonRpc(error))) => assert_eq!(error.code, -32098),
        Ok(other) => panic!("An unresponsive handshake must expire: {other:?}"),
        Err(_) => panic!("timed out"),
    }
    let pid = blocked_pid(&log).expect("the fake logged its pid");
    assert!(!perry_platform::process::is_alive(pid));
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_shutdown_joins_blocked_initialization_and_reaps_unresponsive_child() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("blocked.jsonl");
    let fake = make_process("blocked-initialize", Some(&log), None);
    let startup = {
        let process = fake.process.clone();
        cancel::spawn(async move { process.connection().await })
    };
    let child = with_timeout(5.0, async {
        loop {
            if let Some(pid) = blocked_pid(&log) {
                return pid;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out"));
    tokio::join!(fake.process.terminate(), fake.process.terminate());
    assert!(!perry_platform::process::is_alive(child));
    if let Some(Ok(_)) = startup.join().await {
        panic!("Interrupted initialization must not return a connection");
    }
    match fake.process.connection().await {
        Err(BrainError::Cancelled) => {}
        other => panic!("Shutdown must prevent a fresh process: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_signed_out_login_flow() {
    let fake = make_process("a", None, None);
    let account = CodexAccount::new(fake.process.clone());
    let status = account.status().await;
    assert_eq!(status, CodexAccountStatus::SignedOut);
    let mut saw_completion = false;
    let mut login_events = account.login_events().await.unwrap();
    let login_task = tokio::spawn(async move {
        while let Some(event) = login_events.next().await {
            if let Ok(event @ CodexLoginEvent::Completed { .. }) = event {
                return Some(event);
            }
        }
        None
    });
    let session = account.sign_in().await.unwrap();
    assert_eq!(session.id, "login-1");
    assert_eq!(session.url.as_str(), "https://example.invalid/auth?loginId=login-1");
    if let Some(CodexLoginEvent::Completed { success, login_id, .. }) = timed(login_task).await.unwrap() {
        assert!(success);
        assert_eq!(login_id.as_deref(), Some("login-1"));
        saw_completion = true;
    }
    assert!(saw_completion);
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancellation_targets_the_started_login() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("login.jsonl");
    let fake = make_process("b", Some(&log), None);
    let account = CodexAccount::new(fake.process.clone());
    let session = account.sign_in().await.unwrap();
    account.cancel_sign_in(&session.id).await.unwrap();
    let lines = log_lines(&log);
    let request = parse(first_with(&lines, r#""account/login/cancel""#));
    assert_eq!(request.at("params").at("loginId").str(), Some(session.id.as_str()));
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_missing_or_unknown_completion_status_fails() {
    for scenario in ["missing-status", "unknown-status"] {
        let fake = make_process(scenario, None, None);
        let provider = CodexAppServerProvider::new(fake.process.clone());
        let error = provider_error(timed(drain(provider.stream(sample_request(Vec::new())))).await);
        assert_eq!(error.kind, ModelProviderErrorKind::Malformed, "Invalid completion status must fail");
        fake.process.terminate().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_turn_streams_deltas_usage_and_done() {
    let fake = make_process("b", None, None);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    let events = timed(drain(provider.stream(sample_request(Vec::new())))).await.unwrap();
    assert_eq!(text(&events), "Hello from fake-codex");
    assert!(events.contains(&ModelEvent::Usage { input_tokens: 30, output_tokens: 9 }));
    assert_eq!(stop_reason(&events), Some(ModelStopReason::EndTurn));
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_history_arrives_as_transcript_on_a_fresh_thread() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("history.jsonl");
    let fake = make_process("b", Some(&log), None);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    let request = ModelRequest::new(vec![
        ModelMessage::user_text("My destination is Cedar. Reply with the name only."),
        ModelMessage::assistant("Cedar", Vec::new()),
        ModelMessage::user_text("Write a travel diary about that destination."),
    ]);
    timed(drain(provider.stream(request))).await.unwrap();
    let lines = log_lines(&log);
    let wire = parse(first_with(&lines, r#""turn/start""#));
    let input = wire.at("params").at("input").arr().unwrap();
    assert_eq!(input.len(), 2);
    let transcript = input.first().at("text").str().unwrap();
    assert!(transcript.contains("My destination is Cedar"));
    assert!(transcript.contains("Cedar"));
    assert_eq!(input.last().at("type").str(), Some("text"));
    assert_eq!(input.last().at("text").str(), Some("Write a travel diary about that destination."));
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_trailing_tool_result_becomes_transcript_plus_attachments() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("image-history.jsonl");
    let fake = make_process("b", Some(&log), None);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    let call = ToolCall::new("screen-1", "screen.capture", JsonValue::empty_object());
    let request = ModelRequest::new(vec![
        ModelMessage::user_text("Describe the current target"),
        ModelMessage::assistant("", vec![call.clone()]),
        ModelMessage::tool_result(
            call.id.clone(),
            vec![ModelContentPart::text("Target image"), ModelContentPart::image(vec![1, 2, 3], "image/png")],
            false,
        ),
    ]);
    timed(drain(provider.stream(request))).await.unwrap();
    let lines = log_lines(&log);
    let wire = parse(first_with(&lines, r#""turn/start""#));
    let input = wire.at("params").at("input").arr().unwrap();
    assert_eq!(input.len(), 2);
    let transcript = input.first().at("text").str().unwrap();
    assert!(transcript.contains("Describe the current target"));
    assert!(transcript.contains("Target image"));
    assert_eq!(input.last().at("type").str(), Some("localImage"));
    let image_path = input.last().at("path").str().unwrap();
    assert!(!Path::new(image_path).exists());
    fake.process.terminate().await;
}

fn keyed(request: ModelRequest) -> ModelRequest {
    request.conversation_key(Some("conv-1".into()))
}

#[tokio::test(flavor = "multi_thread")]
async fn test_conversation_key_reuses_thread_and_sends_only_new_messages() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("persist.jsonl");
    let fake = make_process("b", Some(&log), None);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    let first = keyed(sample_request(Vec::new()));
    timed(drain(provider.stream(first.clone()))).await.unwrap();
    let mut follow_up = first;
    follow_up.messages = vec![
        ModelMessage::user_text("hi"),
        ModelMessage::assistant("Hello from fake-codex", Vec::new()),
        ModelMessage::user_text("and the next thing"),
    ];
    timed(drain(provider.stream(follow_up))).await.unwrap();
    let lines = log_lines(&log);
    assert_eq!(count(&lines, r#""thread/start""#), 1);
    let turns: Vec<&String> = lines.iter().filter(|line| line.contains(r#""turn/start""#)).collect();
    assert_eq!(turns.len(), 2);
    let second = parse(turns[1]);
    let input = second.at("params").at("input").arr().unwrap();
    assert_eq!(input.len(), 1);
    assert_eq!(input.first().at("type").str(), Some("text"));
    assert_eq!(input.first().at("text").str(), Some("and the next thing"));
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_changed_system_prompt_starts_a_new_thread() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("system-change.jsonl");
    let fake = make_process("b", Some(&log), None);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    let first = keyed(sample_request(Vec::new()));
    timed(drain(provider.stream(first.clone()))).await.unwrap();
    let mut follow_up = first;
    follow_up.system = "a different system prompt".into();
    follow_up.messages = vec![ModelMessage::user_text("next")];
    timed(drain(provider.stream(follow_up))).await.unwrap();
    assert_eq!(count(&log_lines(&log), r#""thread/start""#), 2);
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_stale_conversation_thread_retries_on_a_fresh_thread_with_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("stale.jsonl");
    let fake = make_process("stale-turn", Some(&log), None);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    let first = keyed(sample_request(Vec::new()));
    timed(drain(provider.stream(first.clone()))).await.unwrap();
    let mut follow_up = first;
    follow_up.messages = vec![
        ModelMessage::user_text("hi"),
        ModelMessage::assistant("Hello from fake-codex", Vec::new()),
        ModelMessage::user_text("still there?"),
    ];
    let events = timed(drain(provider.stream(follow_up))).await.unwrap();
    assert_eq!(stop_reason(&events), Some(ModelStopReason::EndTurn));
    let lines = log_lines(&log);
    assert_eq!(count(&lines, r#""thread/start""#), 2);
    let turns: Vec<&String> = lines.iter().filter(|line| line.contains(r#""turn/start""#)).collect();
    assert_eq!(turns.len(), 3);
    let retry = parse(turns[2]);
    assert_eq!(retry.at("params").at("threadId").str(), Some("thr_2"));
    let input = retry.at("params").at("input").arr().unwrap();
    let transcript = input.first().at("text").str().unwrap();
    assert!(transcript.contains("hi"));
    assert!(transcript.contains("Hello from fake-codex"));
    assert_eq!(input.last().at("text").str(), Some("still there?"));
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_fast_tier_turn_carries_configured_model_and_no_reasoning() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("tier.jsonl");
    let fake = make_process("b", Some(&log), None);
    let provider = CodexAppServerProvider::with(
        fake.process.clone(),
        Arc::new(|| Some(BrainModelDefaults::new("gpt-5.6-terra", "gpt-6-luna"))),
        true,
    );
    timed(drain(provider.stream(sample_request(Vec::new()).tier(ModelTier::Fast)))).await.unwrap();
    timed(drain(provider.stream(sample_request(Vec::new()).tier(ModelTier::Deep)))).await.unwrap();
    let lines = log_lines(&log);
    let turns: Vec<JsonValue> =
        lines.iter().filter(|line| line.contains(r#""turn/start""#)).map(|line| parse(line)).collect();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].at("params").at("model").str(), Some("gpt-5.6-terra"));
    assert_eq!(turns[0].at("params").at("effort").str(), Some("none"));
    assert_eq!(turns[1].at("params").at("model").str(), Some("gpt-6-luna"));
    assert!(turns[1].at("params").at("effort").is_none());
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_rate_limits() {
    let fake = make_process("b", None, None);
    let account = CodexAccount::new(fake.process.clone());
    let limits = timed(account.rate_limits()).await.unwrap().unwrap();
    assert_eq!(limits.primary_used_percent, Some(42.0));
    assert_eq!(limits.secondary_used_percent, Some(10.0));
    assert_eq!(limits.plan_type.as_deref(), Some("pro"));
    assert_eq!(limits.primary_resets_at, Some(Date::from_unix(1_893_456_000.0)));
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_dynamic_tool_call() {
    let fake = make_process("c", None, None);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    let events = timed(drain(provider.stream_with_tools(
        sample_request(vec![sample_tool()]),
        Arc::new(|call: ToolCall| {
            Box::pin(async move {
                assert_eq!(call.name, "get_weather");
                assert_eq!(call.arguments.at("city"), Some(&JsonValue::string("Paris")));
                Ok(ToolResult::text(call.id, "sunny", false))
            })
        }),
    )))
    .await
    .unwrap();
    assert_eq!(tool_calls(&events).iter().map(|call| call.name.as_str()).collect::<Vec<_>>(), ["get_weather"]);
    assert_eq!(text(&events), "It is sunny.");
    assert_eq!(stop_reason(&events), Some(ModelStopReason::EndTurn));
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_dotted_tool_name_is_translated_only_at_the_provider_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("names.jsonl");
    let fake = make_process("c", Some(&log), None);
    let tool = ToolSpec::new("get.weather", "Weather", sample_tool().input_schema);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    let events = timed(drain(provider.stream_with_tools(
        sample_request(vec![tool]),
        Arc::new(|call: ToolCall| {
            Box::pin(async move {
                assert_eq!(call.name, "get.weather");
                Ok(ToolResult::text(call.id, "sunny", false))
            })
        }),
    )))
    .await
    .unwrap();
    assert_eq!(tool_calls(&events).iter().map(|call| call.name.as_str()).collect::<Vec<_>>(), ["get.weather"]);
    let lines = log_lines(&log);
    let request = parse(first_with(&lines, r#""thread/start""#));
    let tools = request.at("params").at("dynamicTools").arr().unwrap();
    assert_eq!(tools.first().at("type").str(), Some("function"));
    let name = tools.first().at("name").str().unwrap();
    assert!(regex::Regex::new("^[a-zA-Z0-9_-]+$").unwrap().is_match(name));
    fake.process.terminate().await;
}

async fn collect(
    loop_: &AgentLoop,
    system: &str,
    messages: Vec<ModelMessage>,
    context: ToolContext,
) -> Vec<AgentLoopEvent> {
    loop_.run(system, messages, context, ModelTier::Deep).collect().await
}

#[tokio::test(flavor = "multi_thread")]
async fn test_agent_loop_executes_codex_tool_through_host_exactly_once() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("native-tool.jsonl");
    let fake = make_process("c", Some(&log), None);
    let provider = Arc::new(CodexAppServerProvider::new(fake.process.clone()));
    let executor = RecordingExecutor::new(sample_tool());
    executor.set_body(|call: ToolCall| async move {
        Ok(ToolResult::new(
            call.id,
            vec![ModelContentPart::text("sunny"), ModelContentPart::image(vec![1, 2, 3], "image/png")],
            false,
        ))
    });
    let loop_ =
        AgentLoop::new(provider, Arc::new(PerryToolHost::new(vec![executor.clone()])), Budgets::default(), false);
    let events = timed(collect(
        &loop_,
        "Weather",
        vec![ModelMessage::user_text("Paris?")],
        ToolContext::new(ToolSurface::Agent),
    ))
    .await;
    assert_eq!(events.last(), Some(&AgentLoopEvent::Finished(AgentFinish::Completed)));
    assert!(events.contains(&AgentLoopEvent::TextDelta("It is sunny.".into())));
    assert_eq!(executor.call_count(), 1);
    assert_eq!(events.iter().filter(|event| matches!(event, AgentLoopEvent::ToolCallStarted(_))).count(), 1);
    let lines = log_lines(&log);
    assert_eq!(count(&lines, r#""thread/start""#), 1);
    let replies: Vec<JsonValue> = lines.iter().map(|line| parse(line)).collect();
    let tool_reply = replies.iter().find(|reply| reply.at("result").at("contentItems").is_some()).unwrap();
    let image = tool_reply.at("result").at("contentItems").arr().unwrap().last();
    assert_eq!(image.at("type"), Some(&JsonValue::string("inputImage")));
    assert_eq!(image.at("imageUrl"), Some(&JsonValue::string("data:image/png;base64,AQID")));
    fake.process.terminate().await;
}

struct Signal(Option<tokio::sync::oneshot::Sender<()>>);

impl Signal {
    fn fire(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        self.fire();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancelling_native_approval_never_dispatches_the_effect() {
    let fake = make_process("c", None, None);
    let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
    let (cancelled_tx, cancelled_rx) = tokio::sync::oneshot::channel::<()>();
    let started = Arc::new(std::sync::Mutex::new(Some(started_tx)));
    let cancelled = Arc::new(std::sync::Mutex::new(Some(cancelled_tx)));
    let spec = ToolSpec::new(sample_tool().name, sample_tool().description, sample_tool().input_schema)
        .tier(TrustTier::Orange);
    let executor = RecordingExecutor::new(spec);
    let loop_ = AgentLoop::new(
        Arc::new(CodexAppServerProvider::new(fake.process.clone())),
        Arc::new(PerryToolHost::new(vec![executor.clone()])),
        Budgets::default(),
        false,
    );
    let context = ToolContext::new(ToolSurface::Agent).approving(move |_, _| {
        let started = started.lock().unwrap().take();
        let mut on_cancel = Signal(cancelled.lock().unwrap().take());
        async move {
            if let Some(started) = started {
                let _ = started.send(());
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                _ = cancel::cancelled() => on_cancel.fire(),
            }
            ToolApproval::ApprovedOnce
        }
    });
    let mut events = loop_.run("Weather", Vec::new(), context, ModelTier::Deep);
    let consumer = tokio::spawn(async move { while events.next().await.is_some() {} });
    tokio::time::timeout(Duration::from_secs(3), started_rx).await.expect("Approval opened").unwrap();
    consumer.abort();
    tokio::time::timeout(Duration::from_secs(3), cancelled_rx).await.expect("Approval cancelled").unwrap();
    let _ = consumer.await;
    assert_eq!(executor.call_count(), 0);
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_native_tool_execution_honors_action_budget() {
    let fake = make_process("c", None, None);
    let executor = RecordingExecutor::new(sample_tool());
    let loop_ = AgentLoop::new(
        Arc::new(CodexAppServerProvider::new(fake.process.clone())),
        Arc::new(PerryToolHost::new(vec![executor.clone()])),
        Budgets::tool_calls(0),
        false,
    );
    let events = timed(collect(&loop_, "Weather", Vec::new(), ToolContext::new(ToolSurface::Agent))).await;
    assert_eq!(events.last(), Some(&AgentLoopEvent::Finished(AgentFinish::BudgetToolCalls)));
    assert_eq!(executor.call_count(), 0);
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_process_exit_mid_turn_then_respawn() {
    let dir = tempfile::tempdir().unwrap();
    let state_file = dir.path().join("once");
    let fake = make_process("d", None, Some(&state_file));
    let provider = CodexAppServerProvider::new(fake.process.clone());
    let error = provider_error(timed(drain(provider.stream(sample_request(Vec::new())))).await);
    assert_eq!(error.kind, ModelProviderErrorKind::Unavailable, "expected mid-turn failure");
    let events = timed(drain(provider.stream(sample_request(Vec::new())))).await.unwrap();
    assert_eq!(text(&events), "Hello from fake-codex");
    assert_eq!(stop_reason(&events), Some(ModelStopReason::EndTurn));
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cancellation_sends_turn_interrupt() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("fake.jsonl");
    let fake = make_process("e", Some(&log), None);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    let mut stream = provider.stream(sample_request(Vec::new()));
    let consumer = tokio::spawn(async move {
        let mut events = Vec::new();
        while let Some(event) = stream.next().await {
            match event {
                Ok(event) => events.push(event),
                Err(error) => {
                    eprintln!("stream error: {error}");
                    break;
                }
            }
        }
        events
    });
    tokio::time::sleep(Duration::from_millis(700)).await;
    consumer.abort();
    let _ = with_timeout(5.0, consumer).await;

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut saw_interrupt = false;
    while std::time::Instant::now() < deadline && !saw_interrupt {
        if let Ok(text) = std::fs::read_to_string(&log) {
            saw_interrupt = text.split('\n').any(|line| line.contains(r#""turn/interrupt""#));
        }
        if !saw_interrupt {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    assert!(saw_interrupt, "fake server never received turn/interrupt");
    fake.process.terminate().await;
}

fn first_methods(name: &str) -> BTreeSet<String> {
    let schema =
        JsonValue::parse(&std::fs::read(fixtures().join("codex-app-server-schema").join(name)).unwrap()).unwrap();
    let variants = schema.at("oneOf").arr().unwrap();
    variants
        .iter()
        .filter_map(|variant| {
            variant.at("properties").at("method").at("enum").arr()?.first()?.as_str().map(str::to_owned)
        })
        .collect()
}

#[test]
fn test_sent_methods_exist_in_committed_schema() {
    let allowed = first_methods("ClientRequest.json");
    let sent: BTreeSet<String> = [
        "initialize",
        "thread/start",
        "turn/start",
        "turn/interrupt",
        "account/read",
        "account/login/start",
        "account/logout",
        "account/rateLimits/read",
        "model/list",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert!(sent.is_subset(&allowed), "missing: {:?}", sent.difference(&allowed).collect::<Vec<_>>());

    let allowed_notifications = first_methods("ClientNotification.json");
    assert!(allowed_notifications.contains("initialized"));
}

fn make_image_data(format: image::ImageFormat) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    if format == image::ImageFormat::Jpeg {
        image::RgbImage::from_pixel(16, 16, image::Rgb([200, 120, 40])).write_to(&mut out, format).unwrap();
    } else {
        image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 120, 40, 255])).write_to(&mut out, format).unwrap();
    }
    out.into_inner()
}

#[test]
fn test_png_wire_data_transcodes_jpeg() {
    let jpeg = make_image_data(image::ImageFormat::Jpeg);
    assert!(jpeg.starts_with(&[0xFF, 0xD8]));
    let converted = CodexAppServerProvider::png_wire_data(&jpeg);
    assert!(converted.starts_with(&[0x89, 0x50, 0x4E, 0x47]), "the app-server decodes every attachment as PNG");
    assert!(image::load_from_memory(&converted).is_ok());
}

#[test]
fn test_png_wire_data_passes_png_through() {
    let png = make_image_data(image::ImageFormat::Png);
    assert_eq!(CodexAppServerProvider::png_wire_data(&png), png);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_provider_sends_experimental_capabilities() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("fake.jsonl");
    let fake = make_process("b", Some(&log), None);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    timed(drain(provider.stream(sample_request(Vec::new())))).await.unwrap();
    let lines = log_lines(&log);
    let initialize = parse(first_with(&lines, r#""initialize""#));
    assert_eq!(initialize.at("params").at("capabilities").at("experimentalApi"), Some(&JsonValue::Bool(true)));
    let thread = parse(first_with(&lines, r#""thread/start""#));
    assert_eq!(thread.at("params").at("ephemeral"), Some(&JsonValue::Bool(true)));
    assert_eq!(thread.at("params").at("approvalPolicy"), Some(&JsonValue::string("never")));
    assert_eq!(thread.at("params").at("sandbox"), Some(&JsonValue::string("read-only")));
    fake.process.terminate().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_every_codex_approval_request_is_declined() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("approvals.jsonl");
    let fake = make_process("approvals", Some(&log), None);
    let provider = CodexAppServerProvider::new(fake.process.clone());
    timed(drain(provider.stream(sample_request(Vec::new())))).await.unwrap();
    let answer = |id: i64| {
        let found = (0..100).find_map(|_| {
            let lines = std::fs::read_to_string(&log).unwrap_or_default();
            let line = lines.lines().map(parse).find(|message| {
                message.at("id").num() == Some(id as f64)
                    && (message.get("result").is_some() || message.get("error").is_some())
            });
            if line.is_none() {
                std::thread::sleep(Duration::from_millis(50));
            }
            line
        });
        found.unwrap_or_else(|| panic!("no answer to request {id}"))
    };
    for id in [7001, 7002] {
        assert_eq!(answer(id).at("result").at("decision").str(), Some("decline"), "request {id}");
    }
    for id in [7003, 7004] {
        assert_eq!(answer(id).at("result").at("decision").str(), Some("denied"), "request {id}");
    }
    assert_eq!(answer(7005).at("error").at("message").str(), Some("Perry auto-denies permission escalation"));
    assert_eq!(answer(7006).at("result").at("answers"), Some(&JsonValue::empty_object()));
    assert_eq!(answer(7007).at("result").at("action").str(), Some("decline"));
    fake.process.terminate().await;
}

#[test]
fn test_the_app_server_environment_names_a_shell_and_path_this_system_has() {
    let environment = BTreeMap::from([
        ("HOME".to_owned(), "/home/me".to_owned()),
        ("SHELL".to_owned(), "/usr/bin/fish".to_owned()),
        ("SECRET_TOKEN".to_owned(), "x".to_owned()),
        ("SystemRoot".to_owned(), r"D:\Win".to_owned()),
    ]);
    let filtered = CodexAppServerProcess::filtered_environment(&environment, Path::new("/codex-home"));
    assert!(!filtered.contains_key("SECRET_TOKEN"));
    if cfg!(windows) {
        assert_eq!(
            filtered.get("PATH").map(String::as_str),
            Some(r"D:\Win\System32;D:\Win;D:\Win\System32\WindowsPowerShell\v1.0")
        );
        assert!(!filtered.contains_key("SHELL"));
    } else {
        assert_eq!(filtered.get("PATH").map(String::as_str), Some("/usr/bin:/bin:/usr/sbin:/sbin"));
        let shell = filtered.get("SHELL").unwrap();
        assert_eq!(shell, if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" });
        assert!(Path::new(shell).exists());
    }
}
