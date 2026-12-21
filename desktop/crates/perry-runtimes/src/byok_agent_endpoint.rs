#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByokAgentEndpoint {
    /// The provider's base URL as Foundation's `URL.absoluteString`.
    pub base_url: String,
    pub model: String,
}

impl ByokAgentEndpoint {
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self { base_url: base_url.into(), model: model.into() }
    }
}
