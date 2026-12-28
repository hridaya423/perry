mod common;

use std::collections::BTreeMap;
use std::path::Path;

use base64::Engine;
use common::{drain, fake_executable};
use perry_brain::brain_model_defaults::catalog;
use perry_brain::error::BrainError;
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::mcp::scope::McpScope;
use perry_brain::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderErrorKind, ModelRequest, ModelStopReason,
    ModelTier, ProviderId,
};
use perry_brain::providers::claude_code::{ClaudeCodeProvider, StreamEvent};

fn claude_code() -> ProviderId {
    ProviderId::new(ProviderId::CLAUDE_CODE)
}

#[test]
fn test_top_level_text_deltas_stream_and_nested_agent_text_is_ignored() {
    let top = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}},"parent_tool_use_id":null}"#;
    let nested = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"x"}},"parent_tool_use_id":"toolu_1"}"#;
    let Some(StreamEvent::Model(ModelEvent::TextDelta(text))) = ClaudeCodeProvider::event(top, &claude_code()) else {
        panic!("expected a text delta")
    };
    assert_eq!(text, "hi");
    assert!(ClaudeCodeProvider::event(nested, &claude_code()).is_none());
}

#[test]
fn test_result_maps_to_done_or_failure() {
    let success = r#"{"type":"result","subtype":"success","is_error":false,"stop_reason":"end_turn","result":"ok"}"#;
    let Some(StreamEvent::Done(ModelStopReason::EndTurn)) = ClaudeCodeProvider::event(success, &claude_code()) else {
        panic!("expected end of turn")
    };
    let failure =
        r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}"#;
    let Some(StreamEvent::Failure(BrainError::Provider(error))) = ClaudeCodeProvider::event(failure, &claude_code())
    else {
        panic!("expected a failure")
    };
    assert_eq!(error.kind, ModelProviderErrorKind::Unauthenticated);
}

#[test]
fn test_input_carries_earlier_turns_as_text_and_the_latest_image() {
    let line = ClaudeCodeProvider::input_line(&[
        ModelMessage::user_text("What is this?"),
        ModelMessage::assistant("A chart.", Vec::new()),
        ModelMessage::User(vec![ModelContentPart::text("And now?"), ModelContentPart::image(vec![1, 2], "image/png")]),
    ]);
    let payload = JsonValue::parse(&line).unwrap();
    let content = payload.at("message").at("content").arr().unwrap();
    assert_eq!(content.len(), 3);
    assert_eq!(content[0].at("text").str(), Some("Earlier in this conversation:\nUser: What is this?\nYou: A chart."));
    assert_eq!(content[1].at("text").str(), Some("And now?"));
    assert_eq!(
        content[2].at("source").at("data").str(),
        Some(base64::engine::general_purpose::STANDARD.encode([1u8, 2]).as_str())
    );
}

#[test]
fn test_tool_arguments_allow_only_the_turn_tools_through_the_perry_server() {
    let scope = McpScope::new("/tmp/s.sock", "t0k", || {});
    let arguments = ClaudeCodeProvider::tool_arguments(
        Path::new("/Apps/Perry.app/Contents/MacOS/perry-mcp"),
        &scope,
        &BTreeMap::from([
            ("screen_observe".to_owned(), "screen.observe".to_owned()),
            ("files_read".to_owned(), "files.read".to_owned()),
        ]),
    );
    assert_eq!(arguments[2], "--allowedTools");
    assert_eq!(arguments[3], "mcp__perry__files_read,mcp__perry__screen_observe");
    let config = JsonValue::parse(arguments[1].as_bytes()).unwrap();
    assert_eq!(config.at("mcpServers").at("perry").at("env").at("PERRY_MCP_TOKEN").str(), Some("t0k"));
    assert!(ClaudeCodeProvider::base_arguments("", None, None).contains(&"--strict-mcp-config".to_owned()));
    let fast = ClaudeCodeProvider::base_arguments(
        "",
        Some(&catalog::claude_code().fast),
        Some(ClaudeCodeProvider::effort(ModelTier::Fast)),
    );
    assert_eq!(fast[fast.len() - 4..], ["--model", "claude-haiku-5-5", "--effort", "low"]);
    assert_eq!(ClaudeCodeProvider::effort(ModelTier::Deep), "medium");
}

#[tokio::test]
async fn test_streams_text_from_the_cli_and_fails_when_it_exits_without_a_result() {
    let ok = fake_executable("claude-ok");
    let events = drain(
        ClaudeCodeProvider::new(&ok.path, None, None).stream(ModelRequest::new(vec![ModelMessage::user_text("hi")])),
    )
    .await
    .unwrap();
    let text: String = events
        .iter()
        .filter_map(|event| if let ModelEvent::TextDelta(delta) = event { Some(delta.as_str()) } else { None })
        .collect();
    let done = events.iter().any(|event| matches!(event, ModelEvent::Done(ModelStopReason::EndTurn)));
    assert_eq!(text, "Hello");
    assert!(done);

    let broken = fake_executable("claude-broken");
    match drain(
        ClaudeCodeProvider::new(&broken.path, None, None)
            .stream(ModelRequest::new(vec![ModelMessage::user_text("hi")])),
    )
    .await
    {
        Ok(events) => panic!("expected a failure, got {events:?}"),
        Err(BrainError::Provider(error)) => {
            assert_eq!(error.kind, ModelProviderErrorKind::Unavailable);
            assert!(error.message.contains("boom"));
        }
        Err(other) => panic!("expected a provider error, got {other:?}"),
    }
}

#[tokio::test]
async fn test_a_prepared_process_answers_only_a_request_that_matches_it() {
    let ok = fake_executable("claude-ok");
    let provider = ClaudeCodeProvider::new(&ok.path, None, None);
    let request = ModelRequest::new(vec![ModelMessage::user_text("hi")]).system("Be brief.");
    provider.prepare(&request);
    provider.drop_spare();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!provider.is_ready(), "one dropped while still starting must not be kept");
    provider.prepare(&request);
    while !provider.is_ready() {
        tokio::task::yield_now().await;
    }
    // With the program moved away, only the process already started can answer.
    std::fs::rename(&ok.path, ok.path.with_extension("moved")).unwrap();
    assert!(drain(provider.stream(request.clone().system("Be long."))).await.is_err());
    assert!(drain(provider.stream(request)).await.is_ok());
}
