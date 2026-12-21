mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use common::{RecordingExecutor, ScriptedProvider, tool_schema};
use futures::StreamExt;
use perry_brain::error::BrainError;
use perry_brain::http::event_stream;
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError,
    ModelProviderErrorKind, ModelRequest, ModelStopReason, ModelTier, ProviderId, ToolCall, ToolExecutionHandler,
    ToolSpec,
};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoop, AgentLoopEvent, Budgets};
use perry_brain::tools::tool_host::{PerryToolHost, ToolContext, ToolResult};

fn context() -> ToolContext {
    ToolContext::new(ToolSurface::Agent)
}

fn spec(name: &str, description: &str) -> ToolSpec {
    ToolSpec::new(name, description, tool_schema(Vec::new(), &[]))
}

fn host(executors: &[&Arc<RecordingExecutor>]) -> Arc<PerryToolHost> {
    Arc::new(PerryToolHost::new(executors.iter().map(|executor| (*executor).clone() as _).collect()))
}

fn new_loop(provider: &Arc<ScriptedProvider>, host: Arc<PerryToolHost>, budgets: Budgets, paused: bool) -> AgentLoop {
    AgentLoop::new(provider.clone(), host, budgets, paused)
}

fn make_loop(
    responses: Vec<Vec<ModelEvent>>,
    budgets: Budgets,
) -> (AgentLoop, Arc<ScriptedProvider>, Arc<RecordingExecutor>) {
    let provider = Arc::new(ScriptedProvider::new(responses));
    let executor = RecordingExecutor::new(spec("ui.click", "click"));
    let loop_ = new_loop(&provider, host(&[&executor]), budgets, false);
    (loop_, provider, executor)
}

async fn collect(
    loop_: &AgentLoop,
    system: &str,
    messages: Vec<ModelMessage>,
    context: ToolContext,
) -> Vec<AgentLoopEvent> {
    loop_.run(system, messages, context, ModelTier::Deep).collect().await
}

fn spawn_collect(loop_: &AgentLoop, messages: Vec<ModelMessage>) -> tokio::task::JoinHandle<Vec<AgentLoopEvent>> {
    let events = loop_.run("s", messages, context(), ModelTier::Deep);
    tokio::spawn(events.collect())
}

fn finish_reason(events: &[AgentLoopEvent]) -> Option<AgentFinish> {
    events
        .iter()
        .filter_map(|event| if let AgentLoopEvent::Finished(finish) = event { Some(finish.clone()) } else { None })
        .next_back()
}

fn failed(events: &[AgentLoopEvent]) -> bool {
    matches!(finish_reason(events), Some(AgentFinish::Failed(_)))
}

fn provider_error(events: &[AgentLoopEvent]) -> bool {
    matches!(finish_reason(events), Some(AgentFinish::ProviderError(_)))
}

fn click() -> ToolCall {
    ToolCall::new("t1", "ui.click", JsonValue::empty_object())
}

fn tool_turn(call: ToolCall) -> Vec<ModelEvent> {
    vec![ModelEvent::ToolCall(call), ModelEvent::Done(ModelStopReason::ToolUse)]
}

fn text_turn(text: &str) -> Vec<ModelEvent> {
    vec![ModelEvent::TextDelta(text.into()), ModelEvent::Done(ModelStopReason::EndTurn)]
}

fn sleeping_body(executor: &RecordingExecutor, millis: u64) {
    executor.set_body(move |call: ToolCall| async move {
        tokio::time::sleep(Duration::from_millis(millis)).await;
        Ok(ToolResult::text(call.id, "ok", false))
    });
}

#[tokio::test]
async fn test_text_model_receives_no_tools_and_cannot_dispatch_an_unexpected_call() {
    let call = ToolCall::new("unexpected", "files.write", JsonValue::empty_object());
    let provider = Arc::new(ScriptedProvider::with(vec![tool_turn(call.clone())], ModelCapabilities::STREAMING, None));
    let executor = RecordingExecutor::new(spec(&call.name, "write"));
    let loop_ = new_loop(&provider, host(&[&executor]), Budgets::default(), false);
    let events = collect(&loop_, "Perry", vec![ModelMessage::user_text("Hello")], context()).await;
    assert_eq!(provider.requests().first().map(|request| request.tools.clone()), Some(Vec::new()));
    assert_eq!(
        provider.requests().first().map(|request| request.system.clone()).as_deref(),
        Some("Perry"),
        "AgentLoop must send the assembled prompt unchanged"
    );
    assert_eq!(executor.call_count(), 0);
    assert!(failed(&events), "An unavailable tool must fail without effects");
}

