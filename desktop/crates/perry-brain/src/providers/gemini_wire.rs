use std::collections::BTreeMap;

use super::http_model_provider::{WireDecoder, WireFormat};
use super::tool_image_messages::separating_tool_images;
use super::{INCOMPLETE_STREAM_MESSAGE, base64};
use crate::error::BrainError;
use crate::http::{HttpRequest, SseEvent};
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProviderError, ModelProviderErrorKind, ModelRequest,
    ModelStopReason, ProviderId, ToolCall, joined_text,
};

pub struct GeminiWire;

impl WireFormat for GeminiWire {
    fn models_path(&self) -> &'static str {
        "v1beta/models"
    }

    fn stream_query(&self) -> Vec<(&'static str, &'static str)> {
        vec![("alt", "sse")]
    }

    fn path(&self, model: &str) -> String {
        format!("v1beta/models/{model}:streamGenerateContent")
    }

    fn authorize(&self, request: &mut HttpRequest, key: &str) {
        request.set_header("x-goog-api-key", key);
    }

    fn make_decoder(&self, provider: ProviderId) -> Box<dyn WireDecoder> {
        Box::new(EventDecoder { provider, tool_call_count: 0, stop_reason: None, usage_emitted: false })
    }

    fn body(&self, request: &ModelRequest, _model: &str) -> BTreeMap<String, JsonValue> {
        let mut contents: Vec<JsonValue> = Vec::new();
        for message in separating_tool_images(&request.messages) {
            let content = content(&message);
            let merged = match contents.last() {
                Some(JsonValue::Object(previous))
                    if previous.get("role") == content.get("role")
                        && previous.get("parts").arr().is_some()
                        && content.get("parts").arr().is_some() =>
                {
                    let mut previous = previous.clone();
                    let mut parts = previous.get("parts").arr().cloned().unwrap_or_default();
                    parts.extend(content.get("parts").arr().cloned().unwrap_or_default());
                    previous.insert("parts".into(), JsonValue::Array(parts));
                    Some(JsonValue::Object(previous))
                }
                _ => None,
            };
            match merged {
                Some(merged) => *contents.last_mut().expect("checked above") = merged,
                None => contents.push(content),
            }
        }
        let mut body = BTreeMap::new();
        body.insert("contents".into(), JsonValue::Array(contents));
        body.insert(
            "generationConfig".into(),
            JsonValue::object([("maxOutputTokens", JsonValue::Number(request.max_output_tokens as f64))]),
        );
        if !request.system.is_empty() {
            body.insert(
                "systemInstruction".into(),
                JsonValue::object([(
                    "parts",
                    JsonValue::Array(vec![JsonValue::object([("text", JsonValue::string(&request.system))])]),
                )]),
            );
        }
        if !request.tools.is_empty() {
            body.insert(
                "tools".into(),
                JsonValue::Array(vec![JsonValue::object([(
                    "functionDeclarations",
                    JsonValue::Array(
                        request
                            .tools
                            .iter()
                            .map(|tool| {
                                JsonValue::object([
                                    ("name", JsonValue::string(&tool.name)),
                                    ("description", JsonValue::string(&tool.description)),
                                    ("parameters", tool.input_schema.clone()),
                                ])
                            })
                            .collect(),
                    ),
                )])]),
            );
        }
        body
    }
}

