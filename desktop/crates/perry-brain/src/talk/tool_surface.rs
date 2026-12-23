use crate::model_types::{ToolCall, ToolSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ToolSurface {
    Talk,
    Guide,
    Agent,
    Suggestions,
}

impl ToolSurface {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Talk => "talk",
            Self::Guide => "guide",
            Self::Agent => "agent",
            Self::Suggestions => "suggestions",
        }
    }
}

pub const OBSERVE_TOOLS: [&str; 5] =
    ["screen.observe", "screen.desktop", "screen.zoom", "document.read", "clipboard.read"];
pub const DRAW_TOOLS: [&str; 7] = ["point", "ring", "arrow", "underline", "caption", "path", "clear"];

/// `ToolGate`.
pub mod tool_gate {
    use super::*;

    pub fn allows(name: &str, surface: ToolSurface) -> bool {
        match surface {
            ToolSurface::Agent | ToolSurface::Talk => true,
            ToolSurface::Suggestions => name == "integrations.list" || name == "integrations.read",
            ToolSurface::Guide => OBSERVE_TOOLS.contains(&name) || DRAW_TOOLS.contains(&name),
        }
    }

    pub fn filter(specs: &[ToolSpec], surface: ToolSurface) -> Vec<ToolSpec> {
        specs.iter().filter(|spec| allows(&spec.name, surface)).cloned().collect()
    }

    pub fn check(call: &ToolCall, surface: ToolSurface) -> Option<ToolRejection> {
        if allows(&call.name, surface) {
            return None;
        }
        perry_platform::log::warning(
            "ai.perry.brain",
            "tool-gate",
            &format!("rejected tool call on {}: {}", surface.raw_value(), call.name),
        );
        Some(ToolRejection { call_id: call.id.clone(), tool_name: call.name.clone(), surface })
    }
}

impl ToolSpec {
    pub fn is_offered(&self, surface: ToolSurface) -> bool {
        self.surfaces.contains(&surface)
            || (surface == ToolSurface::Talk && self.surfaces.contains(&ToolSurface::Agent))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRejection {
    pub call_id: String,
    pub tool_name: String,
    pub surface: ToolSurface,
}

impl ToolRejection {
    pub fn new(call_id: impl Into<String>, tool_name: impl Into<String>, surface: ToolSurface) -> Self {
        Self { call_id: call_id.into(), tool_name: tool_name.into(), surface }
    }
}
