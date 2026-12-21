use std::collections::BTreeMap;

use uuid::Uuid;

use super::http_model_provider::{WireDecoder, WireFormat};
use super::{INCOMPLETE_STREAM_MESSAGE, data_url};
use crate::error::BrainError;
use crate::http::SseEvent;
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProviderError, ModelProviderErrorKind, ModelRequest,
    ModelStopReason, ProviderId, ToolCall, contains_image, joined_text,
};

pub struct OpenAiResponsesWire;

impl WireFormat for OpenAiResponsesWire {
    fn path(&self, _model: &str) -> String {
        "v1/responses".into()
    }

    fn make_decoder(&self, provider: ProviderId) -> Box<dyn WireDecoder> {
        Box::new(EventDecoder { provider, pending: BTreeMap::new(), emitted_tool_call: false, complete: false })
    }

    fn body(&self, request: &ModelRequest, model: &str) -> BTreeMap<String, JsonValue> {
        let mut body = BTreeMap::new();
        body.insert("model".into(), JsonValue::string(model));
        body.insert("stream".into(), JsonValue::Bool(true));
        body.insert("input".into(), JsonValue::Array(request.messages.iter().flat_map(input_items).collect()));
        body.insert("max_output_tokens".into(), JsonValue::Number(request.max_output_tokens as f64));
        if !request.system.is_empty() {
            body.insert("instructions".into(), JsonValue::string(&request.system));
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
                                ("type", JsonValue::string("function")),
                                ("name", JsonValue::string(&tool.name)),
                                ("description", JsonValue::string(&tool.description)),
                                ("parameters", tool.input_schema.clone()),
                            ])
                        })
                        .collect(),
                ),
            );
        }
        body
    }
}

fn input_content(parts: &[ModelContentPart]) -> Vec<JsonValue> {
    parts
        .iter()
        .map(|part| match part {
            ModelContentPart::Text(text) => {
                JsonValue::object([("type", JsonValue::string("input_text")), ("text", JsonValue::string(text))])
            }
            ModelContentPart::Image { data, mime_type } => JsonValue::object([
                ("type", JsonValue::string("input_image")),
                ("image_url", JsonValue::String(data_url(data, mime_type))),
            ]),
        })
        .collect()
}

pub fn input_items(message: &ModelMessage) -> Vec<JsonValue> {
    match message {
        ModelMessage::User(parts) => vec![JsonValue::object([
            ("type", JsonValue::string("message")),
            ("role", JsonValue::string("user")),
            ("content", JsonValue::Array(input_content(parts))),
        ])],
        ModelMessage::Assistant { text, tool_calls } => {
            let mut items = Vec::new();
            if !text.is_empty() {
                items.push(JsonValue::object([
                    ("type", JsonValue::string("message")),
                    ("role", JsonValue::string("assistant")),
                    (
                        "content",
                        JsonValue::Array(vec![JsonValue::object([
                            ("type", JsonValue::string("output_text")),
                            ("text", JsonValue::string(text)),
                        ])]),
                    ),
                ]));
            }
            for call in tool_calls {
                items.push(JsonValue::object([
                    ("type", JsonValue::string("function_call")),
                    ("call_id", JsonValue::string(&call.id)),
                    ("name", JsonValue::string(&call.name)),
                    ("arguments", JsonValue::String(call.arguments_json())),
                ]));
            }
            items
        }
        ModelMessage::ToolResult { call_id, content, .. } => vec![JsonValue::object([
            ("type", JsonValue::string("function_call_output")),
            ("call_id", JsonValue::string(call_id)),
            (
                "output",
                if contains_image(content) {
                    JsonValue::Array(input_content(content))
                } else {
                    JsonValue::String(joined_text(content))
                },
            ),
        ])],
    }
}

struct EventDecoder {
    provider: ProviderId,
    pending: BTreeMap<String, (String, String, String)>,
    emitted_tool_call: bool,
    complete: bool,
}

impl EventDecoder {
    fn malformed(&self, message: impl Into<String>) -> BrainError {
        BrainError::Provider(ModelProviderError::new(ModelProviderErrorKind::Malformed, self.provider.clone(), message))
    }

