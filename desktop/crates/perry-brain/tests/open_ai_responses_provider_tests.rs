mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::{
    FixtureLineStreaming, drain, drain_partial, obj, preset, provider_failure, s, sample_request, sample_tool,
    stop_reason, text, tool_calls, with_timeout,
};
use futures::StreamExt;
use perry_brain::error::BrainError;
use perry_brain::http::{HttpLineStreaming, HttpRequest, HttpResponse, LineStream};
use perry_brain::json_value::{JsonLookup, JsonValue};
use perry_brain::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderErrorKind, ModelRequest, ModelStopReason,
    ModelTier, ToolCall,
};
use perry_brain::providers::http_model_provider::HttpModelProvider;
use url::Url;

fn provider(transport: Arc<dyn HttpLineStreaming>) -> HttpModelProvider {
    preset("openai", None, "sk-test", transport)
}

#[tokio::test]
async fn test_truncated_stream_does_not_invent_completion() {
    let body = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Partial\"}\n\n";
    let (received, error) =
        drain_partial(provider(FixtureLineStreaming::new(200, vec![], body)).stream(sample_request(vec![]))).await;
    match error {
        Some(BrainError::Provider(error)) => assert_eq!(error.kind, ModelProviderErrorKind::Malformed),
        other => panic!("A truncated stream must fail: {other:?}"),
    }
    assert_eq!(text(&received), "Partial");
    assert!(stop_reason(&received).is_none());
}

#[tokio::test]
async fn test_request_body_shape() {
    let transport = FixtureLineStreaming::fixture(200, vec![], "openai-text");
    let request = ModelRequest::new(vec![
        ModelMessage::User(vec![ModelContentPart::text("hi"), ModelContentPart::image(vec![1, 2], "image/png")]),
        ModelMessage::assistant("hello", vec![ToolCall::new("c1", "get_weather", obj([("city", s("Paris"))]))]),
        ModelMessage::tool_result("c1", vec![ModelContentPart::text("sunny")], false),
    ])
    .system("be terse")
    .tools(vec![sample_tool()])
    .tier(ModelTier::Deep)
    .max_output_tokens(123);
    let events = drain(provider(transport.clone()).stream(request)).await.unwrap();
    assert_eq!(stop_reason(&events), Some(ModelStopReason::EndTurn));

    let request = transport.requests().first().cloned().unwrap();
    assert_eq!(request.url.path(), "/v1/responses");
    assert_eq!(request.header("Authorization"), Some("Bearer sk-test"));
    let body = request.body_json().unwrap();
    assert_eq!(body.at("model"), Some(&s("gpt-5")));
    assert_eq!(body.at("instructions"), Some(&s("be terse")));
    assert_eq!(body.at("stream"), Some(&JsonValue::Bool(true)));
    assert_eq!(body.at("max_output_tokens"), Some(&JsonValue::Number(123.0)));

    let input = body.at("input").arr().unwrap();
    assert_eq!(input.len(), 4);
    let user_parts = input[0].at("content").arr().unwrap();
    assert_eq!(user_parts[0].at("type"), Some(&s("input_text")));
    assert_eq!(user_parts[1].at("type"), Some(&s("input_image")));
    assert!(user_parts[1].at("image_url").str().is_some_and(|url| url.starts_with("data:image/png;base64,")));
    assert_eq!(input[1].at("role"), Some(&s("assistant")));
    assert_eq!(input[2].at("type"), Some(&s("function_call")));
    assert_eq!(input[2].at("call_id"), Some(&s("c1")));
    assert_eq!(input[3].at("type"), Some(&s("function_call_output")));
    assert_eq!(input[3].at("output"), Some(&s("sunny")));

    let tools = body.at("tools").arr().unwrap();
    assert_eq!(tools[0].at("type"), Some(&s("function")));
    assert_eq!(tools[0].at("name"), Some(&s("get_weather")));
    assert!(tools[0].at("parameters").is_some());
}

#[tokio::test]
async fn test_text_stream() {
    let events =
        drain(provider(FixtureLineStreaming::fixture(200, vec![], "openai-text")).stream(sample_request(vec![])))
            .await
            .unwrap();
    assert_eq!(text(&events), "Hello there");
    assert!(events.contains(&ModelEvent::Usage { input_tokens: 12, output_tokens: 7 }));
    assert_eq!(stop_reason(&events), Some(ModelStopReason::EndTurn));
}

