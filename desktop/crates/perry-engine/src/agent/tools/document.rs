//! `DocumentTools`: document.read.

use std::sync::Arc;

use async_trait::async_trait;
use perry_brain::error::BrainError;
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, ToolSpec};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};
use perry_core::text::character_count;
use perry_drivers::models::screen::ScreenWindowTarget;
use perry_platform::accessibility::Accessibility;
use perry_platform::pdf_text::PdfText;

use crate::agent::worker_context::{ToolWorkerContext, application_resources, cancellable};
use crate::agent::worker_lease::worker_error;

const MAX_CHARS: usize = 20_000;
const TEXT_ROLES: [&str; 5] = ["AXTextArea", "AXWebArea", "AXTextField", "AXStaticText", "AXScrollArea"];

pub struct DocumentTools {
    pub worker: ToolWorkerContext,
    pub accessibility: Arc<dyn Accessibility>,
    pub pdf: Arc<dyn PdfText>,
}

impl DocumentTools {
    pub fn executors(self) -> Vec<Arc<dyn ToolExecutor>> {
        let schema = JsonValue::object([
            ("type", JsonValue::string("object")),
            (
                "properties",
                JsonValue::object([
                    ("bundleID", JsonValue::object([("type", JsonValue::string("string"))])),
                    ("maxChars", JsonValue::object([("type", JsonValue::string("integer"))])),
                ]),
            ),
        ]);
        vec![Arc::new(DocumentRead {
            spec: ToolSpec::new(
                "document.read",
                "Read the full text of the selected document window (editor, note, PDF, page). screen.observe cuts each value at 200 characters; this returns up to 20,000.",
                schema,
            )
            .surfaces(&[ToolSurface::Talk, ToolSurface::Guide, ToolSurface::Agent]),
            tools: self,
        })]
    }

    /// The text of the PDF the target window shows: the focused document, when the target app has focus.
    fn open_file_text(&self, target: &ScreenWindowTarget) -> Option<String> {
        let focused = self.accessibility.focused_element().ok()??;
        if i64::from(focused.app.process_id) != i64::from(target.process_id) {
            return None;
        }
        let path = self.accessibility.focused_document_path().ok()??;
        if !path.extension().is_some_and(|extension| extension.to_string_lossy().to_lowercase() == "pdf") {
            return None;
        }
        self.pdf.text(&path).ok().filter(|text| !text.is_empty())
    }
}

struct DocumentRead {
    spec: ToolSpec,
    tools: DocumentTools,
}

#[async_trait]
impl ToolExecutor for DocumentRead {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, context: ToolContext) -> Result<ToolResult, BrainError> {
        let bundle_id = call.arguments.get("bundleID").and_then(JsonValue::as_str);
        let max_chars = call
            .arguments
            .get("maxChars")
            .and_then(JsonValue::as_f64)
            .map_or(MAX_CHARS, |value| (value as i64).clamp(0, MAX_CHARS as i64) as usize);
        let observations = self.tools.worker.observations.clone();
        let hint = observations.prepare_capture(context.run_id, bundle_id, None).map_err(worker_error)?;
        let tools = &self.tools;
        let call = &call;
        tools
            .worker
            .with_worker(context.run_id, application_resources(bundle_id), |worker| async move {
                let captured = cancellable(worker.capture(Some(&hint), true)).await?;
                observations.set_target(captured.target.hint(), context.run_id);
                let best = captured
                    .accessibility_snapshot_model
                    .as_ref()
                    .map(|snapshot| snapshot.elements.as_slice())
                    .unwrap_or_default()
                    .iter()
                    .filter(|element| TEXT_ROLES.contains(&element.raw_role.as_deref().unwrap_or_default()))
                    .filter_map(|element| captured.element_details.get(&element.stable_id)?.value.clone())
                    .fold(None::<String>, |best, value| match best {
                        Some(best) if character_count(&value) <= character_count(&best) => Some(best),
                        _ => Some(value),
                    });
                let target = &captured.target;
                let Some(mut text) = tools.open_file_text(target).or(best) else {
                    return Ok(ToolResult::text(
                        call.id.clone(),
                        format!("document.read: no text-bearing element in {} ({})", target.title, target.bundle_id),
                        true,
                    ));
                };
                let mut header = format!("document: {} ({})", target.title, target.bundle_id);
                if character_count(&text) > max_chars {
                    text = text.chars().take(max_chars).collect();
                    header += &format!(" — truncated at {max_chars} chars");
                }
                Ok(ToolResult::text(call.id.clone(), format!("{header}\n{text}"), false))
            })
            .await
    }
}
