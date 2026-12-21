mod common;

use std::sync::Arc;

use common::{
    FixtureLineStreaming, drain, drain_partial, obj, preset, provider_failure, s, sample_request, sample_tool,
    stop_reason, text, tool_calls,
};
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderErrorKind, ModelRequest, ModelStopReason,
    ModelTier, ToolCall,
};
use perry_brain::providers::http_model_provider::HttpModelProvider;

fn provider(transport: Arc<FixtureLineStreaming>) -> HttpModelProvider {
    preset("anthropic", None, "sk-ant-test", transport)
}

#[tokio::test]
async fn test_truncated_stream_does_not_invent_completion() {
    let body = "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Partial\"}}\n\n";
    let (received, error) =
        drain_partial(provider(FixtureLineStreaming::new(200, vec![], body)).stream(sample_request(vec![]))).await;
    match error {
        Some(perry_brain::error::BrainError::Provider(error)) => {
            assert_eq!(error.kind, ModelProviderErrorKind::Malformed)
        }
        other => panic!("A truncated stream must fail: {other:?}"),
    }
    assert_eq!(text(&received), "Partial");
    assert!(stop_reason(&received).is_none());
}

#[tokio::test]
async fn test_request_body_shape() {
    let transport = FixtureLineStreaming::fixture(200, vec![], "anthropic-text");
    let request = ModelRequest::new(vec![
        ModelMessage::User(vec![ModelContentPart::text("hi"), ModelContentPart::image(vec![3], "image/jpeg")]),
        ModelMessage::assistant("hello", vec![ToolCall::new("toolu_1", "get_weather", obj([("city", s("Paris"))]))]),
        ModelMessage::tool_result("toolu_1", vec![ModelContentPart::text("sunny")], false),
    ])
    .system("be terse")
    .tools(vec![sample_tool()])
    .tier(ModelTier::Deep);
    drain(provider(transport.clone()).stream(request)).await.unwrap();
    let request = transport.requests().first().cloned().unwrap();
    assert_eq!(request.url.path(), "/v1/messages");
    assert_eq!(request.header("x-api-key"), Some("sk-ant-test"));
    assert_eq!(request.header("anthropic-version"), Some("2023-06-01"));
    let body = request.body_json().unwrap();
    assert_eq!(body.at("model"), Some(&s("claude-sonnet-5-5")));
    assert_eq!(body.at("system"), Some(&s("be terse")));
    assert_eq!(body.at("stream"), Some(&JsonValue::Bool(true)));
    let messages = body.at("messages").arr().unwrap();
    assert_eq!(messages[0].at("role"), Some(&s("user")));
    assert_eq!(messages[0].at("content").arr().unwrap()[1].at("type"), Some(&s("image")));
    assert_eq!(messages[0].at("content").arr().unwrap()[1].at("source").at("type"), Some(&s("base64")));
    assert_eq!(messages[1].at("role"), Some(&s("assistant")));
    assert_eq!(messages[1].at("content").arr().unwrap()[1].at("type"), Some(&s("tool_use")));
    assert_eq!(messages[2].at("content").arr().unwrap()[0].at("type"), Some(&s("tool_result")));
    assert_eq!(messages[2].at("content").arr().unwrap()[0].at("tool_use_id"), Some(&s("toolu_1")));
    assert_eq!(body.at("tools").arr().unwrap()[0].at("name"), Some(&s("get_weather")));
    assert!(body.at("tools").arr().unwrap()[0].at("input_schema").is_some());
}

#[tokio::test]
async fn test_text_stream() {
    let events =
        drain(provider(FixtureLineStreaming::fixture(200, vec![], "anthropic-text")).stream(sample_request(vec![])))
            .await
            .unwrap();
    assert_eq!(text(&events), "Hello there");
    assert!(events.contains(&ModelEvent::Usage { input_tokens: 15, output_tokens: 6 }));
    assert_eq!(stop_reason(&events), Some(ModelStopReason::EndTurn));
}

#[tokio::test]
async fn test_fragmented_tool_call() {
    let events = drain(
        provider(FixtureLineStreaming::fixture(200, vec![], "anthropic-toolcall")).stream(sample_request(vec![])),
    )
    .await
    .unwrap();
    let calls = tool_calls(&events);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, "toolu_1");
    assert_eq!(calls[0].arguments.at("city"), Some(&s("Paris")));
    assert_eq!(stop_reason(&events), Some(ModelStopReason::ToolUse));
}

#[tokio::test]
async fn test_two_parallel_tool_calls() {
    let events = drain(
        provider(FixtureLineStreaming::fixture(200, vec![], "anthropic-two-toolcalls")).stream(sample_request(vec![])),
    )
    .await
    .unwrap();
    assert_eq!(
        tool_calls(&events).iter().map(|call| call.name.as_str()).collect::<Vec<_>>(),
        ["get_weather", "get_time"]
    );
    assert_eq!(stop_reason(&events), Some(ModelStopReason::ToolUse));
}

#[tokio::test]
async fn test_max_tokens() {
    let events = drain(
        provider(FixtureLineStreaming::fixture(200, vec![], "anthropic-maxtokens")).stream(sample_request(vec![])),
    )
    .await
    .unwrap();
    assert_eq!(stop_reason(&events), Some(ModelStopReason::MaxTokens));
}

#[tokio::test]
async fn test_malformed_tool_arguments() {
    let error = provider_failure(
        provider(FixtureLineStreaming::fixture(200, vec![], "anthropic-malformed")).stream(sample_request(vec![])),
    )
    .await;
    assert_eq!(error.kind, ModelProviderErrorKind::Malformed);
}

#[tokio::test]
async fn test_error_event() {
    let error = provider_failure(
        provider(FixtureLineStreaming::fixture(200, vec![], "anthropic-error")).stream(sample_request(vec![])),
    )
    .await;
    assert!(error.message.contains("overloaded"), "{}", error.message);
}

#[tokio::test]
async fn test_rate_limited() {
    let error = provider_failure(
        provider(FixtureLineStreaming::new(429, vec![("retry-after", "5")], "{}")).stream(sample_request(vec![])),
    )
    .await;
    assert!(matches!(error.kind, ModelProviderErrorKind::RateLimited { .. }), "wrong kind: {:?}", error.kind);
}
