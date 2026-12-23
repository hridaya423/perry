use std::collections::BTreeMap;

use super::http_model_provider::{WireDecoder, WireFormat};
use super::tool_image_messages::separating_tool_images;
use super::{INCOMPLETE_STREAM_MESSAGE, data_url};
use crate::error::BrainError;
use crate::http::SseEvent;
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{
    ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProviderError, ModelProviderErrorKind,
    ModelRequest, ModelStopReason, ProviderId, ToolCall, joined_text,
};

pub struct OpenAiChatWire;

impl WireFormat for OpenAiChatWire {
    fn requires_key(&self) -> bool {
        false
    }

    fn fixed_capabilities(&self) -> Option<ModelCapabilities> {
        None
    }

    fn path(&self, _model: &str) -> String {
        "v1/chat/completions".into()
    }

    fn make_decoder(&self, provider: ProviderId) -> Box<dyn WireDecoder> {
        Box::new(EventDecoder { provider, buffers: BTreeMap::new(), stop_reason: None })
    }

    fn body(&self, request: &ModelRequest, model: &str) -> BTreeMap<String, JsonValue> {
        let mut messages = Vec::new();
        if !request.system.is_empty() {
            messages.push(JsonValue::object([
                ("role", JsonValue::string("system")),
                ("content", JsonValue::string(&request.system)),
            ]));
        }
        for message in separating_tool_images(&request.messages) {
            messages.extend(chat_messages(&message));
        }
        let mut body = BTreeMap::new();
        body.insert("model".into(), JsonValue::string(model));
        body.insert("stream".into(), JsonValue::Bool(true));
        body.insert("messages".into(), JsonValue::Array(messages));
        body.insert("stream_options".into(), JsonValue::object([("include_usage", JsonValue::Bool(true))]));
        body.insert("max_tokens".into(), JsonValue::Number(request.max_output_tokens as f64));
        if !request.tools.is_empty() {
            body.insert(
                "tools".into(),
                JsonValue::Array(
                    request
                        .tools
                        .iter()
                        .map(|tool| {
                            JsonValue::object([
                                ("type", JsonValue::string("function")),
                                (
                                    "function",
                                    JsonValue::object([
                                        ("name", JsonValue::string(&tool.name)),
                                        ("description", JsonValue::string(&tool.description)),
                                        ("parameters", tool.input_schema.clone()),
                                    ]),
                                ),
                            ])
                        })
                        .collect(),
                ),
            );
        }
        body
    }
}

pub fn chat_messages(message: &ModelMessage) -> Vec<JsonValue> {
    match message {
        ModelMessage::User(parts) => vec![JsonValue::object([
            ("role", JsonValue::string("user")),
            (
                "content",
                JsonValue::Array(
                    parts
                        .iter()
                        .map(|part| match part {
                            ModelContentPart::Text(text) => JsonValue::object([
                                ("type", JsonValue::string("text")),
                                ("text", JsonValue::string(text)),
                            ]),
                            ModelContentPart::Image { data, mime_type } => JsonValue::object([
                                ("type", JsonValue::string("image_url")),
                                (
                                    "image_url",
                                    JsonValue::object([("url", JsonValue::String(data_url(data, mime_type)))]),
                                ),
                            ]),
                        })
                        .collect(),
                ),
            ),
        ])],
        ModelMessage::Assistant { text, tool_calls } => {
            let mut object = BTreeMap::new();
            object.insert("role".to_owned(), JsonValue::string("assistant"));
            object
                .insert("content".to_owned(), if text.is_empty() { JsonValue::Null } else { JsonValue::string(text) });
            if !tool_calls.is_empty() {
                object.insert(
                    "tool_calls".to_owned(),
                    JsonValue::Array(
                        tool_calls
                            .iter()
                            .enumerate()
                            .map(|(index, call)| {
                                JsonValue::object([
                                    ("id", JsonValue::string(&call.id)),
                                    ("index", JsonValue::Number(index as f64)),
                                    ("type", JsonValue::string("function")),
                                    (
                                        "function",
                                        JsonValue::object([
                                            ("name", JsonValue::string(&call.name)),
                                            ("arguments", JsonValue::String(call.arguments_json())),
                                        ]),
                                    ),
                                ])
                            })
                            .collect(),
                    ),
                );
            }
            vec![JsonValue::Object(object)]
        }
        ModelMessage::ToolResult { call_id, content, .. } => vec![JsonValue::object([
            ("role", JsonValue::string("tool")),
            ("tool_call_id", JsonValue::string(call_id)),
            ("content", JsonValue::String(joined_text(content))),
        ])],
    }
}

