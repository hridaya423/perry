use std::collections::BTreeMap;

use uuid::Uuid;

use super::http_model_provider::{WireDecoder, WireFormat};
use super::{INCOMPLETE_STREAM_MESSAGE, base64};
use crate::error::BrainError;
use crate::http::{HttpRequest, SseEvent};
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProviderError, ModelProviderErrorKind, ModelRequest,
    ModelStopReason, ProviderId, ToolCall,
};

pub struct AnthropicWire;

impl WireFormat for AnthropicWire {
    fn path(&self, _model: &str) -> String {
        "v1/messages".into()
    }

    fn authorize(&self, request: &mut HttpRequest, key: &str) {
        request.set_header("x-api-key", key);
        request.set_header("anthropic-version", "2023-06-01");
    }

    fn make_decoder(&self, provider: ProviderId) -> Box<dyn WireDecoder> {
        Box::new(EventDecoder {
            provider,
            blocks: BTreeMap::new(),
            input_tokens: 0,
            output_tokens: 0,
            stop_reason: None,
            complete: false,
        })
    }

    fn body(&self, request: &ModelRequest, model: &str) -> BTreeMap<String, JsonValue> {
        let mut body = BTreeMap::new();
        body.insert("model".into(), JsonValue::string(model));
        body.insert("max_tokens".into(), JsonValue::Number(request.max_output_tokens as f64));
        body.insert("stream".into(), JsonValue::Bool(true));
        body.insert("messages".into(), JsonValue::Array(request.messages.iter().map(message).collect()));
        if !request.system.is_empty() {
            body.insert("system".into(), JsonValue::string(&request.system));
        }
        if !request.tools.is_empty() {
            body.insert(
                "tools".into(),
                JsonValue::Array(
                    request
                        .tools
                        .iter()
                        .map(|tool| {
                            JsonValue::object([
                                ("name", JsonValue::string(&tool.name)),
                                ("description", JsonValue::string(&tool.description)),
                                ("input_schema", tool.input_schema.clone()),
                            ])
                        })
                        .collect(),
                ),
            );
        }
        body
    }
}

fn blocks(parts: &[ModelContentPart]) -> JsonValue {
    JsonValue::Array(
        parts
            .iter()
            .map(|part| match part {
                ModelContentPart::Text(text) => {
                    JsonValue::object([("type", JsonValue::string("text")), ("text", JsonValue::string(text))])
                }
                ModelContentPart::Image { data, mime_type } => JsonValue::object([
                    ("type", JsonValue::string("image")),
                    (
                        "source",
                        JsonValue::object([
                            ("type", JsonValue::string("base64")),
                            ("media_type", JsonValue::string(mime_type)),
                            ("data", JsonValue::String(base64(data))),
                        ]),
                    ),
                ]),
            })
            .collect(),
    )
}

pub fn message(message: &ModelMessage) -> JsonValue {
    match message {
        ModelMessage::User(parts) => {
            JsonValue::object([("role", JsonValue::string("user")), ("content", blocks(parts))])
        }
        ModelMessage::Assistant { text, tool_calls } => {
            let mut content = Vec::new();
            if !text.is_empty() {
                content
                    .push(JsonValue::object([("type", JsonValue::string("text")), ("text", JsonValue::string(text))]));
            }
            for call in tool_calls {
                content.push(JsonValue::object([
                    ("type", JsonValue::string("tool_use")),
                    ("id", JsonValue::string(&call.id)),
                    ("name", JsonValue::string(&call.name)),
                    ("input", call.arguments.clone()),
                ]));
            }
            JsonValue::object([("role", JsonValue::string("assistant")), ("content", JsonValue::Array(content))])
        }
        ModelMessage::ToolResult { call_id, content, is_error } => JsonValue::object([
            ("role", JsonValue::string("user")),
            (
                "content",
                JsonValue::Array(vec![JsonValue::object([
                    ("type", JsonValue::string("tool_result")),
                    ("tool_use_id", JsonValue::string(call_id)),
                    ("is_error", JsonValue::Bool(*is_error)),
                    ("content", blocks(content)),
                ])]),
            ),
        ]),
    }
}

