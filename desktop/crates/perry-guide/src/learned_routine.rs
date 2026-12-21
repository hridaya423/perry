//! `LearnedRoutine.swift`: recorded routines, their Markdown documents, store, inference and synthesis.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use perry_core::Date;
use perry_runtimes::BoxFuture;
use serde_json::{Map, Value};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

use crate::codable::{Decode, DecodeError, DecodeResult, Encoded, Keyed, enum_case, enum_value, pretty_sorted};
use crate::text::{count, prefix_characters};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutineError {
    UnsupportedVersion,
    InvalidName,
    InvalidBundleId,
    InvalidStepCount,
    InvalidRevision,
    TooManyParameters,
    EmptyDemonstration,
    StorageUnavailable,
    RoutineTooLarge,
    InvalidDocument,
    UnknownKeys,
    /// A `JSONDecoder` failure.
    Decoding(DecodeError),
    /// A `JSONSerialization` parse failure.
    MalformedJson(String),
    /// A file read or write failure.
    Io(String),
    /// The model call failed.
    Provider(String),
}

impl fmt::Display for RoutineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decoding(error) => error.fmt(f),
            Self::MalformedJson(reason) | Self::Io(reason) | Self::Provider(reason) => f.write_str(reason),
            other => fmt::Debug::fmt(other, f),
        }
    }
}

impl std::error::Error for RoutineError {}

