use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use uuid::Uuid;

use crate::error::BrainError;
use crate::json_value::JsonValue;
use crate::mcp::server::McpBridge;
use crate::model_types::{ModelContentPart, ModelMessage, ToolCall, ToolExecutionHandler, ToolSpec, joined_text};
use crate::tools::tool_host::ToolResult;

/// `AgentTurnPrompt`: earlier turns as a text transcript, plus the latest user turn's parts.
pub struct AgentTurnPrompt {
    pub earlier: Option<String>,
    pub latest: Vec<ModelContentPart>,
}

impl AgentTurnPrompt {
    pub fn new(messages: &[ModelMessage]) -> Self {
        let last_user = messages.iter().rposition(|message| matches!(message, ModelMessage::User(_)));
        let mut transcript = Vec::new();
        let mut latest = Vec::new();
        for (index, message) in messages.iter().enumerate() {
            match message {
                ModelMessage::User(parts) if Some(index) == last_user => latest = parts.clone(),
                ModelMessage::User(parts) => {
                    let text = joined_text(parts);
                    if !text.is_empty() {
                        transcript.push(format!("User: {text}"));
                    }
                }
                ModelMessage::Assistant { text, .. } => {
                    if !text.is_empty() {
                        transcript.push(format!("You: {text}"));
                    }
                }
                ModelMessage::ToolResult { .. } => {}
            }
        }
        let earlier =
            (!transcript.is_empty()).then(|| format!("Earlier in this conversation:\n{}", transcript.join("\n")));
        Self { earlier, latest }
    }
}

/// `AgentTurnStop`: the first error that stopped the turn, with a hook that fires once.
#[derive(Default)]
pub struct AgentTurnStop {
    stored: Mutex<Option<BrainError>>,
    on_stop: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl AgentTurnStop {
    pub fn reason(&self) -> Option<BrainError> {
        self.stored.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub fn set_on_stop(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.on_stop.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Box::new(hook));
    }

    pub fn stop(&self, error: BrainError) {
        let first = {
            let mut stored = self.stored.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if stored.is_some() {
                false
            } else {
                *stored = Some(error);
                true
            }
        };
        if first && let Some(hook) = self.on_stop.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref() {
            hook();
        }
    }
}

/// `toolName.replacingOccurrences(of: "[^a-zA-Z0-9_-]", with: "_")`.
pub fn wire_safe(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

/// `AgentTurnBridge`: Perry's tools under wire-safe names, for an agent that reaches them over MCP.
pub struct AgentTurnBridge {
    pub specs: Vec<ToolSpec>,
    pub wire_names: BTreeMap<String, String>,
    execute: ToolExecutionHandler,
    stop: Arc<AgentTurnStop>,
    drops_images: bool,
}

impl AgentTurnBridge {
    pub fn new(
        tools: &[ToolSpec],
        execute: ToolExecutionHandler,
        stop: Arc<AgentTurnStop>,
        drops_images: bool,
    ) -> Self {
        let mut names = BTreeMap::new();
        let mut specs = Vec::new();
        for tool in tools {
            let wire = wire_safe(&tool.name);
            if names.contains_key(&wire) {
                continue;
            }
            names.insert(wire.clone(), tool.name.clone());
            let mut spec = tool.clone();
            spec.name = wire;
            specs.push(spec);
        }
        Self { specs, wire_names: names, execute, stop, drops_images }
    }
}

#[async_trait]
impl McpBridge for AgentTurnBridge {
    async fn tools(&self) -> Result<Vec<ToolSpec>, BrainError> {
        Ok(self.specs.clone())
    }

    async fn call(&self, name: &str, arguments: JsonValue) -> Result<ToolResult, BrainError> {
        let Some(original) = self.wire_names.get(name) else {
            return Ok(ToolResult::text(
                perry_core::uuid_string(Uuid::new_v4()),
                format!("Unknown tool {name}."),
                true,
            ));
        };
        let call = ToolCall::new(perry_core::uuid_string(Uuid::new_v4()), original.clone(), arguments);
        match (self.execute)(call).await {
            Ok(mut result) => {
                if self.drops_images {
                    for part in &mut result.content {
                        if part.is_image() {
                            *part = ModelContentPart::text("[A screenshot was here. This agent can’t read images.]");
                        }
                    }
                }
                Ok(result)
            }
            Err(error) => {
                self.stop.stop(error.clone());
                Err(error)
            }
        }
    }
}