struct EventDecoder {
    provider: ProviderId,
    blocks: BTreeMap<i64, (String, String, String)>,
    input_tokens: i64,
    output_tokens: i64,
    stop_reason: Option<ModelStopReason>,
    complete: bool,
}

impl EventDecoder {
    fn malformed(&self, message: impl Into<String>) -> BrainError {
        BrainError::Provider(ModelProviderError::new(ModelProviderErrorKind::Malformed, self.provider.clone(), message))
    }
}

impl WireDecoder for EventDecoder {
    fn is_complete(&self) -> bool {
        self.complete
    }

    fn consume(&mut self, event: &SseEvent) -> Result<Vec<ModelEvent>, BrainError> {
        let Ok(payload) = JsonValue::parse(event.data.as_bytes()) else { return Ok(vec![]) };
        let Some(kind) = payload.at("type").str() else { return Ok(vec![]) };
        match kind {
            "message_start" => {
                if let Some(input) = payload.at("message").at("usage").at("input_tokens").num() {
                    self.input_tokens = input as i64;
                }
            }
            "content_block_start" => {
                if let (Some(index), Some(block)) = (payload.at("index").num(), payload.at("content_block").obj())
                    && block.get("type").str() == Some("tool_use")
                {
                    self.blocks.insert(
                        index as i64,
                        (
                            block
                                .get("id")
                                .str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| perry_core::uuid_string(Uuid::new_v4())),
                            block.get("name").str().unwrap_or_default().to_owned(),
                            String::new(),
                        ),
                    );
                }
            }
            "content_block_delta" => {
                let (Some(index), Some(delta)) = (payload.at("index").num(), payload.at("delta").obj()) else {
                    return Ok(vec![]);
                };
                match delta.get("type").str() {
                    Some("text_delta") => {
                        let Some(text) = delta.get("text").str() else { return Ok(vec![]) };
                        return Ok(vec![ModelEvent::TextDelta(text.to_owned())]);
                    }
                    Some("input_json_delta") => {
                        if let Some(partial) = delta.get("partial_json").str()
                            && let Some(block) = self.blocks.get_mut(&(index as i64))
                        {
                            block.2.push_str(partial);
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let Some(index) = payload.at("index").num() else { return Ok(vec![]) };
                let Some((id, name, json)) = self.blocks.remove(&(index as i64)) else { return Ok(vec![]) };
                let text = if json.is_empty() { "{}".to_owned() } else { json };
                let Ok(arguments) = JsonValue::parse(text.as_bytes()) else {
                    return Err(self.malformed("tool_use input was not valid JSON"));
                };
                return Ok(vec![ModelEvent::ToolCall(ToolCall { id, name, arguments })]);
            }
            "message_delta" => {
                if let Some(output) = payload.at("usage").at("output_tokens").num() {
                    self.output_tokens = output as i64;
                }
                if let Some(reason) = payload.at("delta").at("stop_reason").str() {
                    self.stop_reason = Some(match reason {
                        "end_turn" => ModelStopReason::EndTurn,
                        "tool_use" => ModelStopReason::ToolUse,
                        "max_tokens" => ModelStopReason::MaxTokens,
                        other => ModelStopReason::Other(other.to_owned()),
                    });
                }
            }
            "message_stop" => {
                let Some(stop_reason) = self.stop_reason.clone().filter(|_| self.blocks.is_empty()) else {
                    return Err(self.malformed("The response ended without a complete result."));
                };
                self.complete = true;
                let mut events = Vec::new();
                if self.input_tokens > 0 || self.output_tokens > 0 {
                    events
                        .push(ModelEvent::Usage { input_tokens: self.input_tokens, output_tokens: self.output_tokens });
                }
                events.push(ModelEvent::Done(stop_reason));
                return Ok(events);
            }
            "error" => {
                let message = payload.at("error").at("message").str().unwrap_or("stream failed").to_owned();
                return Err(self.malformed(message));
            }
            _ => {}
        }
        Ok(vec![])
    }

    fn finish(&mut self) -> Result<Vec<ModelEvent>, BrainError> {
        if !self.complete {
            return Err(self.malformed(INCOMPLETE_STREAM_MESSAGE));
        }
        Ok(vec![])
    }
}