impl From<DecodeError> for RoutineError {
    fn from(error: DecodeError) -> Self {
        Self::Decoding(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoutineProvenance {
    Recorded,
    Reviewed,
    Tested,
}

impl RoutineProvenance {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Recorded => "recorded",
            Self::Reviewed => "reviewed",
            Self::Tested => "tested",
        }
    }
}

impl Decode for RoutineProvenance {
    fn decode(value: &Value) -> DecodeResult<Self> {
        match String::decode(value)?.as_str() {
            "recorded" => Ok(Self::Recorded),
            "reviewed" => Ok(Self::Reviewed),
            "tested" => Ok(Self::Tested),
            other => Err(DecodeError::corrupt(format!(
                "Cannot initialize RoutineProvenance from invalid String value {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineParameter {
    pub name: String,
    pub prompt: String,
    pub kind: &'static str,
    pub max_length: i64,
}

impl RoutineParameter {
    pub fn to_json(&self) -> Value {
        Encoded::new()
            .put("name", self.name.clone())
            .put("prompt", self.prompt.clone())
            .put("kind", self.kind)
            .put("maxLength", self.max_length)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineTarget {
    pub role: String,
    pub label: Option<String>,
    pub subrole: Option<String>,
}

impl RoutineTarget {
    pub fn new(role: impl Into<String>, label: Option<&str>, subrole: Option<&str>) -> Self {
        Self { role: role.into(), label: label.map(str::to_owned), subrole: subrole.map(str::to_owned) }
    }

    fn name(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.role)
    }

    pub fn to_json(&self) -> Value {
        Encoded::new()
            .put("role", self.role.clone())
            .put_if_present("label", self.label.clone())
            .put_if_present("subrole", self.subrole.clone())
            .finish()
    }
}

impl Decode for RoutineTarget {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let c = Keyed::new(value)?;
        Ok(Self { role: c.decode("role")?, label: c.optional("label")?, subrole: c.optional("subrole")? })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutineText {
    Literal(String),
    Parameter { name: String, prompt: String },
}

impl RoutineText {
    fn to_json(&self) -> Value {
        match self {
            Self::Literal(text) => enum_value("literal", Encoded::new().put("_0", text.clone())),
            Self::Parameter { name, prompt } => {
                enum_value("parameter", Encoded::new().put("name", name.clone()).put("prompt", prompt.clone()))
            }
        }
    }
}

impl Decode for RoutineText {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let (case, c) = enum_case(value)?;
        match case {
            "literal" => Ok(Self::Literal(c.decode("_0")?)),
            "parameter" => Ok(Self::Parameter { name: c.decode("name")?, prompt: c.decode("prompt")? }),
            other => Err(DecodeError::corrupt(format!("unknown case {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutineAction {
    Click,
    DoubleClick,
    TypeText(RoutineText),
    PressKey(String),
    Hotkey { key: String, modifiers: Vec<String> },
    Wait { milliseconds: i64 },
}

impl RoutineAction {
    fn to_json(&self) -> Value {
        match self {
            Self::Click => enum_value("click", Encoded::new()),
            Self::DoubleClick => enum_value("doubleClick", Encoded::new()),
            Self::TypeText(text) => enum_value("typeText", Encoded::new().put("_0", text.to_json())),
            Self::PressKey(key) => enum_value("pressKey", Encoded::new().put("_0", key.clone())),
            Self::Hotkey { key, modifiers } => {
                enum_value("hotkey", Encoded::new().put("key", key.clone()).put("modifiers", modifiers.clone()))
            }
            Self::Wait { milliseconds } => enum_value("wait", Encoded::new().put("milliseconds", *milliseconds)),
        }
    }
}

impl Decode for RoutineAction {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let (case, c) = enum_case(value)?;
        match case {
            "click" => Ok(Self::Click),
            "doubleClick" => Ok(Self::DoubleClick),
            "typeText" => Ok(Self::TypeText(c.decode("_0")?)),
            "pressKey" => Ok(Self::PressKey(c.decode("_0")?)),
            "hotkey" => Ok(Self::Hotkey { key: c.decode("key")?, modifiers: c.decode("modifiers")? }),
            "wait" => Ok(Self::Wait { milliseconds: c.decode("milliseconds")? }),
            other => Err(DecodeError::corrupt(format!("unknown case {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineStep {
    pub summary: String,
    pub target: Option<RoutineTarget>,
    pub action: RoutineAction,
    pub requires_human: bool,
    pub outcome: Option<String>,
}

impl RoutineStep {
    pub fn new(summary: impl Into<String>, target: Option<RoutineTarget>, action: RoutineAction) -> Self {
        Self { summary: summary.into(), target, action, requires_human: false, outcome: None }
    }

    pub fn manual(mut self) -> Self {
        self.requires_human = true;
        self
    }

    pub fn to_json(&self) -> Value {
        Encoded::new()
            .put("summary", self.summary.clone())
            .put_if_present("target", self.target.as_ref().map(RoutineTarget::to_json))
            .put("action", self.action.to_json())
            .put("requiresHuman", self.requires_human)
            .put_if_present("outcome", self.outcome.clone())
            .finish()
    }
}

impl Decode for RoutineStep {
    fn decode(value: &Value) -> DecodeResult<Self> {
        let c = Keyed::new(value)?;
        Ok(Self {
            summary: c.decode("summary")?,
            target: c.optional("target")?,
            action: c.decode("action")?,
            requires_human: c.optional("requiresHuman")?.unwrap_or(false),
            outcome: c.optional("outcome")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LearnedRoutine {
    pub schema_version: i64,
    pub id: Uuid,
    pub name: String,
    pub app_bundle_ids: Vec<String>,
    pub steps: Vec<RoutineStep>,
    pub revision: i64,
    pub provenance: RoutineProvenance,
    pub verified_runs: i64,
    pub created_at: Date,
}

/// The fields of `LearnedRoutine.init`, with its defaults.
#[derive(Debug, Clone)]
pub struct RoutineFields {
    pub schema_version: i64,
    pub id: Uuid,
    pub name: String,
    pub app_bundle_ids: Vec<String>,
    pub steps: Vec<RoutineStep>,
    pub revision: i64,
    pub provenance: RoutineProvenance,
    pub verified_runs: i64,
    pub created_at: Date,
}

impl RoutineFields {
    pub fn new(name: impl Into<String>, app_bundle_ids: Vec<String>, steps: Vec<RoutineStep>) -> Self {
        Self {
            schema_version: LearnedRoutine::CURRENT_VERSION,
            id: Uuid::new_v4(),
            name: name.into(),
            app_bundle_ids,
            steps,
            revision: 1,
            provenance: RoutineProvenance::Recorded,
            verified_runs: 0,
            created_at: Date::now(),
        }
    }
}

fn valid_identifier_character(character: &str) -> bool {
    matches!(character, "." | "-" | "_")
        || character.chars().next().is_some_and(|first| first.is_alphabetic() || first.is_numeric())
}

impl LearnedRoutine {
    pub const CURRENT_VERSION: i64 = 1;
    pub const MAXIMUM_STEPS: usize = 50;
    pub const MAXIMUM_PARAMETERS: usize = 20;
    pub const MAXIMUM_ENCODED_BYTES: usize = 64 * 1024;
    pub const PARAMETER_VALUE_MAX_LENGTH: i64 = 512;

    pub fn new(
        name: impl Into<String>,
        app_bundle_ids: Vec<String>,
        steps: Vec<RoutineStep>,
    ) -> Result<Self, RoutineError> {
        Self::create(RoutineFields::new(name, app_bundle_ids, steps))
    }

    pub fn create(fields: RoutineFields) -> Result<Self, RoutineError> {
        let trimmed_name = perry_core::text::trim(&fields.name).to_owned();
        if fields.schema_version != Self::CURRENT_VERSION {
            return Err(RoutineError::UnsupportedVersion);
        }
        if trimmed_name.is_empty() || count(&trimmed_name) > 120 {
            return Err(RoutineError::InvalidName);
        }
        let valid_ids = !fields.app_bundle_ids.is_empty()
            && fields
                .app_bundle_ids
                .iter()
                .all(|id| !perry_core::text::trim(id).is_empty() && id.graphemes(true).all(valid_identifier_character));
        if !valid_ids {
            return Err(RoutineError::InvalidBundleId);
        }
        if !(1..=Self::MAXIMUM_STEPS).contains(&fields.steps.len()) {
            return Err(RoutineError::InvalidStepCount);
        }
        if fields.revision < 1 {
            return Err(RoutineError::InvalidRevision);
        }
        let routine = Self {
            schema_version: fields.schema_version,
            id: fields.id,
            name: trimmed_name,
            app_bundle_ids: fields.app_bundle_ids,
            steps: fields.steps,
            revision: fields.revision,
            provenance: fields.provenance,
            verified_runs: fields.verified_runs,
            created_at: fields.created_at,
        };
        if routine.required_parameters().len() > Self::MAXIMUM_PARAMETERS {
            return Err(RoutineError::TooManyParameters);
        }
        Ok(routine)
    }

    pub fn bundle_id(&self) -> &str {
        &self.app_bundle_ids[0]
    }

    pub fn required_parameters(&self) -> Vec<(String, String)> {
        self.steps
            .iter()
            .filter_map(|step| match &step.action {
                RoutineAction::TypeText(RoutineText::Parameter { name, prompt }) => {
                    Some((name.clone(), prompt.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub fn worked_summary(&self) -> Option<String> {
        (self.verified_runs > 0).then(|| {
            format!("Worked {} {}", self.verified_runs, if self.verified_runs == 1 { "time" } else { "times" })
        })
    }

    pub fn to_json(&self) -> Value {
        let parameters: Vec<Value> = self
            .required_parameters()
            .into_iter()
            .map(|(name, prompt)| {
                RoutineParameter { name, prompt, kind: "text", max_length: Self::PARAMETER_VALUE_MAX_LENGTH }.to_json()
            })
            .collect();
        Encoded::new()
            .put("schemaVersion", self.schema_version)
            .put("id", crate::codable::uuid(self.id))
            .put("name", self.name.clone())
            .put("appBundleIDs", self.app_bundle_ids.clone())
            .put("steps", Value::Array(self.steps.iter().map(RoutineStep::to_json).collect()))
            .put("revision", self.revision)
            .put("provenance", self.provenance.raw_value())
            .put("verifiedRuns", self.verified_runs)
            .put("createdAt", crate::codable::date(self.created_at))
            .put("parameters", Value::Array(parameters))
            .finish()
    }

    pub fn from_json(value: &Value) -> Result<Self, RoutineError> {
        let c = Keyed::new(value)?;
        let bundle_ids: Vec<String> = match c.optional::<Vec<String>>("appBundleIDs")? {
            Some(ids) => ids,
            None => c.optional::<String>("bundleID")?.map(|id| vec![id]).unwrap_or_default(),
        };
        let fields = RoutineFields {
            schema_version: c.decode("schemaVersion")?,
            id: c.decode("id")?,
            name: c.decode("name")?,
            app_bundle_ids: bundle_ids,
            steps: c.decode("steps")?,
            revision: c.optional("revision")?.unwrap_or(1),
            provenance: c.optional("provenance")?.unwrap_or(RoutineProvenance::Reviewed),
            verified_runs: c.optional("verifiedRuns")?.unwrap_or(0),
            created_at: c.optional("createdAt")?.unwrap_or_else(Date::now),
        };
        Self::create(fields)
    }

    pub fn decode_json(data: &[u8]) -> Result<Self, RoutineError> {
        Self::from_json(&crate::codable::parse(data)?)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedDemonstration {
    pub bundle_id: String,
    pub events: Vec<RecordedEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedEvent {
    Click(RoutineTarget),
    DoubleClick(RoutineTarget),
    Typed { text: String, into: Option<RoutineTarget> },
    TypedWithheld { into: Option<RoutineTarget> },
    KeyPress(String),
    Chord { key: String, modifiers: Vec<String> },
    UnrecognizedClick,
}

/// Foundation's `capitalized`: each whitespace-separated word gets an upper-case first letter and
/// lower-case rest.
fn capitalized(text: &str) -> String {
    let mut out = String::new();
    let mut at_word_start = true;
    for c in text.chars() {
        if c.is_whitespace() {
            at_word_start = true;
            out.push(c);
        } else if at_word_start {
            out.extend(c.to_uppercase());
            at_word_start = false;
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out
}

pub struct RoutineInference;

impl RoutineInference {
    pub fn infer(demonstration: &RecordedDemonstration, name: &str) -> Result<LearnedRoutine, RoutineError> {
        let events = &demonstration.events;
        if events.is_empty() {
            return Err(RoutineError::EmptyDemonstration);
        }
        let mut steps: Vec<RoutineStep> = Vec::new();
        let mut index = 0;
        while index < events.len() {
            match &events[index] {
                RecordedEvent::Click(target) => {
                    match events.get(index + 1) {
                        Some(RecordedEvent::Typed { text, into }) if into.as_ref().unwrap_or(target) == target => {
                            steps.push(Self::type_step(text, Some(target)));
                            index += 2;
                            continue;
                        }
                        Some(RecordedEvent::TypedWithheld { into }) if into.as_ref().unwrap_or(target) == target => {
                            let number = steps.len() + 1;
                            steps.push(Self::ask_step(Some(target), number));
                            index += 2;
                            continue;
                        }
                        _ => {}
                    }
                    steps.push(RoutineStep::new(
                        format!("Click {}", target.name()),
                        Some(target.clone()),
                        RoutineAction::Click,
                    ));
                }
                RecordedEvent::DoubleClick(target) => steps.push(RoutineStep::new(
                    format!("Double-click {}", target.name()),
                    Some(target.clone()),
                    RoutineAction::DoubleClick,
                )),
                RecordedEvent::Typed { text, into } => {
                    let mut merged = text.clone();
                    let mut next = index + 1;
                    while let Some(RecordedEvent::Typed { text: more, into: more_target }) = events.get(next) {
                        if more_target != into {
                            break;
                        }
                        merged.push_str(more);
                        next += 1;
                    }
                    steps.push(Self::type_step(&merged, into.as_ref()));
                    index = next;
                    continue;
                }
                RecordedEvent::TypedWithheld { into } => {
                    let number = steps.len() + 1;
                    steps.push(Self::ask_step(into.as_ref(), number));
                }
                RecordedEvent::UnrecognizedClick => {
                    steps.push(
                        RoutineStep::new("Click something I could not identify", None, RoutineAction::Click).manual(),
                    );
                }
                RecordedEvent::KeyPress(key) => {
                    steps.push(RoutineStep::new(format!("Press {key}"), None, RoutineAction::PressKey(key.clone())));
                }
                RecordedEvent::Chord { key, modifiers } => {
                    let shown_key = if count(key) == 1 { key.to_uppercase() } else { key.clone() };
                    let chord = modifiers
                        .iter()
                        .map(|modifier| capitalized(modifier))
                        .chain([shown_key])
                        .collect::<Vec<_>>()
                        .join("-");
                    steps.push(RoutineStep::new(
                        format!("Press {chord}"),
                        None,
                        RoutineAction::Hotkey { key: key.clone(), modifiers: modifiers.clone() },
                    ));
                }
            }
            index += 1;
        }
        LearnedRoutine::new(name, vec![demonstration.bundle_id.clone()], steps)
    }

    fn ask_step(target: Option<&RoutineTarget>, number: usize) -> RoutineStep {
        let field = target.map(RoutineTarget::name).unwrap_or("the field").to_owned();
        RoutineStep::new(
            format!("Type what you choose into {field}"),
            target.cloned(),
            RoutineAction::TypeText(RoutineText::Parameter {
                name: format!("text{number}"),
                prompt: format!("What should I type into {field}?"),
            }),
        )
    }

    fn type_step(text: &str, target: Option<&RoutineTarget>) -> RoutineStep {
        let clipped = if count(text) > 24 { format!("{}…", prefix_characters(text, 24)) } else { text.to_owned() };
        let whereabouts = target.map(|target| format!(" into {}", target.name())).unwrap_or_default();
        RoutineStep::new(
            format!("Type \"{clipped}\"{whereabouts}"),
            target.cloned(),
            RoutineAction::TypeText(RoutineText::Literal(text.to_owned())),
        )
    }
}

const ALLOWED_KEYS: [&str; 11] = [
    "schemaVersion",
    "id",
    "revision",
    "name",
    "appBundleIDs",
    "bundleID",
    "parameters",
    "steps",
    "provenance",
    "verifiedRuns",
    "createdAt",
];
const ALLOWED_STEP_KEYS: [&str; 5] = ["summary", "target", "action", "requiresHuman", "outcome"];

pub struct RoutineDocument;

/// `trimmingCharacters(in: .whitespaces)`: tab and the space separators, not line breaks.
fn trim_whitespaces(text: &str) -> &str {
    text.trim_matches(|c: char| {
        c == '\t'
            || (c.is_whitespace() && !matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'))
    })
}

impl RoutineDocument {
    pub fn encode(routine: &LearnedRoutine) -> Vec<u8> {
        let json = String::from_utf8(pretty_sorted(&routine.to_json())).unwrap_or_default();
        let mut body = format!("```json\n{json}\n```\n\n# {}\n\n## Steps\n", routine.name);
        for (index, step) in routine.steps.iter().enumerate() {
            body.push_str(&format!(
                "{}. {}{}\n",
                index + 1,
                step.summary,
                if step.requires_human { " *(manual step)*" } else { "" }
            ));
        }
        body.into_bytes()
    }

    pub fn decode(data: &[u8]) -> Result<LearnedRoutine, RoutineError> {
        let text = std::str::from_utf8(data).map_err(|_| RoutineError::InvalidDocument)?;
        let metadata = Self::fenced_json(text).ok_or(RoutineError::InvalidDocument)?;
        let Ok(Value::Object(dictionary)) = serde_json::from_str::<Value>(&metadata) else {
            return Err(RoutineError::InvalidDocument);
        };
        if !dictionary.keys().all(|key| ALLOWED_KEYS.contains(&key.as_str())) {
            return Err(RoutineError::UnknownKeys);
        }
        if let Some(steps) = steps_objects(&dictionary)
            && !steps.iter().all(|step| step.keys().all(|key| ALLOWED_STEP_KEYS.contains(&key.as_str())))
        {
            return Err(RoutineError::UnknownKeys);
        }
        LearnedRoutine::from_json(&Value::Object(dictionary))
    }

    fn fenced_json(text: &str) -> Option<String> {
        let mut in_fence = false;
        let mut collected = String::new();
        for line in grapheme_lines(text) {
            let trimmed = trim_whitespaces(line);
            if !in_fence && trimmed == "```json" {
                in_fence = true;
                continue;
            }
            if in_fence && trimmed == "```" {
                return Some(collected);
            }
            if in_fence {
                collected.push_str(line);
                collected.push('\n');
            }
        }
        None
    }
}

fn steps_objects(dictionary: &Map<String, Value>) -> Option<Vec<&Map<String, Value>>> {
    dictionary.get("steps")?.as_array()?.iter().map(Value::as_object).collect()
}

/// `split(separator: "\n", omittingEmptySubsequences: false)` on a `String`: a `\r\n` pair is one
/// character, so it does not split.
fn grapheme_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (offset, grapheme) in text.grapheme_indices(true) {
        if grapheme == "\n" {
            lines.push(&text[start..offset]);
            start = offset + 1;
        }
    }
    lines.push(&text[start..]);
    lines
}

#[derive(Debug, Clone, Default)]
pub struct RoutineStore {
    storage_directory: Option<PathBuf>,
}

impl RoutineStore {
    pub fn new(storage_directory: Option<&Path>) -> Self {
        Self { storage_directory: storage_directory.map(Path::to_path_buf) }
    }

    fn routines_directory(&self) -> Option<PathBuf> {
        self.storage_directory.as_ref().map(|directory| directory.join("Routines"))
    }

    pub fn all(&self) -> Vec<LearnedRoutine> {
        let Some(directory) = self.routines_directory() else { return Vec::new() };
        let Ok(entries) = std::fs::read_dir(&directory) else { return Vec::new() };
        let mut routines: Vec<LearnedRoutine> = entries
            .flatten()
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|entry| {
                let path = entry.path();
                let data = std::fs::read(&path).ok()?;
                if data.len() > LearnedRoutine::MAXIMUM_ENCODED_BYTES {
                    return None;
                }
                match path.extension().and_then(|ext| ext.to_str()) {
                    Some("md") => RoutineDocument::decode(&data).ok(),
                    Some("json") => LearnedRoutine::decode_json(&data)
                        .ok()
                        .filter(|routine| routine.schema_version == LearnedRoutine::CURRENT_VERSION),
                    _ => None,
                }
            })
            .collect();
        routines.sort_by(|a, b| a.created_at.since_reference.total_cmp(&b.created_at.since_reference));
        routines
    }

    pub fn routine(&self, id: Uuid) -> Option<LearnedRoutine> {
        self.all().into_iter().find(|routine| routine.id == id)
    }

    pub fn save(&self, routine: &LearnedRoutine) -> Result<(), RoutineError> {
        let directory = self.routines_directory().ok_or(RoutineError::StorageUnavailable)?;
        let data = RoutineDocument::encode(routine);
        if data.len() > LearnedRoutine::MAXIMUM_ENCODED_BYTES {
            return Err(RoutineError::RoutineTooLarge);
        }
        let files = perry_platform::StdFileSystem;
        perry_platform::FileSystem::create_dir_all(&files, &directory)
            .map_err(|error| RoutineError::Io(error.to_string()))?;
        perry_platform::FileSystem::write_atomic(
            &files,
            &directory.join(format!("{}.md", perry_core::uuid_string(routine.id))),
            &data,
        )
        .map_err(|error| RoutineError::Io(error.to_string()))
    }

    pub fn import_routine(&self, path: &Path) -> Result<LearnedRoutine, RoutineError> {
        let data = std::fs::read(path).map_err(|error| RoutineError::Io(error.to_string()))?;
        if data.len() > LearnedRoutine::MAXIMUM_ENCODED_BYTES {
            return Err(RoutineError::RoutineTooLarge);
        }
        let mut routine = if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
            LearnedRoutine::decode_json(&data)?
        } else {
            RoutineDocument::decode(&data)?
        };
        if routine.provenance == RoutineProvenance::Tested {
            routine.provenance = RoutineProvenance::Reviewed;
        }
        routine.verified_runs = 0;
        self.save(&routine)?;
        Ok(routine)
    }

    pub fn record_verified_run(&self, id: Uuid) -> Result<(), RoutineError> {
        let Some(mut routine) = self.routine(id) else { return Ok(()) };
        routine.verified_runs += 1;
        routine.provenance = RoutineProvenance::Tested;
        self.save(&routine)
    }

    pub fn export_data(&self, routine: &LearnedRoutine) -> Vec<u8> {
        RoutineDocument::encode(routine)
    }

    pub fn remove(&self, id: Uuid) -> Result<(), RoutineError> {
        let Some(directory) = self.routines_directory() else { return Ok(()) };
        for ext in ["md", "json"] {
            let path = directory.join(format!("{}.{ext}", perry_core::uuid_string(id)));
            if path.exists() {
                std::fs::remove_file(&path).map_err(|error| RoutineError::Io(error.to_string()))?;
            }
        }
        Ok(())
    }
}

pub struct RoutineSynthesis;

impl RoutineSynthesis {
    pub const MAXIMUM_RESPONSE_BYTES: usize = 8 * 1024;

    pub async fn polish<F>(routine: &LearnedRoutine, complete: F) -> Result<LearnedRoutine, RoutineError>
    where
        F: FnOnce(String) -> BoxFuture<'static, Result<String, RoutineError>>,
    {
        let raw = complete(Self::prompt(routine)).await?;
        Self::apply(&raw, routine)
    }

    pub fn prompt(routine: &LearnedRoutine) -> String {
        let steps = routine
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| format!("{}. {}", index + 1, Self::describe(step)))
            .collect::<Vec<_>>()
            .join("\n");
        let system = if cfg!(windows) {
            "Windows"
        } else if cfg!(target_os = "linux") {
            "Linux"
        } else {
            "macOS"
        };
        format!(
            "Name this recorded {system} routine and write one short summary per step.\nReply with ONLY a JSON object: {{\"name\": string, \"stepSummaries\": [string]}} —\nexactly {} summaries, no other keys, no prose.\nApp: {}\nSteps:\n{steps}",
            routine.steps.len(),
            routine.app_bundle_ids.join(", ")
        )
    }

    pub fn apply(raw: &str, routine: &LearnedRoutine) -> Result<LearnedRoutine, RoutineError> {
        if raw.len() > Self::MAXIMUM_RESPONSE_BYTES {
            return Err(RoutineError::InvalidDocument);
        }
        let mut text = perry_core::text::trim(raw).to_owned();
        if perry_core::text::has_prefix(&text, "```") {
            text = perry_core::text::trim(&text.replace("```json", "").replace("```", "")).to_owned();
        }
        let value: Value =
            serde_json::from_str(&text).map_err(|error| RoutineError::MalformedJson(error.to_string()))?;
        let object = match value {
            Value::Object(object) => object,
            Value::Array(_) => return Err(RoutineError::InvalidDocument),
            _ => {
                return Err(RoutineError::MalformedJson(
                    "JSON text did not start with array or object and option to allow fragments not set.".into(),
                ));
            }
        };
        let keys: Vec<&str> = object.keys().map(String::as_str).collect();
        let name = object.get("name").and_then(Value::as_str);
        let summaries: Option<Vec<&str>> = object
            .get("stepSummaries")
            .and_then(Value::as_array)
            .and_then(|items| items.iter().map(Value::as_str).collect());
        let (Some(name), Some(summaries)) = (name, summaries) else { return Err(RoutineError::InvalidDocument) };
        if keys.len() != 2 || summaries.len() != routine.steps.len() {
            return Err(RoutineError::InvalidDocument);
        }
        let mut polished = routine.clone();
        let trimmed_name = perry_core::text::trim(name);
        if !trimmed_name.is_empty() && count(trimmed_name) <= 120 {
            polished.name = trimmed_name.to_owned();
        }
        for (index, summary) in summaries.iter().enumerate() {
            let trimmed = perry_core::text::trim(summary);
            if !trimmed.is_empty() && count(trimmed) <= 120 {
                polished.steps[index].summary = trimmed.to_owned();
            }
        }
        Ok(polished)
    }

    fn describe(step: &RoutineStep) -> String {
        let target = step
            .target
            .as_ref()
            .map(|target| format!("{} \"{}\"", target.role, target.label.as_deref().unwrap_or("unlabeled")))
            .unwrap_or_else(|| "no target".to_owned());
        match &step.action {
            RoutineAction::Click => format!("click {target}"),
            RoutineAction::DoubleClick => format!("double-click {target}"),
            RoutineAction::TypeText(RoutineText::Literal(_)) => format!("type recorded text into {target}"),
            RoutineAction::TypeText(RoutineText::Parameter { name, .. }) => format!("type {{{name}}} into {target}"),
            RoutineAction::PressKey(key) => format!("press {key} on {target}"),
            RoutineAction::Hotkey { key, modifiers } => {
                format!("press {}", modifiers.iter().cloned().chain([key.clone()]).collect::<Vec<_>>().join("-"))
            }
            RoutineAction::Wait { milliseconds } => format!("wait {milliseconds} ms"),
        }
    }
}

/// Parameter values for a replay.
pub type RoutineParameters = BTreeMap<String, String>;
