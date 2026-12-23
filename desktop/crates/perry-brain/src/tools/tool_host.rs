use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::future::BoxFuture;
use perry_core::TrustTier;
use uuid::Uuid;

use crate::cancel;
use crate::error::BrainError;
use crate::json_value::JsonValue;
use crate::model_types::{ModelContentPart, ToolCall, ToolSpec};
use crate::talk::tool_surface::{ToolSurface, tool_gate};

#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    pub call_id: String,
    pub content: Vec<ModelContentPart>,
    pub is_error: bool,
}

impl ToolResult {
    pub fn new(call_id: impl Into<String>, content: Vec<ModelContentPart>, is_error: bool) -> Self {
        Self { call_id: call_id.into(), content, is_error }
    }

    pub fn text(call_id: impl Into<String>, text: impl Into<String>, is_error: bool) -> Self {
        Self::new(call_id, vec![ModelContentPart::Text(text.into())], is_error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolApproval {
    Denied,
    ApprovedOnce,
    ApprovedTyped,
}

pub type ApprovalHandler = Arc<dyn Fn(ToolCall, ToolSpec) -> BoxFuture<'static, ToolApproval> + Send + Sync>;

#[derive(Clone)]
pub struct ToolContext {
    pub run_id: Uuid,
    pub surface: ToolSurface,
    pub thread_id: Option<String>,
    pub red_confirmed: bool,
    pub approve: Option<ApprovalHandler>,
    pub unattended: bool,
}

impl fmt::Debug for ToolContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolContext")
            .field("run_id", &self.run_id)
            .field("surface", &self.surface)
            .field("thread_id", &self.thread_id)
            .field("red_confirmed", &self.red_confirmed)
            .field("approve", &self.approve.is_some())
            .field("unattended", &self.unattended)
            .finish()
    }
}

impl ToolContext {
    pub fn new(surface: ToolSurface) -> Self {
        Self {
            run_id: Uuid::new_v4(),
            surface,
            thread_id: None,
            red_confirmed: false,
            approve: None,
            unattended: false,
        }
    }

    pub fn approving<F, Fut>(mut self, approve: F) -> Self
    where
        F: Fn(ToolCall, ToolSpec) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = ToolApproval> + Send + 'static,
    {
        self.approve = Some(Arc::new(move |call, spec| Box::pin(approve(call, spec))));
        self
    }

    pub fn red_confirmed(mut self, confirmed: bool) -> Self {
        self.red_confirmed = confirmed;
        self
    }

    pub fn thread_id(mut self, thread_id: Option<String>) -> Self {
        self.thread_id = thread_id;
        self
    }

    pub fn unattended(mut self, unattended: bool) -> Self {
        self.unattended = unattended;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolHostError {
    Cancelled,
    UnknownTool(String),
    SurfaceDenied { name: String, surface: ToolSurface },
    SchemaViolation { name: String, detail: String },
    ConfirmationRequired { name: String, tier: TrustTier },
    ApprovalDenied { name: String },
}

impl fmt::Display for ToolHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("The task was stopped before this action ran."),
            Self::UnknownTool(name) => write!(f, "unknown tool: {name}"),
            Self::SurfaceDenied { name, surface } => write!(f, "{name} is not allowed on {}", surface.raw_value()),
            Self::SchemaViolation { name, detail } => write!(f, "{name}: invalid arguments — {detail}"),
            Self::ConfirmationRequired { name, tier } => write!(f, "{name} needs {} confirmation", tier.raw_value()),
            Self::ApprovalDenied { name } => write!(f, "{name} was not approved"),
        }
    }
}

#[async_trait]
pub trait ToolExecutor: Send + Sync {
    fn spec(&self) -> &ToolSpec;
    async fn run(&self, call: ToolCall, context: ToolContext) -> Result<ToolResult, BrainError>;
}

type ExecutorGroups = BTreeMap<String, BTreeMap<String, Arc<dyn ToolExecutor>>>;

/// `PerryToolHost`: validates, gates and approves each call, then runs it.
pub struct PerryToolHost {
    executors: BTreeMap<String, Arc<dyn ToolExecutor>>,
    groups: Mutex<ExecutorGroups>,
}

