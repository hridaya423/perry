use std::sync::Arc;

use async_trait::async_trait;
use perry_core::TrustTier;

use crate::error::BrainError;
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{ToolCall, ToolSpec};
use crate::talk::tool_surface::ToolSurface;
use crate::tools::file_tools::WorkspaceFileError;
use crate::tools::tool_host::{PerryToolHost, ToolContext, ToolExecutor, ToolResult};

#[derive(Debug, Clone, PartialEq)]
pub struct IntegrationOperation {
    pub name: String,
    pub description: String,
    pub is_write: bool,
    pub input_schema: JsonValue,
}

impl IntegrationOperation {
    pub fn new(name: impl Into<String>, description: impl Into<String>, is_write: bool) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            is_write,
            input_schema: JsonValue::object([("type", JsonValue::string("object"))]),
        }
    }

    pub fn input_schema(mut self, schema: JsonValue) -> Self {
        self.input_schema = schema;
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct IntegrationService {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub write_enabled: bool,
    pub operations: Vec<IntegrationOperation>,
}

#[async_trait]
pub trait IntegrationBackend: Send + Sync {
    async fn services(&self) -> Result<Vec<IntegrationService>, BrainError>;
    async fn perform(&self, service: &str, operation: &str, arguments: JsonValue) -> Result<JsonValue, BrainError>;
}

fn fail<T>(message: impl Into<String>) -> Result<T, BrainError> {
    Err(BrainError::Workspace(WorkspaceFileError::new(message)))
}

fn call_schema() -> JsonValue {
    let string_type = || JsonValue::object([("type", JsonValue::string("string"))]);
    JsonValue::object([
        ("type", JsonValue::string("object")),
        (
            "properties",
            JsonValue::object([
                ("service", string_type()),
                ("operation", string_type()),
                ("arguments", JsonValue::object([("description", JsonValue::string("operation-specific arguments"))])),
            ]),
        ),
        ("required", JsonValue::Array(vec![JsonValue::string("service"), JsonValue::string("operation")])),
    ])
}

async fn resolve(
    call: &ToolCall,
    backend: &dyn IntegrationBackend,
    want_write: bool,
) -> Result<(IntegrationService, IntegrationOperation, JsonValue), BrainError> {
    let (Some(service_id), Some(op_name)) = (call.arguments.at("service").str(), call.arguments.at("operation").str())
    else {
        return fail("missing service or operation");
    };
    let services = backend.services().await?;
    let Some(service) = services.iter().find(|service| service.id == service_id || service.name == service_id) else {
        let known = services.iter().map(|service| service.id.as_str()).collect::<Vec<_>>().join(", ");
        return fail(format!(
            "unknown service \"{service_id}\" (connected: {})",
            if known.is_empty() { "none" } else { &known }
        ));
    };
    if !service.connected {
        return fail(format!("{} is not connected — reconnect it in Home > Apps", service.name));
    }
    let Some(operation) = service.operations.iter().find(|operation| operation.name == op_name) else {
        let known = service.operations.iter().map(|operation| operation.name.as_str()).collect::<Vec<_>>().join(", ");
        return fail(format!("unknown operation \"{op_name}\" on {} (has: {known})", service.id));
    };
    if want_write {
        if !operation.is_write {
            return fail(format!("{op_name} is read-only — use integrations.read"));
        }
        if !service.write_enabled {
            return fail(format!("remote writes are off for {} — enable them in Home > Apps", service.name));
        }
    } else if operation.is_write {
        return fail(format!("{op_name} changes remote state — use integrations.write"));
    }
    let arguments = call.arguments.at("arguments").cloned().unwrap_or_else(JsonValue::empty_object);
    if let Some(detail) = PerryToolHost::validate(&arguments, &operation.input_schema) {
        return fail(format!("invalid operation arguments — {detail}"));
    }
    Ok((service.clone(), operation.clone(), arguments))
}

enum IntegrationTool {
    List,
    Read,
    Write,
}

struct IntegrationToolExecutor {
    tool: IntegrationTool,
    spec: ToolSpec,
    backend: Arc<dyn IntegrationBackend>,
}

/// `IntegrationToolExecutors.make`: `integrations.list`, `integrations.read` and `integrations.write`.
pub fn integration_tool_executors(backend: Arc<dyn IntegrationBackend>) -> Vec<Arc<dyn ToolExecutor>> {
    let specs = [
        (
            IntegrationTool::List,
            ToolSpec::new(
                "integrations.list",
                "List connected services and their operations.",
                JsonValue::object([("type", JsonValue::string("object")), ("properties", JsonValue::empty_object())]),
            )
            .surfaces(&[ToolSurface::Agent, ToolSurface::Suggestions])
            .read_only(true),
        ),
        (
            IntegrationTool::Read,
            ToolSpec::new("integrations.read", "Run a read-only operation on a connected service.", call_schema())
                .surfaces(&[ToolSurface::Agent, ToolSurface::Suggestions])
                .read_only(true),
        ),
        (
            IntegrationTool::Write,
            ToolSpec::new(
                "integrations.write",
                "Run an operation that changes a connected service. Requires approval.",
                call_schema(),
            )
            .tier(TrustTier::Orange)
            .surfaces(&[ToolSurface::Agent]),
        ),
    ];
    specs
        .into_iter()
        .map(|(tool, spec)| {
            Arc::new(IntegrationToolExecutor { tool, spec, backend: backend.clone() }) as Arc<dyn ToolExecutor>
        })
        .collect()
}

#[async_trait]
impl ToolExecutor for IntegrationToolExecutor {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        let value = match self.tool {
            IntegrationTool::List => {
                let services = self.backend.services().await?;
                JsonValue::object([(
                    "services",
                    JsonValue::Array(
                        services
                            .iter()
                            .filter(|service| service.connected)
                            .map(|service| {
                                JsonValue::object([
                                    ("id", JsonValue::string(&service.id)),
                                    ("name", JsonValue::string(&service.name)),
                                    ("connected", JsonValue::Bool(service.connected)),
                                    ("writeEnabled", JsonValue::Bool(service.write_enabled)),
                                    (
                                        "operations",
                                        JsonValue::Array(
                                            service
                                                .operations
                                                .iter()
                                                .map(|operation| {
                                                    JsonValue::object([
                                                        ("name", JsonValue::string(&operation.name)),
                                                        ("description", JsonValue::string(&operation.description)),
                                                        ("isWrite", JsonValue::Bool(operation.is_write)),
                                                    ])
                                                })
                                                .collect(),
                                        ),
                                    ),
                                ])
                            })
                            .collect(),
                    ),
                )])
            }
            IntegrationTool::Read | IntegrationTool::Write => {
                let want_write = matches!(self.tool, IntegrationTool::Write);
                let (service, operation, arguments) = resolve(&call, self.backend.as_ref(), want_write).await?;
                self.backend.perform(&service.id, &operation.name, arguments).await?
            }
        };
        Ok(ToolResult::text(call.id, value.to_json_string(), false))
    }
}
