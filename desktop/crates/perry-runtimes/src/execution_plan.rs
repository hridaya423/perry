//! `ExecutionPlan` and `ExecutableAction`: typed effects, validated at construction and
//! serialized in the shape Swift's synthesized `Codable` writes.

use std::collections::BTreeSet;

use perry_core::action_policy::{ActionId, ApprovalScope, IdempotencyPolicy};
use perry_core::json;
use perry_core::task_id::TaskId;
use perry_core::text;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

use crate::errors::{ExecutablePlanError, RuntimeError};
use crate::file_url::FileUrl;
use crate::strict_json::{DecodeResult, Fields, FromJson, enum_payload, serde_value};
use crate::swift_text::same_text;

type Validation = Result<(), ExecutablePlanError>;

fn invalid(message: &str) -> ExecutablePlanError {
    ExecutablePlanError::invalid(message)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ExecutionScope {
    ComputerControl,
    WorkspaceWrite,
    IntegrationWrite,
    SandboxedExecution,
}

impl ExecutionScope {
    pub const ALL: [ExecutionScope; 4] =
        [Self::ComputerControl, Self::WorkspaceWrite, Self::IntegrationWrite, Self::SandboxedExecution];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::ComputerControl => "computerControl",
            Self::WorkspaceWrite => "workspaceWrite",
            Self::IntegrationWrite => "integrationWrite",
            Self::SandboxedExecution => "sandboxedExecution",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scope| scope.raw_value() == raw)
    }
}

impl FromJson for ExecutionScope {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        let raw = String::from_json(value)?;
        Self::from_raw(&raw).ok_or_else(|| {
            RuntimeError::Decoding(crate::errors::DecodingError::Corrupt(format!(
                "Cannot initialize ExecutionScope from invalid String value {raw}"
            )))
        })
    }
}

