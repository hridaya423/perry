use std::sync::Arc;

use async_trait::async_trait;

use crate::error::BrainError;
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{ToolCall, ToolSpec};
use crate::perrys::memory_files::MemoryFiles;
use crate::talk::pronunciation::{Pronunciation, PronunciationSource, PronunciationStore};
use crate::talk::tool_surface::ToolSurface;
use crate::tools::file_tools::WorkspaceFileError;
use crate::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};

fn fail<T>(message: impl Into<String>) -> Result<T, BrainError> {
    Err(BrainError::Workspace(WorkspaceFileError::new(message)))
}

fn section_schema() -> JsonValue {
    JsonValue::object([
        ("type", JsonValue::string("string")),
        ("enum", JsonValue::Array(vec![JsonValue::string("profile"), JsonValue::string("context")])),
    ])
}

fn string_type() -> JsonValue {
    JsonValue::object([("type", JsonValue::string("string"))])
}

enum MemoryTool {
    Read(MemoryFiles),
    Write(MemoryFiles),
    Pronunciation(Arc<PronunciationStore>),
}

struct MemoryToolExecutor {
    tool: MemoryTool,
    spec: ToolSpec,
}

/// `MemoryToolExecutors.make`: `memory.read`, `memory.write` and, with a store, `pronunciation.remember`.
pub fn memory_tool_executors(
    files: MemoryFiles,
    pronunciations: Option<Arc<PronunciationStore>>,
) -> Vec<Arc<dyn ToolExecutor>> {
    let agent = [ToolSurface::Agent];
    let mut executors: Vec<Arc<dyn ToolExecutor>> = vec![
        Arc::new(MemoryToolExecutor {
            tool: MemoryTool::Read(files.clone()),
            spec: ToolSpec::new(
                "memory.read",
                "Read Perry's memory files (stable profile and current context).",
                JsonValue::object([
                    ("type", JsonValue::string("object")),
                    ("properties", JsonValue::object([("section", section_schema())])),
                ]),
            )
            .surfaces(&agent)
            .read_only(true),
        }),
        Arc::new(MemoryToolExecutor {
            tool: MemoryTool::Write(files),
            spec: ToolSpec::new(
                "memory.write",
                "Update Perry's memory files (profile = stable preferences, context = current project).",
                JsonValue::object([
                    ("type", JsonValue::string("object")),
                    (
                        "properties",
                        JsonValue::object([
                            ("section", section_schema()),
                            ("text", string_type()),
                            (
                                "mode",
                                JsonValue::object([
                                    ("type", JsonValue::string("string")),
                                    (
                                        "enum",
                                        JsonValue::Array(vec![
                                            JsonValue::string("replace"),
                                            JsonValue::string("append"),
                                        ]),
                                    ),
                                ]),
                            ),
                        ]),
                    ),
                    ("required", JsonValue::Array(vec![JsonValue::string("section"), JsonValue::string("text")])),
                ]),
            )
            .surfaces(&agent),
        }),
    ];
    if let Some(store) = pronunciations {
        executors.push(Arc::new(MemoryToolExecutor {
            tool: MemoryTool::Pronunciation(store),
            spec: ToolSpec::new(
                "pronunciation.remember",
                "Save how to say a name or word when the user corrects you or explains it, e.g. \"it's pronounced Hrid-yah\". Use a simple respelling with hyphens between syllables.",
                JsonValue::object([
                    ("type", JsonValue::string("object")),
                    (
                        "properties",
                        JsonValue::object([
                            (
                                "written",
                                JsonValue::object([
                                    ("type", JsonValue::string("string")),
                                    ("description", JsonValue::string("The word as it is spelled")),
                                ]),
                            ),
                            (
                                "spoken",
                                JsonValue::object([
                                    ("type", JsonValue::string("string")),
                                    ("description", JsonValue::string("A respelling that sounds right, e.g. Hrid-yah")),
                                ]),
                            ),
                        ]),
                    ),
                    ("required", JsonValue::Array(vec![JsonValue::string("written"), JsonValue::string("spoken")])),
                ]),
            )
            .surfaces(&agent),
        }));
    }
    executors
}

#[async_trait]
impl ToolExecutor for MemoryToolExecutor {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        match &self.tool {
            MemoryTool::Read(files) => {
                let text = match call.arguments.at("section").str() {
                    Some("profile") => files.profile(),
                    Some("context") => files.context(),
                    _ => files.prompt_block(),
                };
                Ok(ToolResult::text(call.id, text, false))
            }
            MemoryTool::Write(files) => {
                let (Some(section), Some(text)) = (call.arguments.at("section").str(), call.arguments.at("text").str())
                else {
                    return fail("missing section or text");
                };
                let append = call.arguments.at("mode").str() == Some("append");
                match section {
                    "profile" => files.write_profile(&if append { files.profile() + text } else { text.to_owned() })?,
                    "context" => files.write_context(&if append { files.context() + text } else { text.to_owned() })?,
                    _ => return fail(format!("unknown section: {section}")),
                }
                Ok(ToolResult::text(call.id.clone(), format!("{{\"updated\":\"{section}\"}}"), false))
            }
            MemoryTool::Pronunciation(store) => {
                let (Some(written), Some(spoken)) =
                    (call.arguments.at("written").str(), call.arguments.at("spoken").str())
                else {
                    return fail("missing written or spoken");
                };
                store.set(Pronunciation::new(written, spoken, PronunciationSource::Learned))?;
                Ok(ToolResult::text(call.id.clone(), format!("{{\"saved\":\"{written}\"}}"), false))
            }
        }
    }
}
