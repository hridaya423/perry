mod common;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use common::{RecordingExecutor, ScriptedProvider, tool_schema};
use futures::StreamExt;
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelEvent, ModelMessage, ModelProvider, ModelRequest, ModelStopReason, ModelTier,
    ProviderId, ToolCall, ToolExecutionHandler, ToolSpec,
};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoop, AgentLoopEvent, AgentLoopEvents, Budgets};
use perry_brain::tools::tool_host::{PerryToolHost, ToolContext, ToolResult};
use tokio::sync::Notify;

fn context() -> ToolContext {
    ToolContext::new(ToolSurface::Agent)
}

fn spec(name: &str) -> ToolSpec {
    ToolSpec::new(name, name, tool_schema(Vec::new(), &[]))
}

fn host(executor: &Arc<RecordingExecutor>) -> Arc<PerryToolHost> {
    Arc::new(PerryToolHost::new(vec![executor.clone() as _]))
}

fn call(id: &str) -> ToolCall {
    ToolCall::new(id, "ui.click", JsonValue::empty_object())
}

fn two_call_turn() -> Vec<ModelEvent> {
    vec![
        ModelEvent::ToolCall(call("first")),
        ModelEvent::ToolCall(call("second")),
        ModelEvent::Done(ModelStopReason::ToolUse),
    ]
}

fn text_turn(text: &str) -> Vec<ModelEvent> {
    vec![ModelEvent::TextDelta(text.into()), ModelEvent::Done(ModelStopReason::EndTurn)]
}

fn finish_reason(events: &[AgentLoopEvent]) -> Option<AgentFinish> {
    events
        .iter()
        .filter_map(|event| if let AgentLoopEvent::Finished(finish) = event { Some(finish.clone()) } else { None })
        .next_back()
}

fn started(events: &[AgentLoopEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(
            |event| if let AgentLoopEvent::ToolCallStarted(call) = event { Some(call.id.clone()) } else { None },
        )
        .collect()
}

fn notes(events: &[AgentLoopEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| if let AgentLoopEvent::Note(note) = event { Some(note.clone()) } else { None })
        .collect()
}

fn run(loop_: &AgentLoop) -> AgentLoopEvents {
    loop_.run("s", vec![ModelMessage::user_text("go")], context(), ModelTier::Deep)
}

async fn next_until(
    events: &mut AgentLoopEvents,
    seen: &mut Vec<AgentLoopEvent>,
    wanted: impl Fn(&AgentLoopEvent) -> bool,
) {
    let waited = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = events.next().await {
            let found = wanted(&event);
            seen.push(event);
            if found {
                return true;
            }
        }
        false
    })
    .await;
    assert_eq!(waited, Ok(true), "the awaited event never came: {seen:?}");
}

async fn rest(events: AgentLoopEvents, seen: &mut Vec<AgentLoopEvent>) {
    let remaining: Vec<AgentLoopEvent> =
        tokio::time::timeout(Duration::from_secs(10), events.collect()).await.expect("the run ends");
    seen.extend(remaining);
}

fn is_note(prefix: &'static str) -> impl Fn(&AgentLoopEvent) -> bool {
    move |event| matches!(event, AgentLoopEvent::Note(note) if note.starts_with(prefix))
}

fn pausing_executor(holder: &Arc<OnceLock<AgentLoop>>) -> Arc<RecordingExecutor> {
    let executor = RecordingExecutor::new(spec("ui.click"));
    let holder = holder.clone();
    executor.set_body(move |call: ToolCall| {
        if call.id == "first" {
            holder.get().expect("the loop exists").pause();
        }
        async move { Ok(ToolResult::text(call.id, "ok", false)) }
    });
    executor
}

type HandlerResults = Arc<Mutex<Vec<Result<ToolResult, String>>>>;

struct NativeProvider {
    calls: Vec<ToolCall>,
    results: HandlerResults,
}

impl NativeProvider {
    fn new(calls: Vec<ToolCall>) -> Arc<Self> {
        Arc::new(Self { calls, results: Arc::default() })
    }
}

#[async_trait]
impl ModelProvider for NativeProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("native-test")
    }
    fn display_name(&self) -> String {
        "Native test".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::TOOLS | ModelCapabilities::STREAMING
    }
    fn executes_tools(&self) -> bool {
        true
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        Box::pin(futures::stream::empty())
    }
    fn stream_with_tools(&self, _request: ModelRequest, execute_tool: ToolExecutionHandler) -> EventStream {
        let calls = self.calls.clone();
        let results = self.results.clone();
        Box::pin(futures::stream::once(async move {
            for call in calls {
                let outcome = execute_tool(call).await;
                results.lock().unwrap().push(outcome.map_err(|error| format!("{error:?}")));
            }
            Ok(ModelEvent::Done(ModelStopReason::EndTurn))
        }))
    }
    async fn warm(&self) {}
}

