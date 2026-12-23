use std::sync::RwLock;

use crate::model_types::ModelTier;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrainModelDefaults {
    pub fast: String,
    pub deep: String,
}

impl BrainModelDefaults {
    pub fn new(fast: impl Into<String>, deep: impl Into<String>) -> Self {
        Self { fast: fast.into(), deep: deep.into() }
    }

    pub fn model(&self, tier: ModelTier) -> &str {
        match tier {
            ModelTier::Fast => &self.fast,
            ModelTier::Deep => &self.deep,
        }
    }
}

/// `BrainModelCatalog`: settable defaults per provider.
pub mod catalog {
    use super::*;

    macro_rules! entry {
        ($name:ident, $set:ident, $slot:ident, $fast:literal, $deep:literal) => {
            static $slot: RwLock<Option<BrainModelDefaults>> = RwLock::new(None);

            pub fn $name() -> BrainModelDefaults {
                $slot
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone()
                    .unwrap_or_else(|| BrainModelDefaults::new($fast, $deep))
            }

            pub fn $set(defaults: BrainModelDefaults) {
                *$slot.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(defaults);
            }
        };
    }

    entry!(open_ai, set_open_ai, OPEN_AI, "gpt-5-mini", "gpt-5");
    entry!(anthropic, set_anthropic, ANTHROPIC, "claude-haiku-5-5", "claude-sonnet-5-5");
    entry!(claude_code, set_claude_code, CLAUDE_CODE, "claude-haiku-5-5", "claude-sonnet-5-5");
    entry!(gemini, set_gemini, GEMINI, "gemini-2.5-flash", "gemini-2.5-pro");
    entry!(open_router, set_open_router, OPEN_ROUTER, "openai/gpt-5-mini", "openai/gpt-5");
    entry!(codex, set_codex, CODEX, "gpt-5.6-terra", "gpt-6-luna");
}