struct EventDecoder {
    provider: ProviderId,
    buffers: BTreeMap<i64, (String, String, String)>,
    stop_reason: Option<ModelStopReason>,
}

impl EventDecoder {
    fn malformed(&self, message: impl Into<String>) -> BrainError {
        BrainError::Provider(ModelProviderError::new(ModelProviderErrorKind::Malformed, self.provider.clone(), message))
    }
}

impl WireDecoder for EventDecoder {
    fn is_complete(&self) -> bool {
        false
    }

    fn consume(&mut self, event: &SseEvent) -> Result<Vec<ModelEvent>, BrainError> {
        if event.data == "[DONE]" {
            return Ok(vec![]);
        }
        let Ok(payload) = JsonValue::parse(event.data.as_bytes()) else { return Ok(vec![]) };
        if let Some(error) = payload.at("error").obj() {
            return Err(self.malformed(error.get("message").str().unwrap_or("stream failed")));
        }
        let mut events = Vec::new();
        if let Some(usage) = payload.at("usage").obj()
            && let (Some(input), Some(output)) =
                (usage.get("prompt_tokens").num(), usage.get("completion_tokens").num())
        {
            events.push(ModelEvent::Usage { input_tokens: input as i64, output_tokens: output as i64 });
        }
        let Some(choice) = payload.at("choices").arr().and_then(|choices| choices.first()).obj() else {
            return Ok(events);
        };
        if let Some(delta) = choice.get("delta").obj() {
            if let Some(text) = delta.get("content").str() {
                events.push(ModelEvent::TextDelta(text.to_owned()));
            }
            for call in delta.get("tool_calls").arr().map(Vec::as_slice).unwrap_or_default() {
                let Some(call) = call.as_object() else { continue };
                let Some(index) = call.get("index").num() else { continue };
                let buffer = self.buffers.entry(index as i64).or_default();
                if let Some(id) = call.get("id").str() {
                    buffer.0 = id.to_owned();
                }
                if let Some(function) = call.get("function").obj() {
                    if let Some(name) = function.get("name").str() {
                        buffer.1 = name.to_owned();
                    }
                    if let Some(arguments) = function.get("arguments").str() {
                        buffer.2.push_str(arguments);
                    }
                }
            }
        }
        if let Some(finish) = choice.get("finish_reason").str() {
            self.stop_reason = Some(match finish {
                "stop" => ModelStopReason::EndTurn,
                "tool_calls" => ModelStopReason::ToolUse,
                "length" => ModelStopReason::MaxTokens,
                other => ModelStopReason::Other(other.to_owned()),
            });
        }
        Ok(events)
    }

    fn finish(&mut self) -> Result<Vec<ModelEvent>, BrainError> {
        let Some(stop_reason) = self.stop_reason.clone() else {
            return Err(self.malformed(INCOMPLETE_STREAM_MESSAGE));
        };
        let mut events = Vec::new();
        for (id, name, arguments) in std::mem::take(&mut self.buffers).into_values() {
            let arguments = if arguments.is_empty() {
                JsonValue::empty_object()
            } else {
                JsonValue::parse(arguments.as_bytes())
                    .map_err(|_| self.malformed("tool call arguments were not valid JSON"))?
            };
            events.push(ModelEvent::ToolCall(ToolCall { id, name, arguments }));
        }
        events.push(ModelEvent::Done(stop_reason));
        Ok(events)
    }
}
