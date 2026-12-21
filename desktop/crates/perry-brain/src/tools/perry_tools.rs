use std::sync::Arc;

use async_trait::async_trait;
use futures::future::BoxFuture;
use perry_core::{Date, TrustTier};

use crate::error::BrainError;
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{ToolCall, ToolSpec};
use crate::perrys::perry_store::{Perry, PerryStore, RoutineSchedule, ScheduleKind};
use crate::talk::tool_surface::ToolSurface;
use crate::tools::file_tools::WorkspaceFileError;
use crate::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};

pub type OpenSettings = Arc<dyn Fn(Option<String>) -> BoxFuture<'static, ()> + Send + Sync>;

fn fail<T>(message: impl Into<String>) -> Result<T, BrainError> {
    Err(BrainError::Workspace(WorkspaceFileError::new(message)))
}

fn type_of(kind: &str) -> JsonValue {
    JsonValue::object([("type", JsonValue::string(kind))])
}

fn strings(values: &[&str]) -> JsonValue {
    JsonValue::Array(values.iter().map(|value| JsonValue::string(*value)).collect())
}

fn json(call: &ToolCall, object: Vec<(&str, JsonValue)>) -> ToolResult {
    ToolResult::text(call.id.clone(), JsonValue::object(object).to_json_string(), false)
}

fn find(store: &PerryStore, id_or_name: &str) -> Result<Perry, BrainError> {
    let all = store.list();
    if let Some(found) =
        all.iter().find(|perry| perry_core::uuid_string(perry.id) == id_or_name || perry.name == id_or_name)
    {
        return Ok(found.clone());
    }
    let names = all.iter().map(|perry| perry.name.as_str()).collect::<Vec<_>>().join(", ");
    fail(format!("unknown Perry \"{id_or_name}\" (have: {names})"))
}

/// `Int(Double)`: Swift traps outside `Int`'s range; this treats that as no value.
fn whole(value: f64) -> Option<i64> {
    (value.is_finite() && value > i64::MIN as f64 && value < i64::MAX as f64).then_some(value as i64)
}

enum PerryTool {
    List(PerryStore),
    Create(PerryStore),
    Schedule(PerryStore),
    SettingsOpen(Option<OpenSettings>),
}

struct PerryToolExecutor {
    tool: PerryTool,
    spec: ToolSpec,
}

/// `PerryToolExecutors.make`: `perry.list`, `perry.createPerry`, `perry.schedule` and `perry.settings.open`.
pub fn perry_tool_executors(store: PerryStore, open_settings: Option<OpenSettings>) -> Vec<Arc<dyn ToolExecutor>> {
    let agent = [ToolSurface::Agent];
    let specs = [
        (
            PerryTool::List(store.clone()),
            ToolSpec::new(
                "perry.list",
                "List the user's named Perrys (persistent agents).",
                JsonValue::object([("type", JsonValue::string("object")), ("properties", JsonValue::empty_object())]),
            )
            .surfaces(&agent)
            .read_only(true),
        ),
        (
            PerryTool::Create(store.clone()),
            ToolSpec::new(
                "perry.createPerry",
                "Create a named persistent Perry with a job. Use perry.schedule to add a routine.",
                JsonValue::object([
                    ("type", JsonValue::string("object")),
                    (
                        "properties",
                        JsonValue::object([
                            ("job", type_of("string")),
                            ("name", type_of("string")),
                            ("folderPath", type_of("string")),
                        ]),
                    ),
                    ("required", strings(&["job"])),
                ]),
            )
            .tier(TrustTier::Yellow)
            .surfaces(&agent),
        ),
        (
            PerryTool::Schedule(store),
            ToolSpec::new(
                "perry.schedule",
                "Set or clear a Perry's routine schedule.",
                JsonValue::object([
                    ("type", JsonValue::string("object")),
                    (
                        "properties",
                        JsonValue::object([
                            ("perry", type_of("string")),
                            (
                                "kind",
                                JsonValue::object([
                                    ("type", JsonValue::string("string")),
                                    ("enum", strings(&["daily", "interval", "once", "off"])),
                                ]),
                            ),
                            ("hour", type_of("integer")),
                            ("minute", type_of("integer")),
                            ("seconds", type_of("number")),
                            ("at", type_of("string")),
                        ]),
                    ),
                    ("required", strings(&["perry", "kind"])),
                ]),
            )
            .tier(TrustTier::Yellow)
            .surfaces(&agent),
        ),
        (
            PerryTool::SettingsOpen(open_settings),
            ToolSpec::new(
                "perry.settings.open",
                "Open Perry's Settings page in Home.",
                JsonValue::object([
                    ("type", JsonValue::string("object")),
                    (
                        "properties",
                        JsonValue::object([(
                            "page",
                            JsonValue::object([
                                ("type", JsonValue::string("string")),
                                (
                                    "enum",
                                    strings(&["brain", "voice", "shortcuts", "apps", "memory", "perrys", "about"]),
                                ),
                            ]),
                        )]),
                    ),
                ]),
            )
            .surfaces(&agent),
        ),
    ];
    specs.into_iter().map(|(tool, spec)| Arc::new(PerryToolExecutor { tool, spec }) as Arc<dyn ToolExecutor>).collect()
}