    fn make_tool_call(&mut self, object: &BTreeMap<String, JsonValue>) -> Result<ToolCall, BrainError> {
        let Some(name) = object.get("name").str() else {
            return Err(self.malformed("function_call item missing name"));
        };
        let call_id = object
            .get("call_id")
            .str()
            .or_else(|| object.get("id").str())
            .map(str::to_owned)
            .unwrap_or_else(|| perry_core::uuid_string(Uuid::new_v4()));
        let arguments_text = object.get("arguments").str().unwrap_or("{}");
        let Ok(arguments) = JsonValue::parse(arguments_text.as_bytes()) else {
            return Err(self.malformed(format!("tool call {name} has malformed arguments")));
        };
        self.emitted_tool_call = true;
        Ok(ToolCall { id: call_id, name: name.to_owned(), arguments })
    }
}

impl WireDecoder for EventDecoder {
    fn is_complete(&self) -> bool {
        self.complete
    }

    fn consume(&mut self, event: &SseEvent) -> Result<Vec<ModelEvent>, BrainError> {
        if event.data == "[DONE]" {
            return Ok(vec![]);
        }
        let Ok(payload) = JsonValue::parse(event.data.as_bytes()) else { return Ok(vec![]) };
        let Some(kind) = payload.at("type").str() else { return Ok(vec![]) };
        match kind {
            "response.output_text.delta" => Ok(payload
                .at("delta")
                .str()
                .map(|delta| vec![ModelEvent::TextDelta(delta.to_owned())])
                .unwrap_or_default()),
            "response.output_item.added" => {
                if let Some(item) = payload.get("item")
                    && item.at("type").str() == Some("function_call")
                    && let Some(item_id) = item.at("id").str()
                {
                    self.pending.insert(
                        item_id.to_owned(),
                        (
                            item.at("call_id").str().unwrap_or(item_id).to_owned(),
                            item.at("name").str().unwrap_or_default().to_owned(),
                            String::new(),
                        ),
                    );
                }
                Ok(vec![])
            }
            "response.function_call_arguments.delta" => {
                if let (Some(item_id), Some(delta)) = (payload.at("item_id").str(), payload.at("delta").str())
                    && let Some(pending) = self.pending.get_mut(item_id)
                {
                    pending.2.push_str(delta);
                }
                Ok(vec![])
            }
            "response.output_item.done" => {
                let Some(item) = payload.get("item").filter(|item| item.at("type").str() == Some("function_call"))
                else {
                    return Ok(vec![]);
                };
                let mut merged = item.as_object().cloned().unwrap_or_default();
                if let Some(item_id) = item.at("id").str()
                    && let Some((call_id, name, arguments)) = self.pending.remove(item_id)
                {
                    merged.entry("call_id".into()).or_insert(JsonValue::String(call_id));
                    merged.entry("name".into()).or_insert(JsonValue::String(name));
                    merged.insert("arguments".into(), JsonValue::String(arguments));
                }
                Ok(vec![ModelEvent::ToolCall(self.make_tool_call(&merged)?)])
            }
            "response.completed" => {
                let mut events = Vec::new();
                let usage = payload.at("response").at("usage");
                if let (Some(input), Some(output)) = (usage.at("input_tokens").num(), usage.at("output_tokens").num()) {
                    events.push(ModelEvent::Usage { input_tokens: input as i64, output_tokens: output as i64 });
                }
                events.push(ModelEvent::Done(if self.emitted_tool_call {
                    ModelStopReason::ToolUse
                } else {
                    ModelStopReason::EndTurn
                }));
                self.complete = true;
                Ok(events)
            }
            "response.incomplete" => {
                let reason = payload.at("response").at("status_details").at("reason").str();
                self.complete = true;
                Ok(vec![ModelEvent::Done(if reason == Some("max_output_tokens") {
                    ModelStopReason::MaxTokens
                } else {
                    ModelStopReason::Other(reason.unwrap_or("incomplete").to_owned())
                })])
            }
            "response.failed" | "error" => {
                let message = payload
                    .at("response")
                    .at("error")
                    .at("message")
                    .str()
                    .or_else(|| payload.at("message").str())
                    .unwrap_or("stream failed")
                    .to_owned();
                Err(self.malformed(message))
            }
            _ => Ok(vec![]),
        }
    }

    fn finish(&mut self) -> Result<Vec<ModelEvent>, BrainError> {
        if !self.complete {
            return Err(self.malformed(INCOMPLETE_STREAM_MESSAGE));
        }
        Ok(vec![])
    }
}