#[tokio::test]
async fn test_tools_without_vision_keep_text_tools_and_reject_screen_actions() {
    let read = RecordingExecutor::new(spec("files.read", "read"));
    let screen = RecordingExecutor::new(
        spec("ui.click", "click").requiring(ModelCapabilities::TOOLS | ModelCapabilities::VISION),
    );
    let provider = Arc::new(ScriptedProvider::new(vec![
        tool_turn(ToolCall::new("read", read.spec.name.clone(), JsonValue::empty_object())),
        tool_turn(ToolCall::new("screen", screen.spec.name.clone(), JsonValue::empty_object())),
    ]));
    let loop_ = new_loop(&provider, host(&[&read, &screen]), Budgets::default(), false);
    let events = collect(&loop_, "Perry", Vec::new(), context()).await;
    assert_eq!(
        provider.requests().first().map(|request| request
            .tools
            .iter()
            .map(|tool| tool.name.clone())
            .collect::<Vec<_>>()),
        Some(vec![read.spec.name.clone()])
    );
    assert_eq!(
        provider.requests().first().map(|request| request.system.clone()).as_deref(),
        Some("Perry"),
        "AgentLoop must send the assembled prompt unchanged"
    );
    assert_eq!(read.call_count(), 1);
    assert_eq!(screen.call_count(), 0);
    assert!(failed(&events), "Screen access must remain gated");
}

#[tokio::test]
async fn test_image_context_never_reaches_text_only_model() {
    let provider = Arc::new(ScriptedProvider::with(vec![text_turn("Answer")], ModelCapabilities::STREAMING, None));
    let loop_ = new_loop(&provider, Arc::new(PerryToolHost::new(Vec::new())), Budgets::default(), false);
    let events = collect(
        &loop_,
        "Perry",
        vec![ModelMessage::User(vec![ModelContentPart::image(vec![1], "image/png")])],
        context(),
    )
    .await;
    assert!(provider.requests().is_empty());
    assert!(failed(&events), "Images require a capable model");
}

struct UnexpectedNativeCallProvider;

#[async_trait]
impl ModelProvider for UnexpectedNativeCallProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("native-test")
    }
    fn display_name(&self) -> String {
        "Native test".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::STREAMING
    }
    fn executes_tools(&self) -> bool {
        true
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        Box::pin(futures::stream::empty())
    }
    fn stream_with_tools(&self, _request: ModelRequest, execute_tool: ToolExecutionHandler) -> EventStream {
        event_stream(move |sink| async move {
            execute_tool(ToolCall::new("unexpected", "files.write", JsonValue::empty_object())).await?;
            sink.send(ModelEvent::Done(ModelStopReason::EndTurn));
            Ok(())
        })
    }
    async fn warm(&self) {}
}

#[tokio::test]
async fn test_native_provider_cannot_bypass_capability_gate() {
    let executor = RecordingExecutor::new(spec("files.write", "write"));
    let loop_ = AgentLoop::new(Arc::new(UnexpectedNativeCallProvider), host(&[&executor]), Budgets::default(), false);
    let events = collect(&loop_, "Perry", Vec::new(), context()).await;
    assert_eq!(executor.call_count(), 0);
    assert!(failed(&events), "Native calls must use the same gate");
}

#[tokio::test]
async fn test_incomplete_streams_never_complete_or_dispatch_tools() {
    let call = ToolCall::new("unfinished", "ui.click", JsonValue::empty_object());
    let cases: Vec<Vec<ModelEvent>> = vec![
        Vec::new(),
        vec![ModelEvent::TextDelta("Partial answer".into())],
        vec![ModelEvent::ToolCall(call.clone())],
        vec![ModelEvent::ToolCall(call.clone()), ModelEvent::Done(ModelStopReason::Other("incomplete".into()))],
        vec![ModelEvent::Done(ModelStopReason::ToolUse)],
        vec![ModelEvent::ToolCall(call.clone()), ModelEvent::Done(ModelStopReason::EndTurn)],
    ];
    for response in cases {
        let (loop_, _, executor) = make_loop(vec![response.clone()], Budgets::default());
        let events = collect(&loop_, "Perry", Vec::new(), context()).await;
        assert!(failed(&events), "Incomplete response reported success: {response:?}");
        assert_eq!(executor.call_count(), 0);
    }
}

