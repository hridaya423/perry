use std::sync::Arc;

use async_trait::async_trait;
use futures::StreamExt;
use perry_platform::on_device_model::{NoOnDeviceModel, OnDeviceModel};
use unicode_segmentation::UnicodeSegmentation;

use crate::cancel;
use crate::error::BrainError;
use crate::http::event_stream;
use crate::model_types::{
    EventStream, ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelProviderError,
    ModelProviderErrorKind, ModelRequest, ModelStopReason, ProviderId,
};

/// `AppleFoundationModelProvider`: the system's on-device model, where one exists.
#[derive(Clone)]
pub struct AppleFoundationModelProvider {
    model: Arc<dyn OnDeviceModel>,
}

impl Default for AppleFoundationModelProvider {
    fn default() -> Self {
        Self::new(Arc::new(NoOnDeviceModel))
    }
}

impl AppleFoundationModelProvider {
    pub fn new(model: Arc<dyn OnDeviceModel>) -> Self {
        Self { model }
    }

    pub fn is_available(&self) -> bool {
        self.model.is_available()
    }

    /// `respond(to:instructions:)`: one whole reply from the on-device model.
    pub async fn respond(&self, prompt: &str, instructions: Option<&str>) -> Result<String, BrainError> {
        let mut snapshots = self.model.stream_response(instructions.unwrap_or_default(), prompt);
        let mut content = String::new();
        while let Some(snapshot) = snapshots.next().await {
            content = snapshot.map_err(|error| BrainError::other(error.0))?;
        }
        Ok(content)
    }

    pub fn prompt(messages: &[ModelMessage]) -> String {
        let mut prompt = String::new();
        for message in messages {
            match message {
                ModelMessage::User(parts) => {
                    for part in parts {
                        if let ModelContentPart::Text(text) = part {
                            prompt += &format!("User: {text}\n");
                        }
                    }
                }
                ModelMessage::Assistant { text, .. } => {
                    if !text.is_empty() {
                        prompt += &format!("Assistant: {text}\n");
                    }
                }
                ModelMessage::ToolResult { call_id, content, .. } => {
                    let text = content
                        .iter()
                        .filter_map(|part| match part {
                            ModelContentPart::Text(text) => Some(text.as_str()),
                            ModelContentPart::Image { .. } => None,
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    prompt += &format!("Tool result ({call_id}): {text}\n");
                }
            }
        }
        prompt
    }
}

#[async_trait]
impl ModelProvider for AppleFoundationModelProvider {
    fn id(&self) -> ProviderId {
        ProviderId::new(ProviderId::APPLE)
    }

    fn display_name(&self) -> String {
        "Apple Intelligence".into()
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities::LOCAL | ModelCapabilities::STREAMING
    }

    fn stream(&self, request: ModelRequest) -> EventStream {
        let model = self.model.clone();
        event_stream(move |sink| async move {
            let id = ProviderId::new(ProviderId::APPLE);
            if !model.is_available() {
                return Err(BrainError::Provider(ModelProviderError::new(
                    ModelProviderErrorKind::Unavailable,
                    id,
                    "Apple Intelligence is not available on this device",
                )));
            }
            let prompt = Self::prompt(&request.messages);
            let mut snapshots = model.stream_response(&request.system, &prompt);
            let mut transcript = 0usize;
            while let Some(snapshot) = snapshots.next().await {
                let content = snapshot.map_err(|error| BrainError::other(error.0))?;
                cancel::check()?;
                let characters: Vec<&str> = content.graphemes(true).collect();
                if characters.len() > transcript {
                    sink.send(ModelEvent::TextDelta(characters[transcript..].concat()));
                    transcript = characters.len();
                }
            }
            sink.send(ModelEvent::Done(ModelStopReason::EndTurn));
            Ok(())
        })
    }

    async fn warm(&self) {
        let _ = self.model.is_available();
    }
}