#[tokio::test]
async fn test_fragmented_tool_call() {
    let events = drain(
        provider(FixtureLineStreaming::fixture(200, vec![], "openai-toolcall"))
            .stream(sample_request(vec![sample_tool()])),
    )
    .await
    .unwrap();
    let calls = tool_calls(&events);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, "call_1");
    assert_eq!(calls[0].name, "get_weather");
    assert_eq!(calls[0].arguments.at("city"), Some(&s("Paris")));
    assert_eq!(stop_reason(&events), Some(ModelStopReason::ToolUse));
}

#[tokio::test]
async fn test_two_parallel_tool_calls() {
    let events = drain(
        provider(FixtureLineStreaming::fixture(200, vec![], "openai-two-toolcalls"))
            .stream(sample_request(vec![sample_tool()])),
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
async fn test_max_tokens_stop() {
    let events =
        drain(provider(FixtureLineStreaming::fixture(200, vec![], "openai-maxtokens")).stream(sample_request(vec![])))
            .await
            .unwrap();
    assert_eq!(stop_reason(&events), Some(ModelStopReason::MaxTokens));
}

#[tokio::test]
async fn test_malformed_tool_arguments() {
    let error = provider_failure(
        provider(FixtureLineStreaming::fixture(200, vec![], "openai-malformed")).stream(sample_request(vec![])),
    )
    .await;
    assert_eq!(error.kind, ModelProviderErrorKind::Malformed);
}

#[tokio::test]
async fn test_unauthorized() {
    let error =
        provider_failure(provider(FixtureLineStreaming::new(401, vec![], "no")).stream(sample_request(vec![]))).await;
    assert_eq!(error.kind, ModelProviderErrorKind::Unauthenticated);
}

#[tokio::test]
async fn test_rate_limited() {
    let error = provider_failure(
        provider(FixtureLineStreaming::new(429, vec![("retry-after", "17")], "slow down"))
            .stream(sample_request(vec![])),
    )
    .await;
    let ModelProviderErrorKind::RateLimited { reset_at } = error.kind else { panic!("wrong kind: {:?}", error.kind) };
    assert!(reset_at.is_some());
}

#[tokio::test]
async fn test_stream_failure() {
    let error = provider_failure(
        provider(FixtureLineStreaming::fixture(200, vec![], "openai-error")).stream(sample_request(vec![])),
    )
    .await;
    assert!(error.message.contains("backend exploded"), "{}", error.message);
}

#[tokio::test]
async fn test_plaintext_non_loopback_rejected_before_request() {
    let transport = FixtureLineStreaming::fixture(200, vec![], "openai-text");
    let insecure = preset("openai", Some(Url::parse("http://example.com").unwrap()), "sk-test", transport.clone());
    assert!(drain(insecure.stream(sample_request(vec![]))).await.is_err(), "expected endpoint rejection");
    assert!(transport.requests().is_empty());
}

/// Sends its lines, then never ends; reports when the caller drops the stream.
struct StallingLineStreaming {
    lines: Vec<String>,
    terminated: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

struct SignalOnDrop(Option<tokio::sync::oneshot::Sender<()>>);

impl Drop for SignalOnDrop {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}

#[async_trait]
impl HttpLineStreaming for StallingLineStreaming {
    async fn lines(&self, request: HttpRequest) -> Result<(HttpResponse, LineStream), BrainError> {
        let response = HttpResponse::new(request.url.clone(), 200, Vec::new());
        let signal = SignalOnDrop(self.terminated.lock().unwrap().take());
        let lines = futures::stream::iter(self.lines.clone().into_iter().map(Ok)).chain(futures::stream::pending());
        let stream = futures::stream::unfold((Box::pin(lines), signal), |(mut lines, signal)| async move {
            lines.next().await.map(|line| (line, (lines, signal)))
        });
        Ok((response, Box::pin(stream)))
    }
}

#[tokio::test]
async fn test_stalled_stream_settles_after_cancel_within_two_seconds() {
    let (sender, terminated) = tokio::sync::oneshot::channel();
    let transport = Arc::new(StallingLineStreaming {
        lines: vec!["data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hel\"}".into(), String::new()],
        terminated: Mutex::new(Some(sender)),
    });
    let mut stream = provider(transport).stream(sample_request(vec![]));
    let consumer = perry_brain::cancel::spawn(async move {
        let mut events = Vec::new();
        loop {
            tokio::select! {
                event = stream.next() => match event {
                    Some(Ok(event)) => events.push(event),
                    _ => break,
                },
                _ = perry_brain::cancel::cancelled() => break,
            }
        }
        events
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = Instant::now();
    consumer.cancel();
    let events = with_timeout(2.0, consumer.join()).await.expect("the consumer settles").unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(text(&events), "Hel");
    with_timeout(2.0, terminated).await.expect("the transport stream is released").unwrap();
}
