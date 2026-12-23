use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use perry_brain::error::BrainError;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelRequest,
    ModelStopReason, ProviderId, ToolCall,
};
use perry_brain::router::model_capability_probe::{Check, ModelCapabilityProbe};

struct ProbeProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    vision_answer: String,
    calls_tool: bool,
    echoes_tool_result: bool,
    stalls: bool,
}

impl ProbeProvider {
    fn new() -> Self {
        Self {
            requests: Arc::default(),
            vision_answer: "582917".into(),
            calls_tool: true,
            echoes_tool_result: true,
            stalls: false,
        }
    }

    fn requests(&self) -> Vec<ModelRequest> {
        self.requests.lock().unwrap().clone()
    }

    fn response(&self, request: &ModelRequest) -> Vec<ModelEvent> {
        if let Some(ModelMessage::ToolResult { content, .. }) = request.messages.last()
            && let Some(ModelContentPart::Text(text)) = content.first()
        {
            let reply = if self.echoes_tool_result { text.clone() } else { "wrong result".into() };
            return vec![ModelEvent::TextDelta(reply), ModelEvent::Done(ModelStopReason::EndTurn)];
        }
        if !request.tools.is_empty() {
            return if self.calls_tool {
                vec![
                    ModelEvent::ToolCall(ToolCall::new(
                        "probe-call",
                        "perry_capability_check",
                        perry_brain::json_value::JsonValue::object([(
                            "value",
                            perry_brain::json_value::JsonValue::string("test"),
                        )]),
                    )),
                    ModelEvent::Done(ModelStopReason::ToolUse),
                ]
            } else {
                vec![ModelEvent::TextDelta("I would call the tool".into()), ModelEvent::Done(ModelStopReason::EndTurn)]
            };
        }
        if let Some(ModelMessage::User(parts)) = request.messages.first()
            && parts.iter().any(ModelContentPart::is_image)
        {
            return vec![ModelEvent::TextDelta(self.vision_answer.clone()), ModelEvent::Done(ModelStopReason::EndTurn)];
        }
        vec![ModelEvent::TextDelta("PERRY_READY".into()), ModelEvent::Done(ModelStopReason::EndTurn)]
    }
}

#[async_trait]
impl ModelProvider for ProbeProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new("local.test")
    }
    fn display_name(&self) -> String {
        "Test model".into()
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::LOCAL | ModelCapabilities::VISION | ModelCapabilities::TOOLS | ModelCapabilities::STREAMING
    }
    fn stream(&self, request: ModelRequest) -> EventStream {
        self.requests.lock().unwrap().push(request.clone());
        let events = self.response(&request);
        let stalls = self.stalls;
        perry_brain::http::event_stream(move |sink| async move {
            if stalls {
                perry_brain::cancel::sleep(Duration::from_secs(60)).await?;
            }
            for event in events {
                sink.send(event);
            }
            Ok::<_, BrainError>(())
        })
    }
    async fn warm(&self) {}
}

fn probe(provider: &Arc<ProbeProvider>, timeout: Duration) -> ModelCapabilityProbe {
    ModelCapabilityProbe::new(provider.clone(), timeout)
}

const MINUTE: Duration = Duration::from_secs(60);

#[tokio::test]
async fn test_capabilities_require_image_recognition_and_a_tool_result_round_trip() {
    let provider = Arc::new(ProbeProvider::new());
    let result = probe(&provider, MINUTE).run(&[1, 2, 3], "582917").await.unwrap();
    assert_eq!(
        result.capabilities(),
        ModelCapabilities::STREAMING | ModelCapabilities::VISION | ModelCapabilities::TOOLS
    );
    let requests = provider.requests();
    assert_eq!(requests.len(), 4);
    let Some(ModelMessage::User(parts)) = requests[1].messages.first() else { panic!("Expected the image challenge") };
    let text: String = parts
        .iter()
        .filter_map(|part| match part {
            ModelContentPart::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(!text.contains("582917"));
    let Some(ModelMessage::ToolResult { call_id, is_error: false, .. }) = requests[3].messages.last() else {
        panic!("The model must receive its real tool call identity and a synthetic result")
    };
    assert_eq!(call_id, "probe-call");
}

#[tokio::test]
async fn test_text_only_model_never_advertises_vision_or_tools() {
    let provider = Arc::new(ProbeProvider {
        vision_answer: "I cannot read images".into(),
        calls_tool: false,
        ..ProbeProvider::new()
    });
    let result = probe(&provider, MINUTE).run(&[1], "582917").await.unwrap();
    assert_eq!(result.capabilities(), ModelCapabilities::STREAMING);
    assert!(
        matches!(result.vision, Check::Failed(_)) && matches!(result.tools, Check::Failed(_)),
        "Unsupported checks must be visible"
    );
}

#[tokio::test]
async fn test_wrong_tool_result_does_not_pass_even_when_a_call_was_produced() {
    let provider = Arc::new(ProbeProvider { echoes_tool_result: false, ..ProbeProvider::new() });
    let result = probe(&provider, MINUTE).run(&[1], "582917").await.unwrap();
    assert!(!result.capabilities().contains(ModelCapabilities::TOOLS));
}

#[tokio::test]
async fn test_timeout_cancels_provider_and_does_not_run_more_checks() {
    let provider = Arc::new(ProbeProvider { stalls: true, ..ProbeProvider::new() });
    let result = probe(&provider, Duration::from_millis(30)).run(&[1], "582917").await.unwrap();
    assert_eq!(result.capabilities(), ModelCapabilities::NONE);
    assert_eq!(result.vision, Check::NotRun);
    assert_eq!(result.tools, Check::NotRun);
    assert_eq!(provider.requests().len(), 1);
}

#[tokio::test]
async fn test_cancellation_cannot_publish_passed_capabilities() {
    let provider = Arc::new(ProbeProvider { stalls: true, ..ProbeProvider::new() });
    let probe = probe(&provider, MINUTE);
    let token = perry_brain::cancel::CancelToken::new();
    token.cancel();
    let task = perry_brain::cancel::spawn_with(token, async move { probe.run(&[1], "582917").await });
    match task.join().await.unwrap() {
        Err(BrainError::Cancelled) => {}
        other => panic!("Cancellation must leave setup unverified: {other:?}"),
    }
}