struct SilentProvider {
    streaming: Arc<Notify>,
}

#[async_trait]
impl ModelProvider for SilentProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("silent-test")
    }
    fn display_name(&self) -> String {
        "Silent test".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::TOOLS | ModelCapabilities::STREAMING
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        let streaming = self.streaming.clone();
        Box::pin(futures::stream::once(async move {
            streaming.notify_one();
            std::future::pending::<()>().await;
            Ok(ModelEvent::Done(ModelStopReason::EndTurn))
        }))
    }
    async fn warm(&self) {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_pause_between_two_tools_in_one_turn_holds_the_second_tool() {
    let holder = Arc::new(OnceLock::new());
    let executor = pausing_executor(&holder);
    let provider = Arc::new(ScriptedProvider::new(vec![two_call_turn(), text_turn("Done")]));
    let loop_ = AgentLoop::new(provider, host(&executor), Budgets::default(), false);
    holder.set(loop_.clone()).ok();
    let mut events = run(&loop_);
    let mut seen = Vec::new();
    next_until(&mut events, &mut seen, is_note("paused after 1 tool calls")).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(executor.call_count(), 1, "the second tool of the turn ran while paused");
    loop_.resume();
    rest(events, &mut seen).await;
    assert_eq!(started(&seen), ["first", "second"]);
    assert_eq!(executor.call_count(), 2);
    assert_eq!(notes(&seen), ["paused after 1 tool calls", "resumed"]);
    assert_eq!(finish_reason(&seen), Some(AgentFinish::Completed));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_pause_between_two_native_tool_calls_holds_the_second_tool() {
    let holder = Arc::new(OnceLock::new());
    let executor = pausing_executor(&holder);
    let provider = NativeProvider::new(vec![call("first"), call("second")]);
    let loop_ = AgentLoop::new(provider.clone(), host(&executor), Budgets::default(), false);
    holder.set(loop_.clone()).ok();
    let mut events = run(&loop_);
    let mut seen = Vec::new();
    next_until(&mut events, &mut seen, is_note("paused after 1 tool calls")).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(executor.call_count(), 1, "the provider's second tool ran while paused");
    assert_eq!(started(&seen), ["first"]);
    loop_.resume();
    rest(events, &mut seen).await;
    assert_eq!(started(&seen), ["first", "second"]);
    assert_eq!(executor.call_count(), 2);
    assert_eq!(provider.results.lock().unwrap().iter().filter(|result| result.is_ok()).count(), 2);
    assert_eq!(finish_reason(&seen), Some(AgentFinish::Completed));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_stop_while_paused_between_tools_starts_no_further_tool() {
    for round in 0..30 {
        let holder = Arc::new(OnceLock::new());
        let executor = pausing_executor(&holder);
        let provider = Arc::new(ScriptedProvider::new(vec![two_call_turn(), text_turn("Done")]));
        let loop_ = AgentLoop::new(provider, host(&executor), Budgets::default(), false);
        holder.set(loop_.clone()).ok();
        let mut events = run(&loop_);
        let mut seen = Vec::new();
        next_until(&mut events, &mut seen, is_note("paused after 1 tool calls")).await;
        loop_.interrupt();
        rest(events, &mut seen).await;
        assert_eq!(started(&seen), ["first"], "round {round}: a tool started after Stop");
        assert_eq!(executor.call_count(), 1, "round {round}");
        assert!(
            !notes(&seen).contains(&"resumed".to_owned()),
            "round {round}: Stop was reported as a resume: {seen:?}"
        );
        assert_eq!(finish_reason(&seen), Some(AgentFinish::Interrupted), "round {round}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_stop_while_paused_at_the_turn_boundary_never_reports_resumed() {
    for round in 0..30 {
        let executor = RecordingExecutor::new(spec("ui.click"));
        let provider = Arc::new(ScriptedProvider::new(vec![two_call_turn(), text_turn("Done")]));
        let loop_ = AgentLoop::new(provider.clone(), host(&executor), Budgets::default(), true);
        let mut events = run(&loop_);
        let mut seen = Vec::new();
        next_until(&mut events, &mut seen, is_note("paused after 0 tool calls")).await;
        loop_.interrupt();
        rest(events, &mut seen).await;
        assert_eq!(notes(&seen), ["paused after 0 tool calls"], "round {round}: {seen:?}");
        assert!(provider.requests().is_empty(), "round {round}: the model was asked after Stop");
        assert_eq!(executor.call_count(), 0, "round {round}");
        assert_eq!(finish_reason(&seen), Some(AgentFinish::Interrupted), "round {round}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_stop_during_a_silent_stream_finishes_interrupted() {
    let streaming = Arc::new(Notify::new());
    let provider = Arc::new(SilentProvider { streaming: streaming.clone() });
    let executor = RecordingExecutor::new(spec("ui.click"));
    let loop_ = AgentLoop::new(provider, host(&executor), Budgets::default(), false);
    let events = run(&loop_);
    let collected = tokio::spawn(events.collect::<Vec<_>>());
    tokio::time::timeout(Duration::from_secs(10), streaming.notified()).await.expect("the provider streams");
    loop_.interrupt();
    let events = tokio::time::timeout(Duration::from_secs(5), collected)
        .await
        .expect("a stalled stream must not keep a stopped run alive")
        .unwrap();
    assert_eq!(finish_reason(&events), Some(AgentFinish::Interrupted));
}

#[tokio::test]
async fn test_provider_cancel_is_reported_as_interrupted_not_completed() {
    for turn in [
        vec![ModelEvent::Done(ModelStopReason::Cancelled)],
        vec![ModelEvent::TextDelta("Half an answer".into()), ModelEvent::Done(ModelStopReason::Cancelled)],
        vec![ModelEvent::ToolCall(call("first")), ModelEvent::Done(ModelStopReason::Cancelled)],
    ] {
        let executor = RecordingExecutor::new(spec("ui.click"));
        let provider = Arc::new(ScriptedProvider::new(vec![turn.clone(), text_turn("Done")]));
        let loop_ = AgentLoop::new(provider, host(&executor), Budgets::default(), false);
        let events: Vec<AgentLoopEvent> = run(&loop_).collect().await;
        assert_eq!(finish_reason(&events), Some(AgentFinish::Interrupted), "{turn:?}");
        assert_eq!(executor.call_count(), 0, "{turn:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_stop_drops_queued_steers() {
    let executor = RecordingExecutor::new(spec("ui.click"));
    let provider = Arc::new(ScriptedProvider::new(vec![text_turn("First"), text_turn("Second")]));
    let loop_ = AgentLoop::new(provider.clone(), host(&executor), Budgets::default(), false);
    loop_.steer("delete the drafts");
    loop_.interrupt();
    let events: Vec<AgentLoopEvent> = run(&loop_).collect().await;
    assert_eq!(finish_reason(&events), Some(AgentFinish::Completed));
    let request = provider.requests().first().cloned().expect("one request");
    assert!(
        !request.messages.contains(&ModelMessage::user_text("delete the drafts")),
        "a steer from before Stop reached the next run"
    );
    assert!(notes(&events).is_empty(), "{events:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_wall_clock_budget_is_checked_before_each_tool() {
    let executor = RecordingExecutor::new(spec("ui.click"));
    executor.set_body(|call: ToolCall| async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        Ok(ToolResult::text(call.id, "ok", false))
    });
    let provider = Arc::new(ScriptedProvider::new(vec![two_call_turn(), text_turn("Done")]));
    let loop_ = AgentLoop::new(provider.clone(), host(&executor), Budgets::new(100, Duration::from_millis(50)), false);
    let events: Vec<AgentLoopEvent> = run(&loop_).collect().await;
    assert_eq!(finish_reason(&events), Some(AgentFinish::BudgetTime));
    assert_eq!(started(&events), ["first"], "a tool started after the time budget ran out");
    assert_eq!(executor.call_count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_stop_during_a_native_tool_tells_the_provider_it_was_cancelled() {
    let holder: Arc<OnceLock<AgentLoop>> = Arc::new(OnceLock::new());
    let executor = RecordingExecutor::new(spec("ui.click"));
    {
        let holder = holder.clone();
        executor.set_body(move |call: ToolCall| {
            holder.get().expect("the loop exists").interrupt();
            async move { Ok(ToolResult::text(call.id, "ok", false)) }
        });
    }
    let provider = NativeProvider::new(vec![call("first"), call("second")]);
    let loop_ = AgentLoop::new(provider.clone(), host(&executor), Budgets::default(), false);
    holder.set(loop_.clone()).ok();
    let events: Vec<AgentLoopEvent> =
        tokio::time::timeout(Duration::from_secs(10), run(&loop_).collect()).await.expect("the run ends");
    assert_eq!(finish_reason(&events), Some(AgentFinish::Interrupted));
    assert_eq!(executor.call_count(), 1);
    let results = provider.results.lock().unwrap().clone();
    assert!(
        results.first().is_some_and(|result| result.as_ref().is_err_and(|error| error == "Cancelled")),
        "the provider was told a stopped tool succeeded: {results:?}"
    );
}
