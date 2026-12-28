use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::StreamExt;

use super::personal_details::{PersonalDetails, Redactor, RestoringText};
use crate::error::BrainError;
use crate::http::event_stream;
use crate::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelRequest, ModelTier,
    ProviderId, ToolCall, ToolExecutionHandler,
};
use crate::router::provider_router::RouteDecision;

pub type KnownNames = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// `RedactionVaults`: one redactor per conversation, so placeholders stay stable across turns.
pub struct RedactionVaults {
    known_names: KnownNames,
    vaults: Mutex<HashMap<String, Arc<Redactor>>>,
}

impl RedactionVaults {
    pub fn new(known_names: KnownNames) -> Self {
        Self { known_names, vaults: Mutex::new(HashMap::new()) }
    }

    pub fn redactor(&self, conversation_key: Option<&str>) -> Arc<Redactor> {
        let Some(key) = conversation_key else { return Arc::new(Redactor::new((self.known_names)())) };
        let mut vaults = self.vaults.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        vaults.entry(key.to_owned()).or_insert_with(|| Arc::new(Redactor::new((self.known_names)()))).clone()
    }
}

/// `RedactingProvider`: the base model sees placeholders; the user and the tools see real values.
pub struct RedactingProvider {
    base: Arc<dyn ModelProvider>,
    vaults: Arc<RedactionVaults>,
}

impl RedactingProvider {
    pub fn new(base: Arc<dyn ModelProvider>, vaults: Arc<RedactionVaults>) -> Self {
        Self { base, vaults }
    }

    pub fn redacted(request: &ModelRequest, redactor: &Redactor) -> ModelRequest {
        let mut request = request.clone();
        request.system = [redactor.redact(&request.system), PersonalDetails::NOTE.to_owned()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        request.messages = request
            .messages
            .iter()
            .map(|message| match message {
                ModelMessage::User(parts) => {
                    ModelMessage::User(parts.iter().map(|part| Self::redact(part, redactor)).collect())
                }
                ModelMessage::Assistant { text, tool_calls } => ModelMessage::Assistant {
                    text: redactor.redact(text),
                    tool_calls: tool_calls
                        .iter()
                        .map(|call| {
                            ToolCall::new(call.id.clone(), call.name.clone(), redactor.redact_value(&call.arguments))
                        })
                        .collect(),
                },
                ModelMessage::ToolResult { call_id, content, is_error } => ModelMessage::ToolResult {
                    call_id: call_id.clone(),
                    content: content.iter().map(|part| Self::redact(part, redactor)).collect(),
                    is_error: *is_error,
                },
            })
            .collect();
        request
    }

    pub fn redact(part: &ModelContentPart, redactor: &Redactor) -> ModelContentPart {
        match part {
            ModelContentPart::Text(text) => ModelContentPart::Text(redactor.redact(text)),
            other => other.clone(),
        }
    }

    fn restoring(mut events: EventStream, redactor: Arc<Redactor>) -> EventStream {
        event_stream(move |sink| async move {
            let mut text = RestoringText::new(redactor.clone());
            while let Some(event) = events.next().await {
                match event? {
                    ModelEvent::TextDelta(chunk) => {
                        let ready = text.feed(&chunk);
                        if !ready.is_empty() {
                            sink.send(ModelEvent::TextDelta(ready));
                        }
                    }
                    ModelEvent::ToolCall(call) => {
                        let held = text.flush();
                        if !held.is_empty() {
                            sink.send(ModelEvent::TextDelta(held));
                        }
                        sink.send(ModelEvent::ToolCall(ToolCall::new(
                            call.id,
                            call.name,
                            redactor.restore_value(&call.arguments),
                        )));
                    }
                    other => {
                        let held = text.flush();
                        if !held.is_empty() {
                            sink.send(ModelEvent::TextDelta(held));
                        }
                        sink.send(other);
                    }
                }
            }
            let held = text.flush();
            if !held.is_empty() {
                sink.send(ModelEvent::TextDelta(held));
            }
            Ok(())
        })
    }
}

#[async_trait]
impl ModelProvider for RedactingProvider {
    fn id(&self) -> ProviderId {
        self.base.id()
    }
    fn display_name(&self) -> String {
        self.base.display_name()
    }
    fn capabilities(&self) -> ModelCapabilities {
        self.base.capabilities()
    }
    fn executes_tools(&self) -> bool {
        self.base.executes_tools()
    }
    fn stream(&self, request: ModelRequest) -> EventStream {
        let redactor = self.vaults.redactor(request.conversation_key.as_deref());
        Self::restoring(self.base.stream(Self::redacted(&request, &redactor)), redactor)
    }
    fn stream_with_tools(&self, request: ModelRequest, execute_tool: ToolExecutionHandler) -> EventStream {
        let redactor = self.vaults.redactor(request.conversation_key.as_deref());
        let tool_redactor = redactor.clone();
        let handler: ToolExecutionHandler = Arc::new(move |call: ToolCall| {
            let redactor = tool_redactor.clone();
            let execute_tool = execute_tool.clone();
            Box::pin(async move {
                let restored =
                    ToolCall::new(call.id.clone(), call.name.clone(), redactor.restore_value(&call.arguments));
                let mut result = execute_tool(restored).await?;
                result.content = result.content.iter().map(|part| Self::redact(part, &redactor)).collect();
                Ok::<_, BrainError>(result)
            })
        });
        Self::restoring(self.base.stream_with_tools(Self::redacted(&request, &redactor), handler), redactor)
    }
    async fn warm(&self) {
        self.base.warm().await
    }
    fn prepare(&self, request: &ModelRequest) {
        let redactor = self.vaults.redactor(request.conversation_key.as_deref());
        self.base.prepare(&Self::redacted(request, &redactor))
    }
    async fn context_window(&self, tier: ModelTier) -> Result<Option<i64>, BrainError> {
        self.base.context_window(tier).await
    }
}

impl RouteDecision {
    pub fn hiding_personal_details(self, vaults: &Arc<RedactionVaults>) -> RouteDecision {
        if self.provider.capabilities().contains(ModelCapabilities::LOCAL) || self.provider.id().0 == ProviderId::APPLE
        {
            return self;
        }
        RouteDecision {
            provider: Arc::new(RedactingProvider::new(self.provider, vaults.clone())),
            explanation: self.explanation,
        }
    }
}
