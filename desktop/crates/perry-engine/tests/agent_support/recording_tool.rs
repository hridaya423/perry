use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, ToolSpec};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};
use perry_core::TrustTier;

pub struct RecordingTool {
    pub spec: ToolSpec,
    pub calls: AtomicUsize,
}

impl RecordingTool {
    pub fn new(name: &str, tier: TrustTier) -> Arc<RecordingTool> {
        let schema =
            JsonValue::object([("type", JsonValue::string("object")), ("properties", JsonValue::empty_object())]);
        Arc::new(RecordingTool {
            spec: ToolSpec::new(name, "Records each call.", schema).tier(tier).surfaces(&[ToolSurface::Agent]),
            calls: AtomicUsize::new(0),
        })
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ToolExecutor for RecordingTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ToolResult::text(call.id, "ran", false))
    }
}