impl PerryToolHost {
    pub fn new(executors: Vec<Arc<dyn ToolExecutor>>) -> Self {
        let mut by_name = BTreeMap::new();
        for executor in executors {
            by_name.insert(executor.spec().name.clone(), executor);
        }
        Self { executors: by_name, groups: Mutex::new(BTreeMap::new()) }
    }

    pub fn set_executors(&self, executors: Vec<Arc<dyn ToolExecutor>>, group: &str) {
        let mut by_name = BTreeMap::new();
        for executor in executors {
            let name = executor.spec().name.clone();
            if !self.executors.contains_key(&name) {
                by_name.entry(name).or_insert(executor);
            }
        }
        let mut groups = self.groups.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if by_name.is_empty() {
            groups.remove(group);
        } else {
            groups.insert(group.to_owned(), by_name);
        }
    }

    fn executor(&self, name: &str) -> Option<Arc<dyn ToolExecutor>> {
        if let Some(executor) = self.executors.get(name) {
            return Some(executor.clone());
        }
        let groups = self.groups.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        groups.values().find_map(|group| group.get(name).cloned())
    }

    pub fn spec(&self, name: &str) -> Option<ToolSpec> {
        self.executor(name).map(|executor| executor.spec().clone())
    }

    pub fn specs(&self, surface: ToolSurface) -> Vec<ToolSpec> {
        let mut specs: Vec<ToolSpec> = self.executors.values().map(|executor| executor.spec().clone()).collect();
        {
            let groups = self.groups.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            specs.extend(groups.values().flat_map(|group| group.values().map(|executor| executor.spec().clone())));
        }
        let mut specs: Vec<ToolSpec> = specs
            .into_iter()
            .filter(|spec| spec.is_offered(surface) && tool_gate::allows(&spec.name, surface))
            .collect();
        specs.sort_by(|a, b| a.name.cmp(&b.name));
        specs
    }

    pub async fn handle(&self, call: ToolCall, context: ToolContext) -> ToolResult {
        let call_id = call.id.clone();
        let fail = |error: ToolHostError| ToolResult::text(call_id.clone(), error.to_string(), true);
        if cancel::is_cancelled() {
            return fail(ToolHostError::Cancelled);
        }
        let Some(executor) = self.executor(&call.name) else {
            return fail(ToolHostError::UnknownTool(call.name.clone()));
        };
        let spec = executor.spec().clone();
        if let Some(rejection) = tool_gate::check(&call, context.surface) {
            return fail(ToolHostError::SurfaceDenied { name: rejection.tool_name, surface: rejection.surface });
        }
        if !spec.is_offered(context.surface) {
            return fail(ToolHostError::SurfaceDenied { name: call.name.clone(), surface: context.surface });
        }
        if let Some(detail) = Self::validate(&call.arguments, &spec.input_schema) {
            return fail(ToolHostError::SchemaViolation { name: call.name.clone(), detail });
        }
        match spec.tier {
            TrustTier::Green | TrustTier::Yellow => {}
            TrustTier::Orange => {
                let Some(approve) = context.approve.clone() else {
                    return fail(ToolHostError::ConfirmationRequired { name: call.name.clone(), tier: spec.tier });
                };
                let Some(approval) = Self::ask(approve, call.clone(), spec.clone()).await else {
                    return fail(ToolHostError::Cancelled);
                };
                if approval == ToolApproval::Denied {
                    return fail(ToolHostError::ApprovalDenied { name: call.name.clone() });
                }
            }
            TrustTier::Red => {
                let Some(approve) = context.approve.clone() else {
                    return fail(ToolHostError::ConfirmationRequired { name: call.name.clone(), tier: spec.tier });
                };
                let Some(approval) = Self::ask(approve, call.clone(), spec.clone()).await else {
                    return fail(ToolHostError::Cancelled);
                };
                let typed = approval == ToolApproval::ApprovedTyped
                    || (approval == ToolApproval::ApprovedOnce && context.red_confirmed);
                if approval == ToolApproval::Denied || !typed {
                    return fail(if approval == ToolApproval::Denied {
                        ToolHostError::ApprovalDenied { name: call.name.clone() }
                    } else {
                        ToolHostError::ConfirmationRequired { name: call.name.clone(), tier: spec.tier }
                    });
                }
            }
        }
        let name = call.name.clone();
        let id = call.id.clone();
        let run = executor.run(call, context);
        let outcome = match cancel::current() {
            Some(token) => token.admit(|| !token.is_cancelled(), run).await,
            None => Some(run.await),
        };
        match outcome {
            None => fail(ToolHostError::Cancelled),
            Some(Ok(result)) => result,
            Some(Err(error)) => {
                perry_platform::log::warning("ai.perry.brain", "tool-host", &format!("tool {name} failed: {error}"));
                ToolResult::text(id, format!("{name} failed: {error}"), true)
            }
        }
    }

