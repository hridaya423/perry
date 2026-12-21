use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use uuid::Uuid;

use crate::cancel;
use crate::error::BrainError;
use crate::json_value::JsonValue;
use crate::model_types::{
    ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError,
    ModelProviderErrorKind, ModelRequest, ToolCall, ToolSpec,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    Passed,
    Failed(String),
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeResult {
    pub text: Check,
    pub vision: Check,
    pub tools: Check,
}

impl ProbeResult {
    pub fn capabilities(&self) -> ModelCapabilities {
        let mut result = ModelCapabilities::NONE;
        if self.text == Check::Passed {
            result.insert(ModelCapabilities::STREAMING);
        }
        if self.vision == Check::Passed {
            result.insert(ModelCapabilities::VISION);
        }
        if self.tools == Check::Passed {
            result.insert(ModelCapabilities::TOOLS);
        }
        result
    }
}

/// `ModelCapabilityProbe`: asks a model to prove it can answer, read an image and call a tool.
pub struct ModelCapabilityProbe {
    provider: Arc<dyn ModelProvider>,
    timeout: Duration,
}

impl ModelCapabilityProbe {
    pub fn new(provider: Arc<dyn ModelProvider>, timeout: Duration) -> Self {
        Self { provider, timeout }
    }

    pub async fn run(&self, image: &[u8], expected_image_text: &str) -> Result<ProbeResult, BrainError> {
        let text = self
            .check(async {
                let events = self
                    .collect(
                        ModelRequest::new(vec![ModelMessage::user_text(
                            "Reply with exactly PERRY_READY and nothing else.",
                        )])
                        .max_output_tokens(512),
                    )
                    .await?;
                Ok(answer(&events) == "PERRY_READY")
            })
            .await?;
        if text != Check::Passed {
            return Ok(ProbeResult { text, vision: Check::NotRun, tools: Check::NotRun });
        }
        let vision = self
            .check(async {
                let events = self
                    .collect(
                        ModelRequest::new(vec![ModelMessage::User(vec![
                            ModelContentPart::text("Read the digits in this image. Reply with only those digits."),
                            ModelContentPart::image(image.to_vec(), "image/png"),
                        ])])
                        .max_output_tokens(512),
                    )
                    .await?;
                Ok(answer(&events) == expected_image_text)
            })
            .await?;
        let tools = self
            .check(async {
                let spec = ToolSpec::new(
                    "perry_capability_check",
                    "A harmless test that returns a value. It has no external effects.",
                    JsonValue::object([
                        ("type", JsonValue::string("object")),
                        (
                            "properties",
                            JsonValue::object([(
                                "value",
                                JsonValue::object([
                                    ("type", JsonValue::string("string")),
                                    ("enum", JsonValue::Array(vec![JsonValue::string("test")])),
                                ]),
                            )]),
                        ),
                        ("required", JsonValue::Array(vec![JsonValue::string("value")])),
                        ("additionalProperties", JsonValue::Bool(false)),
                    ]),
                )
                .read_only(true);
                let prompt = ModelMessage::user_text(
                    "Call perry_capability_check with value test. After its result arrives, reply with only the returned text.",
                );
                let events = self
                    .collect(ModelRequest::new(vec![prompt.clone()]).tools(vec![spec.clone()]).max_output_tokens(2048))
                    .await?;
                let calls: Vec<ToolCall> = events
                    .iter()
                    .filter_map(|event| match event {
                        ModelEvent::ToolCall(call) => Some(call.clone()),
                        _ => None,
                    })
                    .collect();
                let expected = JsonValue::object([("value", JsonValue::string("test"))]);
                let [call] = calls.as_slice() else { return Ok(false) };
                if call.name != spec.name || call.arguments != expected {
                    return Ok(false);
                }
                let returned = perry_core::uuid_string(Uuid::new_v4());
                let follow_up = self
                    .collect(
                        ModelRequest::new(vec![
                            prompt,
                            ModelMessage::assistant(answer(&events), calls.clone()),
                            ModelMessage::tool_result(call.id.clone(), vec![ModelContentPart::text(returned.clone())], false),
                        ])
                        .tools(vec![spec])
                        .max_output_tokens(2048),
                    )
                    .await?;
                Ok(answer(&follow_up) == returned
                    && !follow_up.iter().any(|event| matches!(event, ModelEvent::ToolCall(_))))
            })
            .await?;
        Ok(ProbeResult { text, vision, tools })
    }

    async fn check(
        &self,
        operation: impl std::future::Future<Output = Result<bool, BrainError>>,
    ) -> Result<Check, BrainError> {
        let outcome = tokio::select! {
            outcome = operation => outcome,
            _ = tokio::time::sleep(self.timeout) => Err(BrainError::Provider(ModelProviderError::new(
                ModelProviderErrorKind::Unavailable,
                self.provider.id(),
                "The capability check timed out. Try again after the model finishes loading.",
            ))),
        };
        match outcome {
            Ok(passed) => {
                cancel::check()?;
                Ok(if passed {
                    Check::Passed
                } else {
                    Check::Failed("The model did not complete this capability check correctly.".into())
                })
            }
            Err(BrainError::Cancelled) => Err(BrainError::Cancelled),
            Err(error) => {
                cancel::check()?;
                Ok(Check::Failed(error.to_string()))
            }
        }
    }

    async fn collect(&self, request: ModelRequest) -> Result<Vec<ModelEvent>, BrainError> {
        let mut events = Vec::new();
        let mut stream = self.provider.stream(request);
        while let Some(event) = stream.next().await {
            let event = event?;
            cancel::check()?;
            events.push(event);
        }
        cancel::check()?;
        Ok(events)
    }
}

fn answer(events: &[ModelEvent]) -> String {
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            ModelEvent::TextDelta(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    perry_core::text::trim(&text).to_owned()
}
