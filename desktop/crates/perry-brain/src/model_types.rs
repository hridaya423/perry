use std::collections::BTreeSet;
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use futures::Stream;
use futures::future::BoxFuture;
use perry_core::{Date, TrustTier};

use crate::error::BrainError;
use crate::json_value::JsonValue;
use crate::providers::provider_preset::ProviderPreset;
use crate::talk::tool_surface::ToolSurface;
use crate::tools::tool_host::ToolResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ModelCapabilities(pub u32);

impl ModelCapabilities {
    pub const NONE: Self = Self(0);
    pub const VISION: Self = Self(1 << 0);
    pub const TOOLS: Self = Self(1 << 1);
    pub const STREAMING: Self = Self(1 << 2);
    pub const LOCAL: Self = Self(1 << 4);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_superset(self, other: Self) -> bool {
        self.contains(other)
    }

    pub const fn is_subset(self, other: Self) -> bool {
        other.contains(self)
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for ModelCapabilities {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        self.union(other)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelTier {
    #[default]
    Fast,
    Deep,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct ProviderId(pub String);

impl ProviderId {
    pub const CODEX: &'static str = "codex";
    pub const OPENAI: &'static str = "openai";
    pub const ANTHROPIC: &'static str = "anthropic";
    pub const GEMINI: &'static str = "gemini";
    pub const OPENROUTER: &'static str = "openrouter";
    pub const LOCAL: &'static str = "local";
    pub const APPLE: &'static str = "apple";
    pub const CLAUDE_CODE: &'static str = "claude-code";

    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn display_name(&self) -> String {
        match self.0.as_str() {
            Self::CODEX => "ChatGPT".into(),
            Self::LOCAL => "Your local model".into(),
            Self::APPLE => "Apple Intelligence".into(),
            Self::CLAUDE_CODE => "Claude Code".into(),
            other => ProviderPreset::preset(other).map_or_else(|| other.to_owned(), |preset| preset.name.to_owned()),
        }
    }
}

impl From<&str> for ProviderId {
    fn from(raw: &str) -> Self {
        Self(raw.to_owned())
    }
}

impl PartialEq<&str> for ProviderId {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelContentPart {
    Text(String),
    Image { data: Vec<u8>, mime_type: String },
}

impl ModelContentPart {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    pub fn image(data: impl Into<Vec<u8>>, mime_type: impl Into<String>) -> Self {
        Self::Image { data: data.into(), mime_type: mime_type.into() }
    }

    pub fn is_image(&self) -> bool {
        matches!(self, Self::Image { .. })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelMessage {
    User(Vec<ModelContentPart>),
    Assistant { text: String, tool_calls: Vec<ToolCall> },
    ToolResult { call_id: String, content: Vec<ModelContentPart>, is_error: bool },
}

impl ModelMessage {
    pub fn user_text(text: impl Into<String>) -> Self {
        Self::User(vec![ModelContentPart::Text(text.into())])
    }

    pub fn assistant(text: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self::Assistant { text: text.into(), tool_calls }
    }

    pub fn tool_result(call_id: impl Into<String>, content: Vec<ModelContentPart>, is_error: bool) -> Self {
        Self::ToolResult { call_id: call_id.into(), content, is_error }
    }
}

/// `[ModelContentPart].joinedText`.
pub fn joined_text(parts: &[ModelContentPart]) -> String {
    parts
        .iter()
        .filter_map(|part| match part {
            ModelContentPart::Text(text) => Some(text.as_str()),
            ModelContentPart::Image { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn contains_image(parts: &[ModelContentPart]) -> bool {
    parts.iter().any(ModelContentPart::is_image)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: JsonValue,
    pub tier: TrustTier,
    pub surfaces: BTreeSet<ToolSurface>,
    pub read_only: bool,
    pub required_capabilities: ModelCapabilities,
}

impl ToolSpec {
    /// Defaults as Swift's initializer: green, offered on talk, guide and agent, writable, needs tools.
    pub fn new(name: impl Into<String>, description: impl Into<String>, input_schema: JsonValue) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            input_schema,
            tier: TrustTier::Green,
            surfaces: [ToolSurface::Talk, ToolSurface::Guide, ToolSurface::Agent].into_iter().collect(),
            read_only: false,
            required_capabilities: ModelCapabilities::TOOLS,
        }
    }

    pub fn tier(mut self, tier: TrustTier) -> Self {
        self.tier = tier;
        self
    }

    pub fn surfaces(mut self, surfaces: &[ToolSurface]) -> Self {
        self.surfaces = surfaces.iter().copied().collect();
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Always includes `.tools`, as Swift's initializer does.
    pub fn requiring(mut self, capabilities: ModelCapabilities) -> Self {
        self.required_capabilities = capabilities.union(ModelCapabilities::TOOLS);
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: JsonValue,
}

impl ToolCall {
    pub fn new(id: impl Into<String>, name: impl Into<String>, arguments: JsonValue) -> Self {
        Self { id: id.into(), name: name.into(), arguments }
    }

    /// `argumentsJSON`.
    pub fn arguments_json(&self) -> String {
        self.arguments.to_json_string()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRequest {
    pub system: String,
    pub messages: Vec<ModelMessage>,
    pub tools: Vec<ToolSpec>,
    pub tier: ModelTier,
    pub max_output_tokens: i64,
    pub conversation_key: Option<String>,
}

impl ModelRequest {
    /// Defaults as Swift's initializer: empty system, no tools, fast, 4096 output tokens.
    pub fn new(messages: Vec<ModelMessage>) -> Self {
        Self {
            system: String::new(),
            messages,
            tools: Vec::new(),
            tier: ModelTier::Fast,
            max_output_tokens: 4096,
            conversation_key: None,
        }
    }

    pub fn system(mut self, system: impl Into<String>) -> Self {
        self.system = system.into();
        self
    }

    pub fn tools(mut self, tools: Vec<ToolSpec>) -> Self {
        self.tools = tools;
        self
    }

    pub fn tier(mut self, tier: ModelTier) -> Self {
        self.tier = tier;
        self
    }

    pub fn max_output_tokens(mut self, tokens: i64) -> Self {
        self.max_output_tokens = tokens;
        self
    }

    pub fn conversation_key(mut self, key: Option<String>) -> Self {
        self.conversation_key = key;
        self
    }

    pub fn reserving_output(&self, context_window: Option<i64>) -> Result<ModelRequest, BrainError> {
        let Some(context_window) = context_window else { return Ok(self.clone()) };
        if context_window <= 0 {
            return Err(BrainError::ModelContext(ModelContextError::InvalidCapacity));
        }
        let mut request = self.clone();
        request.max_output_tokens = self.max_output_tokens.min((context_window / 4).max(1));
        let input = self.text_token_estimate();
        if input > context_window - request.max_output_tokens {
            return Err(BrainError::ModelContext(ModelContextError::RequestTooLarge));
        }
        Ok(request)
    }

    pub fn remaining_input_budget(&self, capacity: Option<i64>) -> Result<Option<i64>, BrainError> {
        let Some(capacity) = capacity else { return Ok(None) };
        let request = self.reserving_output(Some(capacity))?;
        let input = request.text_token_estimate();
        Ok(Some(capacity - request.max_output_tokens - input))
    }

    fn text_token_estimate(&self) -> i64 {
        let mut size = self.system.len() as i64 + 512;
        for tool in &self.tools {
            size += (tool.name.len() + tool.description.len() + tool.input_schema.data().len()) as i64 + 64;
        }
        for message in &self.messages {
            size += 32;
            let owned;
            let parts: &[ModelContentPart] = match message {
                ModelMessage::User(content) => content,
                ModelMessage::Assistant { text, tool_calls } => {
                    owned = vec![ModelContentPart::Text(text.clone())];
                    for call in tool_calls {
                        size += (call.id.len() + call.name.len() + call.arguments.data().len()) as i64 + 32;
                    }
                    &owned
                }
                ModelMessage::ToolResult { call_id, content, .. } => {
                    size += call_id.len() as i64;
                    content
                }
            };
            for part in parts {
                if let ModelContentPart::Text(text) = part {
                    size += text.len() as i64;
                }
            }
        }
        (size + 1) / 2
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelStopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Cancelled,
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelEvent {
    TextDelta(String),
    ToolCall(ToolCall),
    Usage { input_tokens: i64, output_tokens: i64 },
    Done(ModelStopReason),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelProviderErrorKind {
    NotConfigured,
    Unauthenticated,
    RateLimited { reset_at: Option<Date> },
    Http(i64),
    Network,
    Malformed,
    Unavailable,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelProviderError {
    pub kind: ModelProviderErrorKind,
    pub provider: ProviderId,
    pub message: String,
}

impl ModelProviderError {
    pub fn new(kind: ModelProviderErrorKind, provider: impl Into<ProviderId>, message: impl Into<String>) -> Self {
        Self { kind, provider: provider.into(), message: message.into() }
    }
}

impl From<String> for ProviderId {
    fn from(raw: String) -> Self {
        Self(raw)
    }
}

impl From<&ProviderId> for ProviderId {
    fn from(id: &ProviderId) -> Self {
        id.clone()
    }
}

impl fmt::Display for ModelProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelContextError {
    InvalidCapacity,
    RequestTooLarge,
}

impl fmt::Display for ModelContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidCapacity => "This brain reported a size I can’t use. Check its server settings.",
            Self::RequestTooLarge => {
                "That’s too long for this brain. Shorten your message or choose a brain that takes more text. Your conversation is saved."
            }
        })
    }
}

pub type EventStream = Pin<Box<dyn Stream<Item = Result<ModelEvent, BrainError>> + Send>>;

/// `ToolExecutionHandler`: runs a tool the provider's agent asked for.
pub type ToolExecutionHandler =
    Arc<dyn Fn(ToolCall) -> BoxFuture<'static, Result<ToolResult, BrainError>> + Send + Sync>;

#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn id(&self) -> ProviderId;
    fn display_name(&self) -> String;
    fn capabilities(&self) -> ModelCapabilities;
    /// True when the provider runs tools itself through the handler passed to [`Self::stream_with_tools`].
    fn executes_tools(&self) -> bool {
        false
    }
    fn stream(&self, request: ModelRequest) -> EventStream;
    fn stream_with_tools(&self, request: ModelRequest, execute_tool: ToolExecutionHandler) -> EventStream {
        let _ = execute_tool;
        self.stream(request)
    }
    async fn warm(&self);
    /// Gets ready for a request like this one. Nothing the user wrote in it may be sent anywhere.
    fn prepare(&self, request: &ModelRequest) {
        let _ = request;
    }
    async fn context_window(&self, tier: ModelTier) -> Result<Option<i64>, BrainError> {
        let _ = tier;
        Ok(None)
    }
}

#[async_trait]
impl<P: ModelProvider + ?Sized> ModelProvider for Arc<P> {
    fn id(&self) -> ProviderId {
        (**self).id()
    }
    fn display_name(&self) -> String {
        (**self).display_name()
    }
    fn capabilities(&self) -> ModelCapabilities {
        (**self).capabilities()
    }
    fn executes_tools(&self) -> bool {
        (**self).executes_tools()
    }
    fn stream(&self, request: ModelRequest) -> EventStream {
        (**self).stream(request)
    }
    fn stream_with_tools(&self, request: ModelRequest, execute_tool: ToolExecutionHandler) -> EventStream {
        (**self).stream_with_tools(request, execute_tool)
    }
    async fn warm(&self) {
        (**self).warm().await
    }
    fn prepare(&self, request: &ModelRequest) {
        (**self).prepare(request)
    }
    async fn context_window(&self, tier: ModelTier) -> Result<Option<i64>, BrainError> {
        (**self).context_window(tier).await
    }
}
