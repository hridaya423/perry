pub mod acp_agent;
pub mod acp_registry;
pub mod agent_turn;
pub mod anthropic_wire;
pub mod apple_foundation_model;
pub mod claude_code;
pub mod gemini_wire;
pub mod http_model_provider;
pub mod openai_chat_wire;
pub mod openai_responses_wire;
pub mod provider_preset;
pub mod tool_image_messages;

use base64::Engine;

/// `Data.base64EncodedString()`.
pub fn base64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

/// `Data(base64Encoded:)`.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(text).ok()
}

/// `Data.dataURL(mimeType:)`.
pub fn data_url(data: &[u8], mime_type: &str) -> String {
    format!("data:{mime_type};base64,{}", base64(data))
}

pub(crate) const INCOMPLETE_STREAM_MESSAGE: &str = "The response ended before the model confirmed completion.";