#[async_trait]
impl ToolExecutor for PerryToolExecutor {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        let arguments = &call.arguments;
        match &self.tool {
            PerryTool::List(store) => {
                let perrys = store.list();
                Ok(json(
                    &call,
                    vec![(
                        "perrys",
                        JsonValue::Array(
                            perrys
                                .iter()
                                .map(|perry| {
                                    JsonValue::object([
                                        ("id", JsonValue::string(perry_core::uuid_string(perry.id))),
                                        ("name", JsonValue::string(&perry.name)),
                                        ("job", JsonValue::string(&perry.job)),
                                        ("hasSchedule", JsonValue::Bool(perry.schedule.is_some())),
                                    ])
                                })
                                .collect(),
                        ),
                    )],
                ))
            }
            PerryTool::Create(store) => {
                let job = match arguments.at("job").str() {
                    Some(job) if !job.is_empty() => job,
                    _ => return fail("missing job"),
                };
                let perry = store.create(
                    job,
                    arguments.at("name").str(),
                    arguments.at("folderPath").str().map(str::to_owned),
                    None,
                )?;
                Ok(json(
                    &call,
                    vec![
                        ("id", JsonValue::string(perry_core::uuid_string(perry.id))),
                        ("name", JsonValue::string(&perry.name)),
                        ("threadID", JsonValue::string(&perry.thread_id)),
                    ],
                ))
            }
            PerryTool::Schedule(store) => {
                let (Some(id_or_name), Some(kind)) = (arguments.at("perry").str(), arguments.at("kind").str()) else {
                    return fail("missing perry or kind");
                };
                let mut perry = find(store, id_or_name)?;
                match kind {
                    "daily" => {
                        let Some(hour) =
                            arguments.at("hour").num().and_then(whole).filter(|hour| (0..=23).contains(hour))
                        else {
                            return fail("daily schedule needs hour 0-23");
                        };
                        let minute = match arguments.at("minute").num() {
                            Some(minute) => whole(minute),
                            None => Some(0),
                        };
                        let Some(minute) = minute.filter(|minute| (0..=59).contains(minute)) else {
                            return fail("daily schedule needs minute 0-59");
                        };
                        perry.schedule = Some(RoutineSchedule::new(ScheduleKind::Daily { hour, minute }));
                    }
                    "interval" => {
                        let Some(seconds) = arguments.at("seconds").num().filter(|seconds| *seconds > 0.0) else {
                            return fail("interval schedule needs positive seconds");
                        };
                        perry.schedule = Some(RoutineSchedule::new(ScheduleKind::Interval(seconds)));
                    }
                    "once" => {
                        let Some(at) = arguments.at("at").str().and_then(Date::parse_iso8601) else {
                            return fail("once schedule needs ISO-8601 \"at\"");
                        };
                        perry.schedule = Some(RoutineSchedule::new(ScheduleKind::Once(at)));
                    }
                    "off" => perry.schedule = None,
                    _ => return fail(format!("unknown kind: {kind}")),
                }
                store.update(&perry)?;
                Ok(json(
                    &call,
                    vec![
                        ("id", JsonValue::string(perry_core::uuid_string(perry.id))),
                        ("kind", JsonValue::string(kind)),
                    ],
                ))
            }
            PerryTool::SettingsOpen(open_settings) => {
                let Some(open_settings) = open_settings else {
                    return fail("settings are not available");
                };
                open_settings(arguments.at("page").str().map(str::to_owned)).await;
                Ok(ToolResult::text(call.id, "{\"opened\":true}", false))
            }
        }
    }
}