#[tokio::test]
async fn test_context_budget_includes_unicode_tools_and_tool_results() {
    let call = ToolCall::new("read", "files.read", JsonValue::empty_object());
    let executor = RecordingExecutor::new(spec("files.read", "Read fixture"));
    executor.set_body(|call: ToolCall| async move { Ok(ToolResult::text(call.id, "🪴".repeat(2000), false)) });
    let provider = Arc::new(ScriptedProvider::with(
        vec![tool_turn(call), text_turn("Must not dispatch")],
        ModelCapabilities::TOOLS | ModelCapabilities::STREAMING,
        Some(4096),
    ));
    let loop_ = new_loop(&provider, host(&[&executor]), Budgets::default(), false);
    let events = collect(&loop_, "Read", vec![ModelMessage::user_text("Read the fixture")], context()).await;
    assert!(provider_error(&events), "Expected context failure");
    assert_eq!(provider.requests().len(), 1);
    assert_eq!(provider.requests().first().map(|request| request.max_output_tokens), Some(1024));
    assert_eq!(executor.call_count(), 1);

    let oversized = RecordingExecutor::new(spec("files.read", &"x".repeat(8000)));
    let unused = Arc::new(ScriptedProvider::with(
        vec![vec![ModelEvent::Done(ModelStopReason::EndTurn)]],
        ModelCapabilities::TOOLS | ModelCapabilities::STREAMING,
        Some(4096),
    ));
    let second = new_loop(&unused, host(&[&oversized]), Budgets::default(), false);
    let rejected = collect(&second, "Read", Vec::new(), context()).await;
    assert!(provider_error(&rejected), "Tool schemas must count toward capacity");
    assert!(unused.requests().is_empty());
    assert_eq!(oversized.call_count(), 0);
}

#[tokio::test]
async fn test_text_only_turn() {
    let (loop_, provider, _) = make_loop(
        vec![vec![
            ModelEvent::TextDelta("Hello".into()),
            ModelEvent::TextDelta(" there".into()),
            ModelEvent::Done(ModelStopReason::EndTurn),
        ]],
        Budgets::default(),
    );
    let events = collect(&loop_, "s", Vec::new(), context()).await;
    assert_eq!(finish_reason(&events), Some(AgentFinish::Completed));
    assert_eq!(provider.requests().len(), 1);
}

fn clicking_turns() -> Vec<Vec<ModelEvent>> {
    vec![
        vec![
            ModelEvent::TextDelta("Clicking.".into()),
            ModelEvent::ToolCall(click()),
            ModelEvent::Done(ModelStopReason::ToolUse),
        ],
        text_turn("Done."),
    ]
}

#[tokio::test]
async fn test_tool_call_round_trip() {
    let (loop_, provider, executor) = make_loop(clicking_turns(), Budgets::default());
    let events = collect(&loop_, "s", vec![ModelMessage::user_text("go")], context()).await;
    assert_eq!(finish_reason(&events), Some(AgentFinish::Completed));
    assert_eq!(executor.call_count(), 1);
    assert_eq!(provider.requests().len(), 2);
    let second = provider.requests()[1].messages.clone();
    assert!(second.contains(&ModelMessage::assistant("Clicking.", vec![click()])));
    assert!(second.contains(&ModelMessage::tool_result("t1", vec![ModelContentPart::text("ok")], false)));
}

#[tokio::test]
async fn test_text_after_a_tool_call_starts_a_new_paragraph() {
    let (loop_, _, _) = make_loop(clicking_turns(), Budgets::default());
    let events = collect(&loop_, "s", vec![ModelMessage::user_text("go")], context()).await;
    let shown: String = events
        .iter()
        .filter_map(|event| if let AgentLoopEvent::TextDelta(delta) = event { Some(delta.as_str()) } else { None })
        .collect();
    assert_eq!(shown, "Clicking.\n\nDone.");
}

