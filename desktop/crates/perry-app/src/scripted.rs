use std::path::Path;
use std::time::Duration;

use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelRequest, ModelStopReason,
    ProviderId, ToolCall,
};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Turn {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub input: Option<serde_json::Value>,
    #[serde(default)]
    pub delay_ms: u64,
}

pub struct ScriptedModel {
    reply: Option<String>,
    script: Vec<Turn>,
    guide: Vec<String>,
}

impl ScriptedModel {
    pub fn new(reply: Option<String>, script: Vec<Turn>, guide: Vec<String>) -> Self {
        Self { reply, script, guide }
    }

    pub fn load_script(path: &Path) -> Result<Vec<Turn>, String> {
        let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
    }

    fn answer(&self, request: &ModelRequest) -> String {
        if let Some(reply) = &self.reply {
            return reply.clone();
        }
        let asked = request
            .messages
            .iter()
            .rev()
            .find_map(|message| match message {
                ModelMessage::User(parts) => parts.iter().find_map(|part| match part {
                    ModelContentPart::Text(text) => Some(text.clone()),
                    ModelContentPart::Image { .. } => None,
                }),
                _ => None,
            })
            .unwrap_or_default();
        let asked = asked.lines().last().unwrap_or_default().trim().to_owned();
        format!("This is Perry's scripted model. You asked: “{asked}”.")
    }

    fn turn(&self, request: &ModelRequest) -> Option<&Turn> {
        if request.tools.is_empty() {
            return None;
        }
        let taken = request
            .messages
            .iter()
            .filter(|message| matches!(message, ModelMessage::Assistant { tool_calls, .. } if !tool_calls.is_empty()))
            .count();
        self.script.get(taken)
    }

