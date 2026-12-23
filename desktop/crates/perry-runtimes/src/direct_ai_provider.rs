#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DirectAiProvider {
    OpenAi,
    Anthropic,
    Gemini,
    OpenRouter,
}

impl DirectAiProvider {
    pub const ALL: [DirectAiProvider; 4] = [Self::OpenAi, Self::Anthropic, Self::Gemini, Self::OpenRouter];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::OpenAi => "openAI",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::OpenRouter => "openRouter",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|provider| provider.raw_value() == raw)
    }

    pub fn runtime_id(self) -> String {
        format!("direct.{}", self.raw_value().to_lowercase())
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Gemini => "Gemini",
            Self::OpenRouter => "OpenRouter",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::OpenAi => "https://api.openai.com",
            Self::Anthropic => "https://api.anthropic.com",
            Self::Gemini => "https://generativelanguage.googleapis.com",
            Self::OpenRouter => "https://openrouter.ai/api",
        }
    }

    /// The provider whose default host equals `host`, ignoring case.
    pub fn from_official_host(host: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|provider| {
            let url = provider.default_base_url();
            let rest = &url[url.find("://").map_or(0, |index| index + 3)..];
            caseless::default_caseless_match_str(&rest[..rest.find('/').unwrap_or(rest.len())], host)
        })
    }
}