#[tokio::test]
async fn test_steer_injected_at_boundary() {
    let provider = Arc::new(ScriptedProvider::new(vec![tool_turn(click()), text_turn("ok")]));
    let executor = RecordingExecutor::new(spec("ui.click", "c"));
    sleeping_body(&executor, 80);
    let loop_ = new_loop(&provider, host(&[&executor]), Budgets::default(), false);
    let task = spawn_collect(&loop_, Vec::new());
    tokio::time::sleep(Duration::from_millis(20)).await;
    loop_.steer("also add pricing");
    let events = task.await.unwrap();
    assert_eq!(finish_reason(&events), Some(AgentFinish::Completed));
    assert!(provider.requests()[1].messages.contains(&ModelMessage::user_text("also add pricing")));
}

#[tokio::test]
async fn test_interrupt_during_tool_calls() {
    let provider = Arc::new(ScriptedProvider::new((0..100).map(|_| tool_turn(click())).collect()));
    let executor = RecordingExecutor::new(spec("ui.click", "c"));
    sleeping_body(&executor, 5);
    let loop_ = new_loop(&provider, host(&[&executor]), Budgets::tool_calls(90), false);
    let task = spawn_collect(&loop_, Vec::new());
    tokio::time::sleep(Duration::from_millis(50)).await;
    loop_.interrupt();
    let events = task.await.unwrap();
    assert_eq!(finish_reason(&events), Some(AgentFinish::Interrupted));
}

#[tokio::test]
async fn test_tool_call_budget() {
    let (loop_, _, _) = make_loop((0..10).map(|_| tool_turn(click())).collect(), Budgets::tool_calls(2));
    let events = collect(&loop_, "s", Vec::new(), context()).await;
    assert_eq!(finish_reason(&events), Some(AgentFinish::BudgetToolCalls));
}

#[tokio::test]
async fn test_pause_holds_at_boundary_until_resumed() {
    let provider = Arc::new(ScriptedProvider::new(vec![
        vec![ModelEvent::ToolCall(click()), ModelEvent::ToolCall(click()), ModelEvent::Done(ModelStopReason::ToolUse)],
        text_turn("Done"),
    ]));
    let executor = RecordingExecutor::new(spec("ui.click", "c"));
    sleeping_body(&executor, 10);
    let loop_ = new_loop(&provider, host(&[&executor]), Budgets::default(), false);
    let task = spawn_collect(&loop_, Vec::new());
    tokio::time::sleep(Duration::from_millis(20)).await;
    loop_.pause();
    tokio::time::sleep(Duration::from_millis(50)).await;
    loop_.resume();
    let events = task.await.unwrap();
    assert_eq!(finish_reason(&events), Some(AgentFinish::Completed));
    assert!(events.iter().any(|event| matches!(event, AgentLoopEvent::Note(note) if note.starts_with("paused after"))));
    assert_eq!(executor.call_count(), 2);
}

#[tokio::test]
async fn test_loop_created_paused_runs_no_tool_until_resumed() {
    let provider = Arc::new(ScriptedProvider::new(vec![tool_turn(click()), text_turn("Done")]));
    let executor = RecordingExecutor::new(spec("ui.click", "c"));
    let loop_ = new_loop(&provider, host(&[&executor]), Budgets::default(), true);
    let task = spawn_collect(&loop_, Vec::new());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(executor.call_count(), 0);
    loop_.resume();
    let events = task.await.unwrap();
    assert_eq!(finish_reason(&events), Some(AgentFinish::Completed));
    assert_eq!(executor.call_count(), 1);
}