fn unique_text<'a>(values: impl IntoIterator<Item = &'a str>) -> bool {
    let mut seen = BTreeSet::new();
    values.into_iter().all(|value| seen.insert(value.nfc().collect::<String>()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionPlan {
    schema_version: i64,
    plan_id: Uuid,
    task_id: TaskId,
    goal: String,
    actions: Vec<ExecutableAction>,
    requested_scopes: BTreeSet<ExecutionScope>,
}

impl ExecutionPlan {
    pub const CURRENT_VERSION: i64 = 1;

    pub fn new(
        task_id: TaskId,
        goal: impl Into<String>,
        actions: Vec<ExecutableAction>,
        requested_scopes: impl IntoIterator<Item = ExecutionScope>,
    ) -> Result<Self, ExecutablePlanError> {
        Self::with_id(Uuid::new_v4(), task_id, goal, actions, requested_scopes)
    }

    pub fn with_id(
        plan_id: Uuid,
        task_id: TaskId,
        goal: impl Into<String>,
        actions: Vec<ExecutableAction>,
        requested_scopes: impl IntoIterator<Item = ExecutionScope>,
    ) -> Result<Self, ExecutablePlanError> {
        Self::create(
            Self::CURRENT_VERSION,
            plan_id,
            task_id,
            goal.into(),
            actions,
            requested_scopes.into_iter().collect(),
        )
    }

    pub fn create(
        schema_version: i64,
        plan_id: Uuid,
        task_id: TaskId,
        goal: String,
        actions: Vec<ExecutableAction>,
        requested_scopes: BTreeSet<ExecutionScope>,
    ) -> Result<Self, ExecutablePlanError> {
        if schema_version != Self::CURRENT_VERSION {
            return Err(invalid("unsupported plan schema"));
        }
        if text::trim(task_id.raw_value()).is_empty() || text::trim(&goal).is_empty() || actions.is_empty() {
            return Err(invalid("plan requires a task, goal, and actions"));
        }
        if !unique_text(actions.iter().map(|action| action.id.raw_value())) {
            return Err(invalid("action IDs must be unique"));
        }
        let required: BTreeSet<ExecutionScope> =
            actions.iter().flat_map(|action| action.operation.required_scopes()).collect();
        if required != requested_scopes {
            return Err(invalid("plan scopes must match its effects"));
        }
        Ok(Self { schema_version, plan_id, task_id, goal, actions, requested_scopes })
    }

    pub fn schema_version(&self) -> i64 {
        self.schema_version
    }

    pub fn plan_id(&self) -> Uuid {
        self.plan_id
    }

    pub fn task_id(&self) -> &TaskId {
        &self.task_id
    }

    pub fn goal(&self) -> &str {
        &self.goal
    }

    pub fn actions(&self) -> &[ExecutableAction] {
        &self.actions
    }

    pub fn requested_scopes(&self) -> &BTreeSet<ExecutionScope> {
        &self.requested_scopes
    }

    /// The first action whose ID equals `id` under Swift's canonical string equality.
    pub fn action(&self, id: &ActionId) -> Option<&ExecutableAction> {
        self.actions.iter().find(|action| same_text(action.id.raw_value(), id.raw_value()))
    }

    pub fn to_json(&self) -> Value {
        let mut scopes: Vec<ExecutionScope> = self.requested_scopes.iter().copied().collect();
        scopes.sort_by_key(|scope| scope.raw_value());
        json!({
            "schemaVersion": self.schema_version,
            "planID": perry_core::uuid_string(self.plan_id),
            "taskID": self.task_id.raw_value(),
            "goal": self.goal,
            "actions": self.actions.iter().map(ExecutableAction::to_json).collect::<Vec<_>>(),
            "requestedScopes": scopes.iter().map(|scope| scope.raw_value()).collect::<Vec<_>>(),
        })
    }

    /// `JSONEncoder` with `.sortedKeys` and `.withoutEscapingSlashes`: the bytes the approval digest hashes.
    pub fn canonical_data(&self) -> Vec<u8> {
        canonical_json(&self.to_json())
    }

    /// Lower-case hexadecimal SHA-256 of [`Self::canonical_data`].
    pub fn approval_digest(&self) -> String {
        Sha256::digest(self.canonical_data()).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    pub fn decode(data: &[u8]) -> DecodeResult<Self> {
        Self::from_json(&crate::strict_json::parse(data)?)
    }
}

/// Compact JSON with sorted keys and unescaped slashes.
pub fn canonical_json(value: &Value) -> Vec<u8> {
    let encoded = json::encode_value(value, json::Format { pretty: false, sorted_keys: true });
    String::from_utf8_lossy(&encoded).replace("\\/", "/").into_bytes()
}

impl FromJson for ExecutionPlan {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        let fields = Fields::new(value, &["schemaVersion", "planID", "taskID", "goal", "actions", "requestedScopes"])?;
        let schema_version = fields.decode::<i64>("schemaVersion")?;
        let plan_id = fields.decode::<Uuid>("planID")?;
        let task_id: TaskId = serde_value(fields.value("taskID")?)?;
        let goal = fields.decode::<String>("goal")?;
        let actions = fields.decode::<Vec<ExecutableAction>>("actions")?;
        let scopes = fields.decode::<Vec<ExecutionScope>>("requestedScopes")?;
        Ok(Self::create(schema_version, plan_id, task_id, goal, actions, scopes.into_iter().collect())?)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutableAction {
    pub id: ActionId,
    pub summary: String,
    pub timeout: f64,
    pub approval_requirement: ApprovalScope,
    pub idempotency: IdempotencyPolicy,
    pub operation: Operation,
    pub postcondition: Postcondition,
}

pub const DEFAULT_ACTION_TIMEOUT: f64 = 30.0;

impl ExecutableAction {
    /// An action with the default 30-second timeout and no repeat.
    pub fn new(
        id: impl Into<String>,
        summary: impl Into<String>,
        approval_requirement: ApprovalScope,
        operation: Operation,
        postcondition: Postcondition,
    ) -> Result<Self, ExecutablePlanError> {
        Self::create(
            ActionId::new(id),
            summary.into(),
            DEFAULT_ACTION_TIMEOUT,
            approval_requirement,
            IdempotencyPolicy::NonIdempotent,
            operation,
            postcondition,
        )
    }

    pub fn create(
        id: ActionId,
        summary: String,
        timeout: f64,
        approval_requirement: ApprovalScope,
        idempotency: IdempotencyPolicy,
        operation: Operation,
        postcondition: Postcondition,
    ) -> Result<Self, ExecutablePlanError> {
        if text::trim(&summary).is_empty() || !timeout.is_finite() || timeout <= 0.0 {
            return Err(invalid("action requires a summary and positive finite timeout"));
        }
        if let IdempotencyPolicy::Keyed(key) = &idempotency {
            require_text(key)?;
        }
        if !operation.required_scopes().is_empty() && approval_requirement == ApprovalScope::None {
            return Err(invalid("effectful action requires declared approval"));
        }
        if approval_requirement < operation.policy().minimum_approval {
            return Err(invalid("approval is below the operation's policy floor"));
        }
        operation.validate(&postcondition)?;
        Ok(Self { id, summary, timeout, approval_requirement, idempotency, operation, postcondition })
    }

    pub fn with_timeout(self, timeout: f64) -> Result<Self, ExecutablePlanError> {
        Self::create(
            self.id,
            self.summary,
            timeout,
            self.approval_requirement,
            self.idempotency,
            self.operation,
            self.postcondition,
        )
    }

    pub fn with_idempotency(self, idempotency: IdempotencyPolicy) -> Result<Self, ExecutablePlanError> {
        Self::create(
            self.id,
            self.summary,
            self.timeout,
            self.approval_requirement,
            idempotency,
            self.operation,
            self.postcondition,
        )
    }

    pub fn policy(&self) -> crate::action_policy_table::ActionPolicy {
        self.operation.policy()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id.raw_value(),
            "summary": self.summary,
            "timeout": self.timeout,
            "approvalRequirement": self.approval_requirement.raw_value(),
            "idempotency": serde_json::to_value(&self.idempotency).unwrap_or(Value::Null),
            "operation": self.operation.to_json(),
            "postcondition": self.postcondition.to_json(),
        })
    }

    pub fn decode(data: &[u8]) -> DecodeResult<Self> {
        Self::from_json(&crate::strict_json::parse(data)?)
    }
}

impl FromJson for ExecutableAction {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        let fields = Fields::new(
            value,
            &["id", "summary", "timeout", "approvalRequirement", "idempotency", "operation", "postcondition"],
        )?;
        let id: ActionId = serde_value(fields.value("id")?)?;
        let summary = fields.decode::<String>("summary")?;
        let timeout = fields.decode::<f64>("timeout")?;
        let approval: ApprovalScope = serde_value(fields.value("approvalRequirement")?)?;
        let idempotency: IdempotencyPolicy = serde_value(fields.value("idempotency")?)?;
        let operation = Operation::decode_strict(fields.value("operation")?)?;
        let postcondition = Postcondition::decode_strict(fields.value("postcondition")?)?;
        Ok(Self::create(id, summary, timeout, approval, idempotency, operation, postcondition)?)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Operation {
    Computer {
        window: WindowIdentity,
        command: ComputerCommand,
    },
    Integration {
        account_id: String,
        command: IntegrationCommand,
    },
    Shell {
        workspace: FileUrl,
        executable: ExecutableIdentity,
        confinement: SandboxConfinement,
        command: SandboxedCommand,
    },
    Transform {
        workspace: FileUrl,
        command: FileTransform,
    },
    AskUser {
        prompt: String,
        choices: Vec<String>,
    },
}

impl Operation {
    pub fn required_scopes(&self) -> BTreeSet<ExecutionScope> {
        match self {
            Self::Computer { .. } => [ExecutionScope::ComputerControl].into(),
            Self::Integration { .. } => [ExecutionScope::IntegrationWrite].into(),
            Self::Shell { confinement: SandboxConfinement::WorkspaceReadWrite, .. } => {
                [ExecutionScope::SandboxedExecution, ExecutionScope::WorkspaceWrite].into()
            }
            Self::Shell { .. } => [ExecutionScope::SandboxedExecution].into(),
            Self::Transform { .. } => [ExecutionScope::WorkspaceWrite].into(),
            Self::AskUser { .. } => BTreeSet::new(),
        }
    }

    fn validate(&self, postcondition: &Postcondition) -> Validation {
        match self {
            Self::Computer { window, command } => {
                window.validate()?;
                command.validate()?;
                match postcondition {
                    Postcondition::ElementValue(_) => Ok(()),
                    Postcondition::VisualChange { baseline_sha256 } => require_digest(baseline_sha256),
                    _ => Err(invalid("computer action requires observable window evidence")),
                }
            }
            Self::Integration { account_id, command } => {
                require_text(account_id)?;
                command.validate()?;
                let Postcondition::IntegrationResource { identifier, expected_text } = postcondition else {
                    return Err(invalid("integration action requires resource read-back"));
                };
                require_text(identifier)?;
                require_text(expected_text)
            }
            Self::Shell { workspace, executable, command, .. } => {
                require_workspace(workspace)?;
                executable.validate()?;
                match command {
                    SandboxedCommand::RegisteredCommand { arguments } => {
                        if arguments.iter().any(|argument| argument.contains('\0')) {
                            return Err(invalid("command argument contains NUL"));
                        }
                    }
                    SandboxedCommand::CodingTask { runtime_id, prompt } => {
                        require_text(runtime_id)?;
                        require_text(prompt)?;
                    }
                }
                let Postcondition::WorkspaceFileContents { path, .. } = postcondition else {
                    return Err(invalid("shell action requires a declared workspace result"));
                };
                require_relative_path(path)
            }
            Self::Transform { workspace, command } => {
                require_workspace(workspace)?;
                command.validate(postcondition)
            }
            Self::AskUser { prompt, choices } => {
                require_text(prompt)?;
                choices.iter().try_for_each(|choice| require_text(choice))?;
                if !unique_text(choices.iter().map(String::as_str)) || *postcondition != Postcondition::Answered {
                    return Err(invalid("question requires unique choices and an answer"));
                }
                Ok(())
            }
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::Computer { window, command } => {
                json!({"computer": {"window": window.to_json(), "command": command.to_json()}})
            }
            Self::Integration { account_id, command } => {
                json!({"integration": {"accountID": account_id, "command": command.to_json()}})
            }
            Self::Shell { workspace, executable, confinement, command } => json!({"shell": {
                "workspace": workspace.absolute_string(),
                "executable": executable.to_json(),
                "confinement": confinement.raw_value(),
                "command": command.to_json(),
            }}),
            Self::Transform { workspace, command } => {
                json!({"transform": {"workspace": workspace.absolute_string(), "command": command.to_json()}})
            }
            Self::AskUser { prompt, choices } => json!({"askUser": {"prompt": prompt, "choices": choices}}),
        }
    }

    pub fn decode_strict(value: &Value) -> DecodeResult<Self> {
        let (name, fields) = enum_payload(
            value,
            &[
                ("computer", &["window", "command"]),
                ("integration", &["accountID", "command"]),
                ("shell", &["workspace", "executable", "confinement", "command"]),
                ("transform", &["workspace", "command"]),
                ("askUser", &["prompt", "choices"]),
            ],
        )?;
        Ok(match name {
            "computer" => Self::Computer {
                window: WindowIdentity::decode_strict(fields.value("window")?)?,
                command: ComputerCommand::decode_strict(fields.value("command")?)?,
            },
            "integration" => Self::Integration {
                account_id: fields.decode("accountID")?,
                command: IntegrationCommand::decode_strict(fields.value("command")?)?,
            },
            "shell" => Self::Shell {
                workspace: fields.decode("workspace")?,
                executable: ExecutableIdentity::decode_strict(fields.value("executable")?)?,
                confinement: SandboxConfinement::from_json(fields.value("confinement")?)?,
                command: SandboxedCommand::decode_strict(fields.value("command")?)?,
            },
            "transform" => Self::Transform {
                workspace: fields.decode("workspace")?,
                command: FileTransform::decode_strict(fields.value("command")?)?,
            },
            _ => Self::AskUser { prompt: fields.decode("prompt")?, choices: fields.decode("choices")? },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowIdentity {
    pub bundle_id: String,
    pub process_id: i32,
    pub window_id: u32,
    pub connection_generation: u64,
}

impl WindowIdentity {
    pub fn new(bundle_id: impl Into<String>, process_id: i32, window_id: u32, connection_generation: u64) -> Self {
        Self { bundle_id: bundle_id.into(), process_id, window_id, connection_generation }
    }

    fn validate(&self) -> Validation {
        require_text(&self.bundle_id)?;
        if self.process_id <= 0 || self.window_id == 0 {
            return Err(invalid("window requires exact live identity"));
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "bundleID": self.bundle_id,
            "processID": self.process_id,
            "windowID": self.window_id,
            "connectionGeneration": self.connection_generation,
        })
    }

    pub fn decode_strict(value: &Value) -> DecodeResult<Self> {
        let fields = Fields::new(value, &["bundleID", "processID", "windowID", "connectionGeneration"])?;
        Ok(Self {
            bundle_id: fields.decode("bundleID")?,
            process_id: fields.decode("processID")?,
            window_id: fields.decode("windowID")?,
            connection_generation: fields.decode("connectionGeneration")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Selector {
    AccessibilityId(String),
    WindowPixels { x: f64, y: f64 },
}

impl Selector {
    fn validate(&self) -> Validation {
        match self {
            Self::AccessibilityId(identifier) => require_text(identifier),
            Self::WindowPixels { x, y } => {
                if !x.is_finite() || !y.is_finite() || *x < 0.0 || *y < 0.0 {
                    return Err(invalid("window coordinates must be finite and nonnegative"));
                }
                Ok(())
            }
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::AccessibilityId(identifier) => json!({"accessibilityID": {"_0": identifier}}),
            Self::WindowPixels { x, y } => json!({"windowPixels": {"x": x, "y": y}}),
        }
    }

    pub fn decode_strict(value: &Value) -> DecodeResult<Self> {
        let (name, fields) = enum_payload(value, &[("accessibilityID", &["_0"]), ("windowPixels", &["x", "y"])])?;
        Ok(match name {
            "accessibilityID" => Self::AccessibilityId(fields.decode("_0")?),
            _ => Self::WindowPixels { x: fields.decode("x")?, y: fields.decode("y")? },
        })
    }
}

macro_rules! raw_enum {
    ($name:ident { $($case:ident => $raw:literal),* $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($case),* }

        impl $name {
            pub const ALL: &'static [$name] = &[$(Self::$case),*];

            pub fn raw_value(self) -> &'static str {
                match self { $(Self::$case => $raw),* }
            }

            pub fn from_raw(raw: &str) -> Option<Self> {
                match raw { $($raw => Some(Self::$case),)* _ => None }
            }
        }

        impl FromJson for $name {
            fn from_json(value: &Value) -> DecodeResult<Self> {
                let raw = String::from_json(value)?;
                Self::from_raw(&raw).ok_or_else(|| {
                    RuntimeError::Decoding(crate::errors::DecodingError::Corrupt(format!(
                        "Cannot initialize {} from invalid String value {raw}",
                        stringify!($name)
                    )))
                })
            }
        }
    };
}

raw_enum!(Direction { Up => "up", Down => "down", Left => "left", Right => "right" });
raw_enum!(ScrollUnit { Line => "line", Page => "page" });
raw_enum!(KeyModifier {
    Command => "command",
    Shift => "shift",
    Option => "option",
    Control => "control",
    Function => "function",
});
raw_enum!(SandboxConfinement { WorkspaceReadOnly => "workspaceReadOnly", WorkspaceReadWrite => "workspaceReadWrite" });

#[derive(Debug, Clone, PartialEq)]
pub enum ComputerCommand {
    Click(Selector),
    RightClick(Selector),
    DoubleClick(Selector),
    TypeText { text: String, target: Selector },
    Scroll { direction: Direction, amount: i64, unit: ScrollUnit, target: Option<Selector> },
    PressKey { key: String, modifiers: Vec<KeyModifier>, target: Option<Selector> },
    Hotkey { key: String, modifiers: Vec<KeyModifier>, target: Option<Selector> },
    Drag { from: Selector, to: Selector, duration_milliseconds: i64, steps: i64 },
}

const NAMED_KEYS: [&str; 13] =
    ["return", "tab", "escape", "up", "down", "left", "right", "space", "delete", "home", "end", "pageup", "pagedown"];

fn validate_key(key: &str, modifiers: &[KeyModifier]) -> Validation {
    let normalized = key.to_lowercase();
    let first = normalized.chars().next();
    let character =
        text::character_count(&normalized) == 1 && first.is_some_and(|c| c.is_alphabetic() || c.is_numeric());
    let function_key = normalized.starts_with('f')
        && crate::swift_text::parse_swift_int(&normalized[1..]).is_some_and(|number| (1..=12).contains(&number));
    let unique =
        modifiers.iter().map(|modifier| modifier.raw_value()).collect::<BTreeSet<_>>().len() == modifiers.len();
    if !(NAMED_KEYS.contains(&normalized.as_str()) || character || function_key) || !unique {
        return Err(invalid("unsupported key or duplicate modifier"));
    }
    Ok(())
}

fn modifiers_json(modifiers: &[KeyModifier]) -> Value {
    Value::Array(modifiers.iter().map(|modifier| Value::from(modifier.raw_value())).collect())
}

fn insert_target(map: &mut Map<String, Value>, target: &Option<Selector>) {
    if let Some(target) = target {
        map.insert("target".into(), target.to_json());
    }
}

impl ComputerCommand {
    fn validate(&self) -> Validation {
        match self {
            Self::Click(target) | Self::RightClick(target) | Self::DoubleClick(target) => target.validate(),
            Self::TypeText { text, target } => {
                if text.is_empty() {
                    return Err(invalid("typed text is empty"));
                }
                target.validate()
            }
            Self::Scroll { amount, target, .. } => {
                if !(1..=50).contains(amount) {
                    return Err(invalid("scroll amount is invalid"));
                }
                target.as_ref().map_or(Ok(()), Selector::validate)
            }
            Self::PressKey { key, modifiers, target } => {
                validate_key(key, modifiers)?;
                target.as_ref().map_or(Ok(()), Selector::validate)
            }
            Self::Hotkey { key, modifiers, target } => {
                if modifiers.is_empty() {
                    return Err(invalid("hotkey requires modifiers"));
                }
                validate_key(key, modifiers)?;
                target.as_ref().map_or(Ok(()), Selector::validate)
            }
            Self::Drag { from, to, duration_milliseconds, steps } => {
                if !(0..=10_000).contains(duration_milliseconds) || !(1..=200).contains(steps) {
                    return Err(invalid("drag duration or steps are invalid"));
                }
                from.validate()?;
                to.validate()
            }
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::Click(target) => json!({"click": {"_0": target.to_json()}}),
            Self::RightClick(target) => json!({"rightClick": {"_0": target.to_json()}}),
            Self::DoubleClick(target) => json!({"doubleClick": {"_0": target.to_json()}}),
            Self::TypeText { text, target } => json!({"typeText": {"_0": text, "target": target.to_json()}}),
            Self::Scroll { direction, amount, unit, target } => {
                let mut map = Map::new();
                map.insert("direction".into(), direction.raw_value().into());
                map.insert("amount".into(), (*amount).into());
                map.insert("unit".into(), unit.raw_value().into());
                insert_target(&mut map, target);
                json!({"scroll": map})
            }
            Self::PressKey { key, modifiers, target } => {
                let mut map = Map::new();
                map.insert("_0".into(), key.as_str().into());
                map.insert("modifiers".into(), modifiers_json(modifiers));
                insert_target(&mut map, target);
                json!({"pressKey": map})
            }
            Self::Hotkey { key, modifiers, target } => {
                let mut map = Map::new();
                map.insert("key".into(), key.as_str().into());
                map.insert("modifiers".into(), modifiers_json(modifiers));
                insert_target(&mut map, target);
                json!({"hotkey": map})
            }
            Self::Drag { from, to, duration_milliseconds, steps } => json!({"drag": {
                "from": from.to_json(),
                "to": to.to_json(),
                "durationMilliseconds": duration_milliseconds,
                "steps": steps,
            }}),
        }
    }

    pub fn decode_strict(value: &Value) -> DecodeResult<Self> {
        let (name, fields) = enum_payload(
            value,
            &[
                ("click", &["_0"]),
                ("rightClick", &["_0"]),
                ("doubleClick", &["_0"]),
                ("typeText", &["_0", "target"]),
                ("scroll", &["direction", "amount", "unit", "target"]),
                ("pressKey", &["_0", "modifiers", "target"]),
                ("hotkey", &["key", "modifiers", "target"]),
                ("drag", &["from", "to", "durationMilliseconds", "steps"]),
            ],
        )?;
        let optional_target = |fields: &Fields| -> DecodeResult<Option<Selector>> {
            match fields.optional::<Value>("target")? {
                Some(target) => Selector::decode_strict(&target).map(Some),
                None => Ok(None),
            }
        };
        Ok(match name {
            "click" => Self::Click(Selector::decode_strict(fields.value("_0")?)?),
            "rightClick" => Self::RightClick(Selector::decode_strict(fields.value("_0")?)?),
            "doubleClick" => Self::DoubleClick(Selector::decode_strict(fields.value("_0")?)?),
            "typeText" => {
                Self::TypeText { text: fields.decode("_0")?, target: Selector::decode_strict(fields.value("target")?)? }
            }
            "scroll" => Self::Scroll {
                direction: fields.decode("direction")?,
                amount: fields.decode("amount")?,
                unit: fields.decode("unit")?,
                target: optional_target(&fields)?,
            },
            "pressKey" => Self::PressKey {
                key: fields.decode("_0")?,
                modifiers: fields.decode("modifiers")?,
                target: optional_target(&fields)?,
            },
            "hotkey" => Self::Hotkey {
                key: fields.decode("key")?,
                modifiers: fields.decode("modifiers")?,
                target: optional_target(&fields)?,
            },
            _ => Self::Drag {
                from: Selector::decode_strict(fields.value("from")?)?,
                to: Selector::decode_strict(fields.value("to")?)?,
                duration_milliseconds: fields.decode("durationMilliseconds")?,
                steps: fields.decode("steps")?,
            },
        })
    }
}

impl FromJson for Value {
    fn from_json(value: &Value) -> DecodeResult<Self> {
        Ok(value.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntegrationCommand {
    SlackSendMessage { channel_id: String, text: String },
    NotionCreatePage { parent_id: String, title: String },
    NotionUpdatePage { page_id: String, title: String },
    NotionAppendBlock { block_id: String, text: String },
    LinearUpdateIssue { issue_id: String, title: String },
}

const INTEGRATION_CASES: [(&str, &str, &str); 5] = [
    ("slackSendMessage", "channelID", "text"),
    ("notionCreatePage", "parentID", "title"),
    ("notionUpdatePage", "pageID", "title"),
    ("notionAppendBlock", "blockID", "text"),
    ("linearUpdateIssue", "issueID", "title"),
];

impl IntegrationCommand {
    fn parts(&self) -> (usize, &str, &str) {
        match self {
            Self::SlackSendMessage { channel_id, text } => (0, channel_id, text),
            Self::NotionCreatePage { parent_id, title } => (1, parent_id, title),
            Self::NotionUpdatePage { page_id, title } => (2, page_id, title),
            Self::NotionAppendBlock { block_id, text } => (3, block_id, text),
            Self::LinearUpdateIssue { issue_id, title } => (4, issue_id, title),
        }
    }

    fn validate(&self) -> Validation {
        let (_, identifier, text) = self.parts();
        require_text(identifier)?;
        require_text(text)
    }

    pub fn to_json(&self) -> Value {
        let (index, identifier, text) = self.parts();
        let (name, id_key, text_key) = INTEGRATION_CASES[index];
        let mut payload = Map::new();
        payload.insert(id_key.into(), identifier.into());
        payload.insert(text_key.into(), text.into());
        let mut root = Map::new();
        root.insert(name.into(), Value::Object(payload));
        Value::Object(root)
    }

    pub fn decode_strict(value: &Value) -> DecodeResult<Self> {
        let cases: Vec<(&str, &[&str])> = vec![
            ("slackSendMessage", &["channelID", "text"]),
            ("notionCreatePage", &["parentID", "title"]),
            ("notionUpdatePage", &["pageID", "title"]),
            ("notionAppendBlock", &["blockID", "text"]),
            ("linearUpdateIssue", &["issueID", "title"]),
        ];
        let (name, fields) = enum_payload(value, &cases)?;
        let (_, id_key, text_key) = INTEGRATION_CASES.iter().find(|(case, _, _)| *case == name).copied().unwrap();
        let identifier: String = fields.decode(id_key)?;
        let text: String = fields.decode(text_key)?;
        Ok(match name {
            "slackSendMessage" => Self::SlackSendMessage { channel_id: identifier, text },
            "notionCreatePage" => Self::NotionCreatePage { parent_id: identifier, title: text },
            "notionUpdatePage" => Self::NotionUpdatePage { page_id: identifier, title: text },
            "notionAppendBlock" => Self::NotionAppendBlock { block_id: identifier, text },
            _ => Self::LinearUpdateIssue { issue_id: identifier, title: text },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutableIdentity {
    pub path: FileUrl,
    pub version: String,
    pub sha256: String,
}

impl ExecutableIdentity {
    pub fn new(path: FileUrl, version: impl Into<String>, sha256: impl Into<String>) -> Self {
        Self { path, version: version.into(), sha256: sha256.into() }
    }

    fn validate(&self) -> Validation {
        require_workspace(&self.path)?;
        require_text(&self.version)?;
        require_digest(&self.sha256)
    }

    pub fn to_json(&self) -> Value {
        json!({"path": self.path.absolute_string(), "version": self.version, "sha256": self.sha256})
    }

    pub fn decode_strict(value: &Value) -> DecodeResult<Self> {
        let fields = Fields::new(value, &["path", "version", "sha256"])?;
        Ok(Self { path: fields.decode("path")?, version: fields.decode("version")?, sha256: fields.decode("sha256")? })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxedCommand {
    RegisteredCommand { arguments: Vec<String> },
    CodingTask { runtime_id: String, prompt: String },
}

impl SandboxedCommand {
    pub fn to_json(&self) -> Value {
        match self {
            Self::RegisteredCommand { arguments } => json!({"registeredCommand": {"arguments": arguments}}),
            Self::CodingTask { runtime_id, prompt } => {
                json!({"codingTask": {"runtimeID": runtime_id, "prompt": prompt}})
            }
        }
    }

    pub fn decode_strict(value: &Value) -> DecodeResult<Self> {
        let (name, fields) =
            enum_payload(value, &[("registeredCommand", &["arguments"]), ("codingTask", &["runtimeID", "prompt"])])?;
        Ok(match name {
            "registeredCommand" => Self::RegisteredCommand { arguments: fields.decode("arguments")? },
            _ => Self::CodingTask { runtime_id: fields.decode("runtimeID")?, prompt: fields.decode("prompt")? },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileTransform {
    CreateUtf8File { path: String, contents: String },
    CreateDirectory { path: String },
    Rename { path: String, destination: String },
    MoveToTrash { path: String },
    RestoreFromTrash { entry_name: String, destination: String },
}

/// The Trash entry name rule shared by plan validation, the runtime and the verifier.
pub fn is_safe_trash_entry_name(entry_name: &str) -> bool {
    !entry_name.is_empty()
        && entry_name != "."
        && entry_name != ".."
        && !entry_name.starts_with('/')
        && !entry_name.contains('/')
        && !entry_name.contains('\\')
        && !entry_name.contains('\0')
}

impl FileTransform {
    fn validate(&self, postcondition: &Postcondition) -> Validation {
        match (self, postcondition) {
            (Self::CreateUtf8File { path, contents }, Postcondition::FileContents(expected)) => {
                require_relative_path(path)?;
                if contents.as_bytes() != expected.as_bytes() {
                    return Err(invalid("file postcondition differs from requested bytes"));
                }
                Ok(())
            }
            (Self::CreateDirectory { path }, Postcondition::DirectoryExists) => require_relative_path(path),
            (Self::Rename { path, destination }, Postcondition::RenamedItem { device, inode }) => {
                require_relative_path(path)?;
                require_relative_path(destination)?;
                if same_text(path, destination) || *device == 0 || *inode == 0 {
                    return Err(invalid("rename requires distinct paths and source identity"));
                }
                Ok(())
            }
            (Self::MoveToTrash { path }, Postcondition::TrashedItem { device, inode }) => {
                require_relative_path(path)?;
                if *device == 0 || *inode == 0 {
                    return Err(invalid("trash requires source identity"));
                }
                Ok(())
            }
            (Self::RestoreFromTrash { entry_name, destination }, Postcondition::RenamedItem { device, inode }) => {
                if !is_safe_trash_entry_name(entry_name) {
                    return Err(invalid("restore requires a safe Trash entry name"));
                }
                require_relative_path(destination)?;
                if *device == 0 || *inode == 0 {
                    return Err(invalid("restore requires entry identity"));
                }
                Ok(())
            }
            _ => Err(invalid("file operation and postcondition do not match")),
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::CreateUtf8File { path, contents } => json!({"createUTF8File": {"path": path, "contents": contents}}),
            Self::CreateDirectory { path } => json!({"createDirectory": {"path": path}}),
            Self::Rename { path, destination } => json!({"rename": {"path": path, "destination": destination}}),
            Self::MoveToTrash { path } => json!({"moveToTrash": {"path": path}}),
            Self::RestoreFromTrash { entry_name, destination } => {
                json!({"restoreFromTrash": {"entryName": entry_name, "destination": destination}})
            }
        }
    }

    pub fn decode_strict(value: &Value) -> DecodeResult<Self> {
        let (name, fields) = enum_payload(
            value,
            &[
                ("createUTF8File", &["path", "contents"]),
                ("createDirectory", &["path"]),
                ("rename", &["path", "destination"]),
                ("moveToTrash", &["path"]),
                ("restoreFromTrash", &["entryName", "destination"]),
            ],
        )?;
        Ok(match name {
            "createUTF8File" => {
                Self::CreateUtf8File { path: fields.decode("path")?, contents: fields.decode("contents")? }
            }
            "createDirectory" => Self::CreateDirectory { path: fields.decode("path")? },
            "rename" => Self::Rename { path: fields.decode("path")?, destination: fields.decode("destination")? },
            "moveToTrash" => Self::MoveToTrash { path: fields.decode("path")? },
            _ => Self::RestoreFromTrash {
                entry_name: fields.decode("entryName")?,
                destination: fields.decode("destination")?,
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Postcondition {
    FileContents(String),
    DirectoryExists,
    RenamedItem { device: u64, inode: u64 },
    TrashedItem { device: u64, inode: u64 },
    ElementValue(String),
    VisualChange { baseline_sha256: String },
    IntegrationResource { identifier: String, expected_text: String },
    WorkspaceFileContents { path: String, contents: String },
    Answered,
}

impl Postcondition {
    pub fn to_json(&self) -> Value {
        match self {
            Self::FileContents(contents) => json!({"fileContents": {"_0": contents}}),
            Self::DirectoryExists => json!({"directoryExists": {}}),
            Self::RenamedItem { device, inode } => json!({"renamedItem": {"device": device, "inode": inode}}),
            Self::TrashedItem { device, inode } => json!({"trashedItem": {"device": device, "inode": inode}}),
            Self::ElementValue(value) => json!({"elementValue": {"_0": value}}),
            Self::VisualChange { baseline_sha256 } => json!({"visualChange": {"baselineSHA256": baseline_sha256}}),
            Self::IntegrationResource { identifier, expected_text } => {
                json!({"integrationResource": {"identifier": identifier, "expectedText": expected_text}})
            }
            Self::WorkspaceFileContents { path, contents } => {
                json!({"workspaceFileContents": {"path": path, "contents": contents}})
            }
            Self::Answered => json!({"answered": {}}),
        }
    }

    pub fn decode_strict(value: &Value) -> DecodeResult<Self> {
        let (name, fields) = enum_payload(
            value,
            &[
                ("fileContents", &["_0"]),
                ("directoryExists", &[]),
                ("renamedItem", &["device", "inode"]),
                ("trashedItem", &["device", "inode"]),
                ("elementValue", &["_0"]),
                ("visualChange", &["baselineSHA256"]),
                ("integrationResource", &["identifier", "expectedText"]),
                ("workspaceFileContents", &["path", "contents"]),
                ("answered", &[]),
            ],
        )?;
        Ok(match name {
            "fileContents" => Self::FileContents(fields.decode("_0")?),
            "directoryExists" => Self::DirectoryExists,
            "renamedItem" => Self::RenamedItem { device: fields.decode("device")?, inode: fields.decode("inode")? },
            "trashedItem" => Self::TrashedItem { device: fields.decode("device")?, inode: fields.decode("inode")? },
            "elementValue" => Self::ElementValue(fields.decode("_0")?),
            "visualChange" => Self::VisualChange { baseline_sha256: fields.decode("baselineSHA256")? },
            "integrationResource" => Self::IntegrationResource {
                identifier: fields.decode("identifier")?,
                expected_text: fields.decode("expectedText")?,
            },
            "workspaceFileContents" => {
                Self::WorkspaceFileContents { path: fields.decode("path")?, contents: fields.decode("contents")? }
            }
            _ => Self::Answered,
        })
    }
}

fn require_text(value: &str) -> Validation {
    if text::trim(value).is_empty() || value.contains('\0') {
        return Err(invalid("required text is empty or contains NUL"));
    }
    Ok(())
}

/// `ExecutableAction.requireRelativePath`. Swift splits on `/` by grapheme cluster, so
/// `../\u{301}x` is one component there; this splits on the `/` scalar, as the OS does.
pub fn require_relative_path(path: &str) -> Validation {
    require_text(path)?;
    if path.starts_with('/')
        || path.split('/').any(|component| component.is_empty() || component == "." || component == "..")
    {
        return Err(invalid("workspace path must be relative without traversal"));
    }
    Ok(())
}

fn require_workspace(url: &FileUrl) -> Validation {
    let path = url.path();
    let host_ok = url.host().is_none_or(|host| host.is_empty() || host == "localhost");
    if !url.is_file_url() || !path.starts_with('/') || !host_ok || path.contains('\0') {
        return Err(invalid("workspace or executable URL must be an absolute local file URL"));
    }
    Ok(())
}

fn require_digest(value: &str) -> Validation {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
        return Err(invalid("expected a lowercase SHA-256 digest"));
    }
    Ok(())
}
