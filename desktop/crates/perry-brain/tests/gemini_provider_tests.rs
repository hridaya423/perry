mod common;

use std::sync::Arc;

use common::{
    FixtureLineStreaming, drain, drain_partial, preset, provider_failure, s, sample_request, sample_tool, stop_reason,
    text, tool_calls,
};
use perry_brain::json_value::JsonLookup;
use perry_brain::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderErrorKind, ModelRequest, ModelStopReason,
    ModelTier,
};
use perry_brain::providers::http_model_provider::HttpModelProvider;

fn provider(transport: Arc<FixtureLineStreaming>) -> HttpModelProvider {
    preset("gemini", None, "gm-test", transport)
}

#[tokio::test]
async fn test_truncated_stream_does_not_invent_completion() {
    let body = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Partial\"}]}}]}\n\n";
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
    let transport = FixtureLineStreaming::fixture(200, vec![], "gemini-text");
    let request = ModelRequest::new(vec![
        ModelMessage::User(vec![ModelContentPart::text("hi"), ModelContentPart::image(vec![7], "image/jpeg")]),
        ModelMessage::assistant("hello", vec![]),
    ])
    .system("be terse")
    .tools(vec![sample_tool()])
    .tier(ModelTier::Deep);
    drain(provider(transport.clone()).stream(request)).await.unwrap();
    let request = transport.requests().first().cloned().unwrap();
    assert_eq!(request.url.path(), "/v1beta/models/gemini-2.5-pro:streamGenerateContent");
    assert_eq!(request.url.query(), Some("alt=sse"));
    assert_eq!(request.header("x-goog-api-key"), Some("gm-test"));
    let body = request.body_json().unwrap();
    assert_eq!(body.at("systemInstruction").at("parts").arr().unwrap()[0].at("text"), Some(&s("be terse")));
    let contents = body.at("contents").arr().unwrap();
    assert_eq!(contents[0].at("role"), Some(&s("user")));
    assert_eq!(contents[0].at("parts").arr().unwrap()[1].at("inline_data").at("mime_type"), Some(&s("image/jpeg")));
    assert_eq!(contents[1].at("role"), Some(&s("model")));
    assert_eq!(
        body.at("tools").arr().unwrap()[0].at("functionDeclarations").arr().unwrap()[0].at("name"),
        Some(&s("get_weather"))
    );
}

#[tokio::test]
async fn test_text_stream() {
    let events =
        drain(provider(FixtureLineStreaming::fixture(200, vec![], "gemini-text")).stream(sample_request(vec![])))
            .await
            .unwrap();
    assert_eq!(text(&events), "Hello there");
    assert!(events.contains(&ModelEvent::Usage { input_tokens: 10, output_tokens: 5 }));
    assert_eq!(stop_reason(&events), Some(ModelStopReason::EndTurn));
}

#[tokio::test]
async fn test_tool_call() {
    let events =
        drain(provider(FixtureLineStreaming::fixture(200, vec![], "gemini-toolcall")).stream(sample_request(vec![])))
            .await
            .unwrap();
    let calls = tool_calls(&events);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].name, "get_weather");
    assert_eq!(calls[0].arguments.at("city"), Some(&s("Paris")));
    assert_eq!(stop_reason(&events), Some(ModelStopReason::ToolUse));
}

#[tokio::test]
async fn test_two_parallel_tool_calls() {
    let events = drain(
        provider(FixtureLineStreaming::fixture(200, vec![], "gemini-two-toolcalls")).stream(sample_request(vec![])),
    )
    .await
    .unwrap();
    assert_eq!(
        tool_calls(&events).iter().map(|call| call.name.as_str()).collect::<Vec<_>>(),
        ["get_weather", "get_time"]
    );
}

#[tokio::test]
async fn test_max_tokens() {
    let events =
        drain(provider(FixtureLineStreaming::fixture(200, vec![], "gemini-maxtokens")).stream(sample_request(vec![])))
            .await
            .unwrap();
    assert_eq!(stop_reason(&events), Some(ModelStopReason::MaxTokens));
}

#[tokio::test]
async fn test_error_payload() {
    let error = provider_failure(
        provider(FixtureLineStreaming::fixture(200, vec![], "gemini-error")).stream(sample_request(vec![])),
    )
    .await;
    assert!(error.message.contains("backend exploded"), "{}", error.message);
}

#[tokio::test]
async fn test_unauthorized() {
    let error =
        provider_failure(provider(FixtureLineStreaming::new(401, vec![], "bad key")).stream(sample_request(vec![])))
            .await;
    assert_eq!(error.kind, ModelProviderErrorKind::Unauthenticated);
}