#[tokio::test]
async fn test_interrupt_while_paused_finishes_interrupted() {
    let provider = Arc::new(ScriptedProvider::new(vec![
        vec![ModelEvent::ToolCall(click()), ModelEvent::ToolCall(click()), ModelEvent::Done(ModelStopReason::ToolUse)],
        text_turn("Done"),
    ]));
    let executor = RecordingExecutor::new(spec("ui.click", "c"));
    let (running_tx, mut running_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
    executor.set_body(move |call: ToolCall| {
        let running = running_tx.clone();
        let mut gate = gate_rx.clone();
        async move {
            let _ = running.send(());
            let _ = gate.wait_for(|open| *open).await;
            Ok(ToolResult::text(call.id, "ok", false))
        }
    });
    let loop_ = new_loop(&provider, host(&[&executor]), Budgets::default(), false);
    let task = spawn_collect(&loop_, Vec::new());
    running_rx.recv().await.expect("tool calls in flight");
    loop_.pause();
    loop_.interrupt();
    gate_tx.send_replace(true);
    let events = task.await.unwrap();
    assert_eq!(finish_reason(&events), Some(AgentFinish::Interrupted));
}

#[test]
fn test_only_the_latest_two_screens_keep_their_images_and_elements() {
    let screen = ModelContentPart::image(vec![1], "image/jpeg");
    let elements = "{\"id\":\"e1\"}".repeat(100);
    let messages = vec![
        ModelMessage::user_text("goal"),
        ModelMessage::tool_result("a", vec![ModelContentPart::text(elements.clone()), screen.clone()], false),
        ModelMessage::tool_result("read", vec![ModelContentPart::text(elements.clone())], false),
        ModelMessage::tool_result("b", vec![ModelContentPart::text(elements.clone()), screen.clone()], false),
        ModelMessage::tool_result("c", vec![ModelContentPart::text(elements), screen], false),
    ];
    let trimmed = AgentLoop::trimming_stale_observations(&messages, 2);
    let ModelMessage::ToolResult { content: oldest, .. } = &trimmed[1] else { panic!() };
    let Some(ModelContentPart::Text(note)) = oldest.first() else { panic!() };
    assert_eq!(oldest.len(), 1);
    assert!(note.chars().count() < 500);
    assert!(note.contains("stale"));
    assert_eq!(trimmed[2..], messages[2..]);
}

async fn fails_without_calls(text: &str, tool: &str, context: ToolContext) -> (bool, usize) {
    let executor = RecordingExecutor::new(spec(tool, "tool"));
    let provider = Arc::new(ScriptedProvider::new(vec![text_turn(text)]));
    let loop_ = new_loop(&provider, host(&[&executor]), Budgets::default(), false);
    let events = collect(&loop_, "s", Vec::new(), context).await;
    (failed(&events), executor.call_count())
}

async fn finish_for(text: &str, tool: &str, context: ToolContext) -> Option<AgentFinish> {
    let executor = RecordingExecutor::new(spec(tool, "tool"));
    let provider = Arc::new(ScriptedProvider::new(vec![text_turn(text)]));
    let loop_ = new_loop(&provider, host(&[&executor]), Budgets::default(), false);
    finish_reason(&collect(&loop_, "s", Vec::new(), context).await)
}

#[tokio::test]
async fn test_fabricated_tool_transcript_fails_instead_of_completing() {
    let fabricated = "files.list(\"/tmp\")\n[Observation: The folder contains 5 files.]\nResult: 5 files found.";
    let (failed, calls) = fails_without_calls(fabricated, "files.list", context()).await;
    assert_eq!(calls, 0);
    assert!(failed, "A fake tool transcript must not record as completed");
}

#[tokio::test]
async fn test_fabricated_call_syntax_fails_even_without_tool_capability() {
    let executor = RecordingExecutor::new(spec("files.list", "list"));
    let provider = Arc::new(ScriptedProvider::with(
        vec![text_turn("files.list(\"/tmp\") — 5 files")],
        ModelCapabilities::STREAMING,
        None,
    ));
    let loop_ = new_loop(&provider, host(&[&executor]), Budgets::default(), false);
    let events = collect(&loop_, "s", Vec::new(), context()).await;
    assert!(failed(&events), "A fabricated call must fail even when no tools were offered");
}

#[tokio::test]
async fn test_fabricated_action_claim_fails_instead_of_completing() {
    let fabricated = "**Action completed:** File drill-proof.txt created in /tmp/workspace with content hello.";
    let (failed, calls) = fails_without_calls(fabricated, "files.write", context()).await;
    assert_eq!(calls, 0);
    assert!(failed, "A fabricated action claim must not record as completed");
}

#[tokio::test]
async fn test_fabricated_denial_claim_fails_instead_of_completing() {
    let (failed, calls) = fails_without_calls(
        "Action not completed: The file creation action was not approved.",
        "files.write",
        context(),
    )
    .await;
    assert_eq!(calls, 0);
    assert!(failed, "A fabricated approval-denial claim must not record as completed");
}

#[tokio::test]
async fn test_capitalized_parenless_tool_line_fails_instead_of_completing() {
    let fabricated = "Files.list files.list drill-alpha.txt drill-beta.txt\n\nFiles.create drill-alpha.txt\nFiles.create drill-beta.txt\n\nEach file now contains the word perry.";
    let (failed, calls) = fails_without_calls(fabricated, "files.create", context()).await;
    assert_eq!(calls, 0);
    assert!(failed, "Capitalized paren-less tool lines must not record as completed");
}

#[tokio::test]
async fn test_bulleted_fake_tool_lines_fail_instead_of_completing() {
    let fabricated = "Plan:\n- files.create(\"a.txt\")\n- files.create(\"b.txt\")\nDone — both files were created.";
    let (failed, calls) = fails_without_calls(fabricated, "files.create", context()).await;
    assert_eq!(calls, 0);
    assert!(failed, "Bulleted fake tool lines must not record as completed");
}

#[tokio::test]
async fn test_mid_sentence_tool_mention_still_completes() {
    let finish =
        finish_for("I cannot do that here — normally the files.create tool would do it.", "files.create", context())
            .await;
    assert_eq!(finish, Some(AgentFinish::Completed));
}

#[tokio::test]
async fn test_fake_listing_with_reversed_claim_fails_instead_of_completing() {
    let fabricated = "/Users/x/Library/Application Support/Perry/workspace:\n  drill-alpha.txt: \"perry\"\n  drill-beta.txt: \"perry\"\n  drill-gamma.txt: \"perry\"\n\nFiles created as requested.";
    let (failed, calls) = fails_without_calls(fabricated, "files.create", context()).await;
    assert_eq!(calls, 0);
    assert!(failed, "A fake listing plus reversed-order claim must not record as completed");
}

#[tokio::test]
async fn test_postcondition_state_claim_fails_instead_of_completing() {
    let (failed, calls) =
        fails_without_calls("Done.\n\nEach file now contains the word perry.", "files.create", context()).await;
    assert_eq!(calls, 0);
    assert!(failed, "A postcondition state claim must not record as completed");
}

#[tokio::test]
async fn test_bracketed_tool_labels_and_midline_calls_fail_instead_of_completing() {
    let fabricated = "[Files.list]\nlist = files.list(\"/tmp/workspace\")\n\n[UI.action]\naction = files.create(\"a.txt\", content = \"perry\")\n\nThe three files were created.";
    let (failed, calls) = fails_without_calls(fabricated, "files.create", context()).await;
    assert_eq!(calls, 0);
    assert!(failed, "Bracketed tool labels and mid-line call syntax must not record as completed");
}

#[tokio::test]
async fn test_unattended_awaiting_approval_fails_instead_of_parking() {
    let (failed, _) = fails_without_calls(
        "The change is ready and awaiting your approval.",
        "files.write",
        context().unattended(true),
    )
    .await;
    assert!(failed, "An approval wait on an unattended turn must fail");
}

#[tokio::test]
async fn test_attended_awaiting_approval_still_completes() {
    let finish = finish_for("The change is ready and awaiting your approval.", "files.write", context()).await;
    assert_eq!(finish, Some(AgentFinish::Completed));
}

#[tokio::test]
async fn test_unattended_question_turn_fails_instead_of_parking() {
    let (failed, _) = fails_without_calls(
        "Please confirm the following action: Create drill.txt. Do you want to proceed?",
        "files.write",
        context().unattended(true),
    )
    .await;
    assert!(failed, "An unanswerable question on an unattended turn must fail");
}

#[tokio::test]
async fn test_attended_question_turn_still_completes() {
    let finish = finish_for("Which folder should I use?", "files.write", context()).await;
    assert_eq!(finish, Some(AgentFinish::Completed));
}

#[tokio::test]
async fn test_plain_answer_without_action_claims_still_completes() {
    let finish = finish_for("The workspace listing is empty — nothing was found.", "files.list", context()).await;
    assert_eq!(finish, Some(AgentFinish::Completed));
}

#[tokio::test]
async fn test_tool_name_mention_after_real_calls_still_completes() {
    let (loop_, _, executor) = make_loop(vec![tool_turn(click()), text_turn("ui.click ran fine.")], Budgets::default());
    let events = collect(&loop_, "s", Vec::new(), context()).await;
    assert_eq!(executor.call_count(), 1);
    assert_eq!(finish_reason(&events), Some(AgentFinish::Completed));
}

struct Failing;

#[async_trait]
impl ModelProvider for Failing {
    fn id(&self) -> ProviderId {
        ProviderId::new("failing")
    }
    fn display_name(&self) -> String {
        "F".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::NONE
    }
    fn stream(&self, _request: ModelRequest) -> EventStream {
        Box::pin(futures::stream::iter([Err(BrainError::Provider(ModelProviderError::new(
            ModelProviderErrorKind::Network,
            ProviderId::new("failing"),
            "offline",
        )))]))
    }
    async fn warm(&self) {}
}

#[tokio::test]
async fn test_provider_error_finishes_cleanly() {
    let loop_ = AgentLoop::new(Arc::new(Failing), Arc::new(PerryToolHost::new(Vec::new())), Budgets::default(), false);
    let events = collect(&loop_, "s", Vec::new(), context()).await;
    assert!(provider_error(&events), "expected providerError, got {:?}", finish_reason(&events));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_no_tool_call_starts_after_stop_returns() {
    for round in 0..40u64 {
        let busy_turn: Vec<ModelEvent> = (0..20)
            .map(|index| {
                ModelEvent::ToolCall(ToolCall::new(format!("t{index}"), "ui.click", JsonValue::empty_object()))
            })
            .chain([ModelEvent::Done(ModelStopReason::ToolUse)])
            .collect();
        let provider = Arc::new(ScriptedProvider::new((0..40).map(|_| busy_turn.clone()).collect()));
        let executor = RecordingExecutor::new(spec("ui.click", "c"));
        let entered = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::new(AtomicBool::new(false));
        let late_entries = Arc::new(Mutex::new(Vec::new()));
        {
            let entered = entered.clone();
            let stopped = stopped.clone();
            let late_entries = late_entries.clone();
            executor.set_body(move |call: ToolCall| {
                let index = entered.fetch_add(1, Ordering::SeqCst) + 1;
                if stopped.load(Ordering::SeqCst) {
                    late_entries.lock().unwrap().push(index);
                }
                async move { Ok(ToolResult::text(call.id, "ok", false)) }
            });
        }
        let loop_ = new_loop(&provider, host(&[&executor]), Budgets::tool_calls(1000), false);
        let task = spawn_collect(&loop_, Vec::new());

        let stopper = {
            let loop_ = loop_.clone();
            let entered = entered.clone();
            let stopped = stopped.clone();
            std::thread::spawn(move || {
                let target = 1 + (round * 7) % 30;
                while entered.load(Ordering::SeqCst) < target as usize {
                    std::hint::spin_loop();
                }
                loop_.interrupt();
                stopped.store(true, Ordering::SeqCst);
                entered.load(Ordering::SeqCst)
            })
        };
        let entered_when_stopped = tokio::task::spawn_blocking(move || stopper.join().unwrap()).await.unwrap();
        let events =
            tokio::time::timeout(Duration::from_secs(15), task).await.expect("the run ends after Stop").unwrap();

        let started = events.iter().filter(|event| matches!(event, AgentLoopEvent::ToolCallStarted(_))).count();
        assert_eq!(
            finish_reason(&events),
            Some(AgentFinish::Interrupted),
            "round {round}: Stop must never report completed"
        );
        assert!(executor.call_count() <= started, "round {round}: a tool ran without being admitted");
        assert!(
            executor.call_count() <= entered_when_stopped + 1,
            "round {round}: {} tool calls ran, but only {entered_when_stopped} had entered when Stop returned; \
             at most one may have been admitted before Stop and entered after it",
            executor.call_count()
        );
        assert!(
            late_entries.lock().unwrap().len() <= 1,
            "round {round}: tool calls entered after Stop: {:?}",
            late_entries.lock().unwrap()
        );
    }
}
