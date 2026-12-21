//! Perry's brain: model providers, routing, prompts, tools and the agent loop, ported from the Swift `PerryBrain` package.

pub mod brain_model_defaults;
pub mod cancel;
pub mod codex;
pub mod conversation_context;
pub mod error;
pub mod fs_util;
pub mod geometry;
pub mod grounding;
pub mod http;
pub mod json_value;
pub mod mcp;
pub mod model_fit;
pub mod model_types;
pub mod oauth;
pub mod perrys;
pub mod privacy;
pub mod prompt;
pub mod providers;
pub mod router;
pub mod serde_util;
pub mod setup_advisor;
pub mod talk;
pub mod thread_store;
pub mod tools;
pub mod unicode_regex;
