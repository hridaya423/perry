mod common;

use std::sync::Arc;

use common::{
    FixtureLineStreaming, drain, drain_partial, obj, provider_failure, s, sample_request, sample_tool, stop_reason,
    text, tool_calls,
};
use perry_brain::brain_model_defaults::BrainModelDefaults;
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::model_types::{
    ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderErrorKind, ModelRequest,
    ModelStopReason, ModelTier, ProviderId, ToolCall,
};
use perry_brain::providers::http_model_provider::{HttpModelProvider, HttpModelProviderOptions};
use perry_brain::providers::provider_preset::Wire;
use url::Url;

fn chat(
    id: &str,
    name: &str,
    base: &str,
    models: BrainModelDefaults,
    options: HttpModelProviderOptions,
) -> HttpModelProvider {
    HttpModelProvider::new(Wire::OpenAiChat, ProviderId::new(id), name, Url::parse(base).unwrap(), models, options)
}

fn provider(transport: Arc<FixtureLineStreaming>) -> HttpModelProvider {
    chat(
        "openrouter",
        "OpenRouter",
        "https://openrouter.ai/api",
        BrainModelDefaults::new("openai/gpt-5-mini", "openai/gpt-5"),
        HttpModelProviderOptions::default()
            .key("sk-or-test")
            .capabilities(ModelCapabilities::VISION | ModelCapabilities::TOOLS | ModelCapabilities::STREAMING)
            .transport(transport),
    )
}

#[tokio::test]
async fn test_versioned_custom_base_urls_do_not_repeat_the_version_path() {
    for base in
        ["https://models.example.invalid", "https://models.example.invalid/v1", "https://models.example.invalid/v1/"]
    {
        let transport = FixtureLineStreaming::fixture(200, vec![], "chat-text");
        let provider = chat(
            "custom",
            "Custom",
            base,
            BrainModelDefaults::new("test-model", "test-model"),
            HttpModelProviderOptions::default().transport(transport.clone()),
        );
        drain(provider.stream(sample_request(vec![]))).await.unwrap();
        assert_eq!(
            transport.requests().first().map(|request| request.url.to_string()).as_deref(),
            Some("https://models.example.invalid/v1/chat/completions")
        );
    }
}