    fn guide_reply(&self, text: &str) -> Option<String> {
        if self.guide.is_empty() {
            return None;
        }
        let controls: Vec<(&str, &str)> = text
            .lines()
            .filter_map(|line| {
                let (id, rest) = line.strip_prefix('[')?.split_once("] ")?;
                Some((id, rest.split_once(' ').map_or("", |(_, label)| label.trim())))
            })
            .collect();
        let id = |label: &str| controls.iter().find(|(_, found)| found.eq_ignore_ascii_case(label)).map(|(id, _)| *id);
        if text.contains("List, in order, the controls") {
            let steps: Vec<_> = self
                .guide
                .iter()
                .filter_map(|label| Some(serde_json::json!({ "instruction": format!("Click {label}."), "target": id(label)? })))
                .collect();
            return Some(serde_json::json!({ "steps": steps }).to_string());
        }
        if !text.contains("Choose the single next control") {
            return None;
        }
        let finished = text
            .split_once("Independently verified steps:")
            .map(|(_, rest)| rest.split("Choose the single next control").next().unwrap_or_default())
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && *line != "none yet" && !line.ends_with(':'))
            .count();
        let reply = match self.guide.get(finished) {
            None => serde_json::json!({ "done": true }),
            Some(label) => match id(label) {
                Some(id) => serde_json::json!({ "step": { "instruction": format!("Click {label}."), "target": id } }),
                None => serde_json::json!({ "blocked": format!("No control named {label} is on screen.") }),
            },
        };
        Some(reply.to_string())
    }

    fn events(&self, request: &ModelRequest) -> (u64, Vec<ModelEvent>) {
        let prompt: String = request
            .messages
            .iter()
            .filter_map(|message| match message {
                ModelMessage::User(parts) => Some(parts.iter().filter_map(|part| match part {
                    ModelContentPart::Text(text) => Some(text.as_str()),
                    ModelContentPart::Image { .. } => None,
                })),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(reply) = self.guide_reply(&format!("{}\n{prompt}", request.system)) {
            return (0, vec![ModelEvent::TextDelta(reply), ModelEvent::Done(ModelStopReason::EndTurn)]);
        }
        let Some(turn) = self.turn(request) else {
            return (0, words(&self.answer(request)));
        };
        if let Some(name) = &turn.tool {
            let arguments = JsonValue::from_serde(turn.input.clone().unwrap_or_else(|| serde_json::json!({})));
            let id = format!("scripted-{}", request.messages.len());
            let call = ToolCall::new(id, name.clone(), arguments);
            let mut events = turn.text.as_deref().map(|text| vec![ModelEvent::TextDelta(text.to_owned())]).unwrap_or_default();
            events.extend([ModelEvent::ToolCall(call), ModelEvent::Done(ModelStopReason::ToolUse)]);
            return (turn.delay_ms, events);
        }
        (turn.delay_ms, words(turn.text.as_deref().unwrap_or("Done.")))
    }
}

fn words(text: &str) -> Vec<ModelEvent> {
    let mut events: Vec<ModelEvent> = text.split_inclusive(' ').map(|word| ModelEvent::TextDelta(word.to_owned())).collect();
    events.push(ModelEvent::Done(ModelStopReason::EndTurn));
    events
}

#[async_trait::async_trait]
impl ModelProvider for ScriptedModel {
    fn id(&self) -> ProviderId {
        ProviderId::new("perry.scripted")
    }

    fn display_name(&self) -> String {
        "Scripted".into()
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::STREAMING | ModelCapabilities::TOOLS | ModelCapabilities::VISION
    }

    fn stream(&self, request: ModelRequest) -> EventStream {
        let (delay, events) = self.events(&request);
        if delay == 0 {
            return Box::pin(futures::stream::iter(events.into_iter().map(Ok)));
        }
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            for event in events {
                let _ = sender.unbounded_send(Ok(event));
            }
        });
        Box::pin(receiver)
    }

    async fn warm(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use perry_brain::model_types::ToolSpec;

    fn request(messages: Vec<ModelMessage>, tools: bool) -> ModelRequest {
        let mut request = ModelRequest::new(messages);
        if tools {
            request.tools = vec![ToolSpec::new("ui.type", "Types.", JsonValue::empty_object())];
        }
        request
    }

    fn script() -> Vec<Turn> {
        serde_json::from_str(r#"[{"tool": "ui.type", "input": {"text": "cedar"}}, {"text": "Typed it."}]"#).unwrap()
    }

    #[test]
    fn a_script_calls_its_tool_first_then_answers_after_the_result() {
        let model = ScriptedModel::new(None, script(), Vec::new());
        let (_, first) = model.events(&request(vec![ModelMessage::user_text("type cedar")], true));
        assert!(matches!(&first[0], ModelEvent::ToolCall(call) if call.name == "ui.type" && call.arguments.get("text").and_then(JsonValue::as_str) == Some("cedar")));
        let call = ToolCall::new("1", "ui.type", JsonValue::empty_object());
        let (_, second) = model.events(&request(
            vec![
                ModelMessage::user_text("type cedar"),
                ModelMessage::Assistant { text: String::new(), tool_calls: vec![call] },
                ModelMessage::ToolResult { call_id: "1".into(), content: vec![], is_error: false },
            ],
            true,
        ));
        assert_eq!(second.first(), Some(&ModelEvent::TextDelta("Typed ".into())));
    }

    #[test]
    fn a_request_that_offers_no_tools_gets_the_plain_reply_and_keeps_the_script() {
        let model = ScriptedModel::new(None, script(), Vec::new());
        let (_, events) = model.events(&request(vec![ModelMessage::user_text("title this")], false));
        assert_eq!(events.first(), Some(&ModelEvent::TextDelta("This ".into())));
    }

    #[test]
    fn a_guide_prompt_gets_the_next_unfinished_label_by_its_control_id_then_done() {
        let model = ScriptedModel::new(None, Vec::new(), vec!["File".into(), "Save".into()]);
        let controls = "Controls:\n[e1] button New\n[e7] menu File\n[e9] menuItem Save";
        let first = format!("{controls}\nIndependently verified steps:\nnone yet\nUser-confirmed steps, not independently verified:\nnone yet\nChoose the single next control");
        assert_eq!(model.guide_reply(&first).unwrap(), r#"{"step":{"instruction":"Click File.","target":"e7"}}"#);
        let second = first.replacen("none yet", "1. Click File.", 1);
        assert_eq!(model.guide_reply(&second).unwrap(), r#"{"step":{"instruction":"Click Save.","target":"e9"}}"#);
        let third = second.replacen("none yet", "Click Save.", 1);
        assert_eq!(model.guide_reply(&third).unwrap(), r#"{"done":true}"#);
    }
}