pub fn content(message: &ModelMessage) -> JsonValue {
    match message {
        ModelMessage::User(parts) => JsonValue::object([
            ("role", JsonValue::string("user")),
            (
                "parts",
                JsonValue::Array(
                    parts
                        .iter()
                        .map(|part| match part {
                            ModelContentPart::Text(text) => JsonValue::object([("text", JsonValue::string(text))]),
                            ModelContentPart::Image { data, mime_type } => JsonValue::object([(
                                "inline_data",
                                JsonValue::object([
                                    ("mime_type", JsonValue::string(mime_type)),
                                    ("data", JsonValue::String(base64(data))),
                                ]),
                            )]),
                        })
                        .collect(),
                ),
            ),
        ]),
        ModelMessage::Assistant { text, tool_calls } => {
            let mut parts = Vec::new();
            if !text.is_empty() {
                parts.push(JsonValue::object([("text", JsonValue::string(text))]));
            }
            for call in tool_calls {
                parts.push(JsonValue::object([(
                    "functionCall",
                    JsonValue::object([("name", JsonValue::string(&call.name)), ("args", call.arguments.clone())]),
                )]));
            }
            JsonValue::object([("role", JsonValue::string("model")), ("parts", JsonValue::Array(parts))])
        }
        ModelMessage::ToolResult { call_id, content, .. } => JsonValue::object([
            ("role", JsonValue::string("user")),
            (
                "parts",
                JsonValue::Array(vec![JsonValue::object([(
                    "functionResponse",
                    JsonValue::object([
                        ("name", JsonValue::string(call_id)),
                        ("response", JsonValue::object([("result", JsonValue::String(joined_text(content)))])),
                    ]),
                )])]),
            ),
        ]),
    }
}

struct EventDecoder {
    provider: ProviderId,
    tool_call_count: usize,
    stop_reason: Option<ModelStopReason>,
    usage_emitted: bool,
}

impl WireDecoder for EventDecoder {
    fn is_complete(&self) -> bool {
        false
    }

    fn consume(&mut self, event: &SseEvent) -> Result<Vec<ModelEvent>, BrainError> {
        let Ok(payload) = JsonValue::parse(event.data.as_bytes()) else { return Ok(vec![]) };
        if let Some(error) = payload.at("error").obj() {
            return Err(BrainError::Provider(ModelProviderError::new(
                ModelProviderErrorKind::Malformed,
                self.provider.clone(),
                error.get("message").str().unwrap_or("stream failed"),
            )));
        }
        let mut events = Vec::new();
        if let Some(usage) = payload.at("usageMetadata").obj()
            && !self.usage_emitted
        {
            let input = usage.get("promptTokenCount").num().unwrap_or(0.0);
            let output = usage.get("candidatesTokenCount").num().unwrap_or(0.0);
            events.push(ModelEvent::Usage { input_tokens: input as i64, output_tokens: output as i64 });
            self.usage_emitted = true;
        }
        let Some(candidate) = payload.at("candidates").arr().and_then(|items| items.first()).obj() else {
            return Ok(events);
        };
        for part in candidate.get("content").at("parts").arr().map(Vec::as_slice).unwrap_or_default() {
            if let Some(text) = part.at("text").str() {
                events.push(ModelEvent::TextDelta(text.to_owned()));
            }
            if let Some(call) = part.at("functionCall").obj()
                && let Some(name) = call.get("name").str()
            {
                self.tool_call_count += 1;
                events.push(ModelEvent::ToolCall(ToolCall {
                    id: name.to_owned(),
                    name: name.to_owned(),
                    arguments: call.get("args").cloned().unwrap_or_else(JsonValue::empty_object),
                }));
            }
        }
        if let Some(finish) = candidate.get("finishReason").str() {
            self.stop_reason = Some(match finish {
                "STOP" if self.tool_call_count > 0 => ModelStopReason::ToolUse,
                "STOP" => ModelStopReason::EndTurn,
                "MAX_TOKENS" => ModelStopReason::MaxTokens,
                other => ModelStopReason::Other(other.to_owned()),
            });
        }
        Ok(events)
    }

    fn finish(&mut self) -> Result<Vec<ModelEvent>, BrainError> {
        match self.stop_reason.clone() {
            Some(reason) => Ok(vec![ModelEvent::Done(reason)]),
            None => Err(BrainError::Provider(ModelProviderError::new(
                ModelProviderErrorKind::Malformed,
                self.provider.clone(),
                INCOMPLETE_STREAM_MESSAGE,
            ))),
        }
    }
}