    async fn ask(approve: ApprovalHandler, call: ToolCall, spec: ToolSpec) -> Option<ToolApproval> {
        tokio::select! {
            approval = approve(call, spec) => Some(approval),
            _ = cancel::cancelled() => None,
        }
    }

    pub fn validate(arguments: &JsonValue, schema: &JsonValue) -> Option<String> {
        let kind = schema_type(schema)?;
        validate_value(arguments, schema, "arguments", &kind)
    }
}

fn schema_type(schema: &JsonValue) -> Option<String> {
    match schema.get("type").and_then(JsonValue::as_str) {
        Some(kind) => Some(kind.to_owned()),
        None => schema.get("properties").map(|_| "object".to_owned()),
    }
}

fn not_in(allowed: Option<&JsonValue>, value: &JsonValue) -> bool {
    allowed.and_then(JsonValue::as_array).is_some_and(|allowed| !allowed.contains(value))
}

fn validate_value(value: &JsonValue, schema: &JsonValue, path: &str, expected: &str) -> Option<String> {
    if not_in(schema.get("enum"), value) {
        return Some(format!("{path}: not in enum"));
    }
    match expected {
        "object" => {
            let JsonValue::Object(object) = value else { return Some(format!("{path}: expected object")) };
            let empty = BTreeMap::new();
            let properties = schema.get("properties").and_then(JsonValue::as_object).unwrap_or(&empty);
            if let Some(required) = schema.get("required").and_then(JsonValue::as_array) {
                for key in required.iter().filter_map(JsonValue::as_str) {
                    if !object.contains_key(key) {
                        return Some(format!("{path}: missing required key \"{key}\""));
                    }
                }
            }
            let rejects_unknown = match schema.get("additionalProperties") {
                Some(additional) => additional == &JsonValue::Bool(false),
                None => schema.get("properties").is_some(),
            };
            if rejects_unknown {
                for key in object.keys() {
                    if !properties.contains_key(key) {
                        return Some(format!("{path}: unknown key \"{key}\""));
                    }
                }
            }
            for (key, child) in object {
                let Some(child_schema) = properties.get(key) else { continue };
                if let Some(child_type) = schema_type(child_schema)
                    && let Some(detail) = validate_value(child, child_schema, &format!("{path}.{key}"), &child_type)
                {
                    return Some(detail);
                }
                if child_schema.get("type").is_none() && not_in(child_schema.get("enum"), child) {
                    return Some(format!("{path}.{key}: not in enum"));
                }
            }
            None
        }
        "array" => {
            let JsonValue::Array(items) = value else { return Some(format!("{path}: expected array")) };
            if let Some(item_schema) = schema.get("items")
                && let Some(item_type) = item_schema.get("type").and_then(JsonValue::as_str)
            {
                for (index, child) in items.iter().enumerate() {
                    if let Some(detail) = validate_value(child, item_schema, &format!("{path}[{index}]"), item_type) {
                        return Some(detail);
                    }
                }
            }
            None
        }
        "string" => value.as_str().is_none().then(|| format!("{path}: expected string")),
        "integer" => match value {
            JsonValue::Number(number) if *number == number.round() => None,
            _ => Some(format!("{path}: expected integer")),
        },
        "number" => match value {
            JsonValue::Number(_) => None,
            _ => Some(format!("{path}: expected number")),
        },
        "boolean" => value.as_bool().is_none().then(|| format!("{path}: expected boolean")),
        _ => None,
    }
}