#[tokio::test]
async fn test_truncated_stream_does_not_invent_completion() {
    let body = "data: {\"choices\":[{\"delta\":{\"content\":\"Partial\"},\"finish_reason\":null}]}\n\n";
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
async fn test_context_capacity_is_read_through_the_selected_provider() {
    let provider: Arc<dyn ModelProvider> = Arc::new(chat(
        "local.test",
        "Local",
        "http://127.0.0.1:11434",
        BrainModelDefaults::new("model:7b", "model:7b"),
        HttpModelProviderOptions::default()
            .context_window(|tier| async move { Ok(Some(if tier == ModelTier::Fast { 4096 } else { 8192 })) }),
    ));
    assert_eq!(provider.context_window(ModelTier::Fast).await.unwrap(), Some(4096));
    assert_eq!(provider.context_window(ModelTier::Deep).await.unwrap(), Some(8192));
    let unknown: Arc<dyn ModelProvider> = Arc::new(chat(
        "custom",
        "Custom",
        "https://models.example.invalid",
        BrainModelDefaults::new("model", "model"),
        HttpModelProviderOptions::default(),
    ));
    assert!(unknown.context_window(ModelTier::Fast).await.unwrap().is_none());
}

#[tokio::test]
async fn test_request_body_shape() {
    let transport = FixtureLineStreaming::fixture(200, vec![], "chat-text");
    let request = ModelRequest::new(vec![
        ModelMessage::User(vec![ModelContentPart::text("hi"), ModelContentPart::image(vec![9], "image/jpeg")]),
        ModelMessage::assistant("hello", vec![ToolCall::new("c1", "get_weather", obj([("city", s("Paris"))]))]),
        ModelMessage::tool_result("c1", vec![ModelContentPart::text("sunny")], false),
    ])
    .system("be terse")
    .tools(vec![sample_tool()])
    .tier(ModelTier::Fast)
    .max_output_tokens(64);
    drain(provider(transport.clone()).stream(request)).await.unwrap();
    let request = transport.requests().first().cloned().unwrap();
    assert_eq!(request.url.path(), "/api/v1/chat/completions");
    assert_eq!(request.header("Authorization"), Some("Bearer sk-or-test"));
    let body = request.body_json().unwrap();
    assert_eq!(body.at("model"), Some(&s("openai/gpt-5-mini")));
    assert_eq!(body.at("stream_options").at("include_usage"), Some(&JsonValue::Bool(true)));
    assert_eq!(body.at("max_tokens"), Some(&JsonValue::Number(64.0)));
    let messages = body.at("messages").arr().unwrap();
    assert_eq!(messages[0].at("role"), Some(&s("system")));
    assert_eq!(messages[1].at("role"), Some(&s("user")));
    assert_eq!(messages[1].at("content").arr().unwrap()[1].at("type"), Some(&s("image_url")));
    assert_eq!(messages[2].at("tool_calls").arr().unwrap()[0].at("function").at("name"), Some(&s("get_weather")));
    assert_eq!(messages[3].at("role"), Some(&s("tool")));
    assert_eq!(messages[3].at("tool_call_id"), Some(&s("c1")));
    assert_eq!(body.at("tools").arr().unwrap()[0].at("function").at("name"), Some(&s("get_weather")));
}

#[tokio::test]
async fn test_text_stream() {
    let events =
        drain(provider(FixtureLineStreaming::fixture(200, vec![], "chat-text")).stream(sample_request(vec![])))
            .await
            .unwrap();
    assert_eq!(text(&events), "Hello there");
    assert!(events.contains(&ModelEvent::Usage { input_tokens: 9, output_tokens: 4 }));
    assert_eq!(stop_reason(&events), Some(ModelStopReason::EndTurn));
}

#[tokio::test]
async fn test_fragmented_tool_call() {
    let events =
        drain(provider(FixtureLineStreaming::fixture(200, vec![], "chat-toolcall")).stream(sample_request(vec![])))
            .await
            .unwrap();
    let calls = tool_calls(&events);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, "call_1");
    assert_eq!(calls[0].arguments.at("city"), Some(&s("Paris")));
    assert_eq!(stop_reason(&events), Some(ModelStopReason::ToolUse));
}

#[tokio::test]
async fn test_two_parallel_tool_calls() {
    let events = drain(
        provider(FixtureLineStreaming::fixture(200, vec![], "chat-two-toolcalls")).stream(sample_request(vec![])),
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
        drain(provider(FixtureLineStreaming::fixture(200, vec![], "chat-length")).stream(sample_request(vec![])))
            .await
            .unwrap();
    assert_eq!(stop_reason(&events), Some(ModelStopReason::MaxTokens));
}

#[tokio::test]
async fn test_malformed_tool_arguments() {
    let error = provider_failure(
        provider(FixtureLineStreaming::fixture(200, vec![], "chat-malformed")).stream(sample_request(vec![])),
    )
    .await;
    assert_eq!(error.kind, ModelProviderErrorKind::Malformed);
}

#[tokio::test]
async fn test_unauthorized() {
    let error =
        provider_failure(provider(FixtureLineStreaming::new(403, vec![], "denied")).stream(sample_request(vec![])))
            .await;
    assert_eq!(error.kind, ModelProviderErrorKind::Unauthenticated);
}

#[test]
fn test_local_host_marked_local() {
    let local = chat(
        "local.ollama",
        "Ollama",
        "http://127.0.0.1:11434",
        BrainModelDefaults::new("m", "m"),
        HttpModelProviderOptions::default(),
    );
    assert!(local.capabilities().contains(ModelCapabilities::LOCAL));
}
