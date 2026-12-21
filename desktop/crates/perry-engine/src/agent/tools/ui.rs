//! `UITools`: ui.click, ui.doubleclick, ui.rightclick, ui.type, ui.setValue,
//! ui.scroll, ui.key, ui.hotkey, ui.drag and ui.steps.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::future::BoxFuture;
use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_brain::geometry::{CgPoint, CgRect, CgSize};
use perry_brain::grounding::click_grounder::{ClickGrounder, Located};
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ModelCapabilities, ModelContentPart, ToolCall, ToolSpec};
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};
use perry_core::TrustTier;
use perry_drivers::ScreenWorker;
use perry_drivers::models::computer_action::{ComputerAction, ComputerCoordinates, ComputerTarget, Operation};
use perry_platform::image_codec::ImageCodec;
use perry_platform::workspace::Workspace;
use perry_runtimes::execution_plan::Direction;
use perry_runtimes::runtime_types::StepResult;
use uuid::Uuid;

use crate::agent::observations::{AgentObservationStore, rect};
use crate::agent::tools::screen::observe_window;
use crate::agent::worker_context::{ToolWorkerContext, application_resources, cancellable};

/// Where the on-device click model finds a described target: `(description, screenshot, window size, accepts)`.
pub type LocateTarget = Arc<
    dyn Fn(
            String,
            Vec<u8>,
            CgSize,
            Arc<dyn Fn(CgPoint) -> bool + Send + Sync>,
        ) -> BoxFuture<'static, Result<Located, BrainError>>
        + Send
        + Sync,
>;

/// Shows where an action lands (the ghost cursor): a screen point and its label.
pub type OnActuation = Arc<dyn Fn(CgPoint, Option<String>) + Send + Sync>;

const DIRECTIONS: [&str; 4] = ["up", "down", "left", "right"];
const STEPS_NAME: &str = "ui.steps";
const NOT_FRONTMOST: &str = "The app I was using is no longer in front, so I stopped.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClickKind {
    Click,
    DoubleClick,
    RightClick,
}

impl ClickKind {
    fn name(self) -> &'static str {
        match self {
            Self::Click => "ui.click",
            Self::DoubleClick => "ui.doubleclick",
            Self::RightClick => "ui.rightclick",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Click => "Click",
            Self::DoubleClick => "Double-click",
            Self::RightClick => "Right-click",
        }
    }

    fn operation(self, target: ComputerTarget) -> Operation {
        match self {
            Self::Click => Operation::Click(target),
            Self::DoubleClick => Operation::DoubleClick(target),
            Self::RightClick => Operation::RightClick(target),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UiTool {
    Click(ClickKind),
    Type,
    SetValue,
    Scroll,
    Key,
    Hotkey,
    Drag,
}

const ALL: [UiTool; 9] = [
    UiTool::Click(ClickKind::Click),
    UiTool::Click(ClickKind::DoubleClick),
    UiTool::Click(ClickKind::RightClick),
    UiTool::Type,
    UiTool::SetValue,
    UiTool::Scroll,
    UiTool::Key,
    UiTool::Hotkey,
    UiTool::Drag,
];

struct Plan {
    operation: Operation,
    bundle_id: Option<String>,
    actuation: Option<ComputerCoordinates>,
    actuation_label: Option<String>,
    moves_pointer: bool,
    note: Option<String>,
    reports_window: bool,
}

impl Plan {
    fn new(operation: Operation, bundle_id: Option<String>) -> Self {
        Self {
            operation,
            bundle_id,
            actuation: None,
            actuation_label: None,
            moves_pointer: true,
            note: None,
            reports_window: true,
        }
    }

    fn at(mut self, resolved: Option<&Resolved>) -> Self {
        if let Some(resolved) = resolved {
            self.actuation = resolved.target.point();
            self.actuation_label = resolved.target.label().map(str::to_owned);
            self.note = resolved.note.clone();
        }
        self
    }
}

struct Request<'a> {
    arguments: &'a JsonValue,
    run_id: Uuid,
    observations: &'a AgentObservationStore,
    locate: Option<&'a LocateTarget>,
}

impl Request<'_> {
    fn string(&self, key: &str) -> Option<String> {
        self.arguments.get(key).and_then(JsonValue::as_str).map(str::to_owned)
    }

    fn number(&self, key: &str) -> Option<f64> {
        self.arguments.get(key).and_then(JsonValue::as_f64)
    }

    fn strings(&self, key: &str) -> Option<Vec<String>> {
        self.arguments
            .get(key)
            .and_then(JsonValue::as_array)
            .map(|items| items.iter().filter_map(JsonValue::as_str).map(str::to_owned).collect())
    }
}

struct Resolved {
    target: ComputerTarget,
    bundle_id: Option<String>,
    note: Option<String>,
}

fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

fn stale(element_id: &str) -> String {
    format!("element {element_id} is stale or unknown — run screen.observe again")
}

fn screen_point(x: f64, y: f64, request: &Request<'_>) -> ComputerCoordinates {
    let point = request.observations.screen_point(CgPoint::new(x, y), request.run_id);
    ComputerCoordinates { x: point.x, y: point.y }
}

fn window_pixels(point: ComputerCoordinates, request: &Request<'_>) -> ComputerCoordinates {
    let Some(snapshot) = request.observations.snapshot(request.run_id) else { return point };
    let Some(bounds) = snapshot.window_bounds else { return point };
    ComputerCoordinates {
        x: (point.x - bounds.min_x()) * snapshot.driver_scale,
        y: (point.y - bounds.min_y()) * snapshot.driver_scale,
    }
}

fn window_target(target: &ComputerTarget, request: &Request<'_>) -> ComputerTarget {
    target.mapping_point(|point| window_pixels(point, request))
}

async fn resolve_target(request: &Request<'_>) -> Result<Resolved, String> {
    if let Some(element_id) = request.string("elementID") {
        let Some(element) = request.observations.resolve_element(&element_id, request.run_id) else {
            return Err(stale(&element_id));
        };
        let center = rect::mid(&element.frame);
        return Ok(Resolved {
            target: ComputerTarget::Element {
                id: element.id.clone(),
                label: non_empty(&element.label),
                point: Some(ComputerCoordinates { x: center.x, y: center.y }),
            },
            bundle_id: request.observations.snapshot(request.run_id).and_then(|s| s.window).map(|w| w.bundle_id),
            note: None,
        });
    }
    if let (Some(x), Some(y)) = (request.number("x"), request.number("y")) {
        let screen = screen_point(x, y, request);
        let target = match request.string("label") {
            Some(label) => ComputerTarget::Label { label, point: Some(screen) },
            None => ComputerTarget::Point(screen),
        };
        return Ok(Resolved { target, bundle_id: request.string("bundleID"), note: None });
    }
    if let Some(description) = request.string("describe").map(|text| perry_core::text::trim(&text).to_owned())
        && !description.is_empty()
    {
        return locate_described(description, request).await;
    }
    if let Some(label) = request.string("label") {
        return Ok(Resolved {
            target: ComputerTarget::Label { label, point: None },
            bundle_id: request.string("bundleID"),
            note: None,
        });
    }
    Err("needs elementID, x/y, or label".into())
}

async fn locate_described(description: String, request: &Request<'_>) -> Result<Resolved, String> {
    let Some(locate) = request.locate else {
        return Err(format!(
            "describe needs this {}'s click model, which isn't downloaded. Use elementID or x/y instead.",
            perry_core::machine::COMPUTER
        ));
    };
    let snapshot = request.observations.snapshot(request.run_id);
    let Some((snapshot, screenshot, bounds)) = snapshot.and_then(|snapshot| {
        let screenshot = snapshot.screenshot_data.clone()?;
        let bounds = snapshot.window_bounds?;
        Some((snapshot, screenshot, bounds))
    }) else {
        return Err("run screen.observe first so there is a screenshot to search".into());
    };
    let elements: Vec<_> = snapshot.index.entries.iter().map(|entry| entry.element.clone()).collect();
    let wanted = description.to_lowercase();
    let named: Vec<_> = elements
        .iter()
        .filter(|element| element.label.chars().count() >= 3 && wanted.contains(&element.label.to_lowercase()))
        .cloned()
        .collect();
    let accepts: Arc<dyn Fn(CgPoint) -> bool + Send + Sync> = {
        let elements = elements.clone();
        let wanted = wanted.clone();
        Arc::new(move |point: CgPoint| {
            let found = CgPoint::new(bounds.min_x() + point.x, bounds.min_y() + point.y);
            if let Some(label) = ClickGrounder::snap_target(found, &elements, bounds).map(|e| e.label.to_lowercase())
                && label.chars().count() >= 3
                && wanted.contains(&label)
            {
                return true;
            }
            let [row] = named.as_slice() else { return false };
            (found.y - rect::mid(&row.frame).y).abs() <= (row.frame.height() / 2.0).max(8.0)
        })
    };
    let located = locate(description.clone(), screenshot, CgSize::new(bounds.width(), bounds.height()), accepts)
        .await
        .map_err(|error| format!("describe: {error}"))?;
    let found = CgPoint::new(bounds.min_x() + located.point.x, bounds.min_y() + located.point.y);
    let element = ClickGrounder::snap_target(found, &elements, bounds);
    let point = element.as_ref().map_or(found, |element| rect::mid(&element.frame));
    let shown = snapshot.image_rect(CgRect::new(point.x, point.y, 0.0, 0.0));
    let mut note = format!("Found \"{description}\" at ({}, {})", shown.min_x() as i64, shown.min_y() as i64);
    if let Some(element) = &element {
        note += &format!(" on {} \"{}\"", element.role, element.label);
    }
    note += if located.confident {
        "."
    } else {
        ". The click model was unsure, so check the window below before going on."
    };
    let coordinates = ComputerCoordinates { x: point.x, y: point.y };
    let target = match element {
        Some(element) => ComputerTarget::Element {
            id: element.id.clone(),
            label: Some(non_empty(&element.label).unwrap_or_else(|| description.clone())),
            point: Some(coordinates),
        },
        None => ComputerTarget::Label { label: description, point: Some(coordinates) },
    };
    Ok(Resolved { target, bundle_id: snapshot.window.map(|window| window.bundle_id), note: Some(note) })
}

impl UiTool {
    fn name(self) -> &'static str {
        match self {
            Self::Click(kind) => kind.name(),
            Self::Type => "ui.type",
            Self::SetValue => "ui.setValue",
            Self::Scroll => "ui.scroll",
            Self::Key => "ui.key",
            Self::Hotkey => "ui.hotkey",
            Self::Drag => "ui.drag",
        }
    }

    fn headline(self, target: Option<&str>) -> String {
        match self {
            Self::Click(kind) => match target {
                Some(target) => format!("{} “{target}”?", kind.verb()),
                None => format!("{} here?", kind.verb()),
            },
            Self::Type => "Type into this field?".into(),
            Self::SetValue => target.map_or_else(|| "Change this field?".into(), |t| format!("Change “{t}”?")),
            Self::Scroll => "Scroll this window?".into(),
            Self::Key => target.map_or_else(|| "Press a key?".into(), |t| format!("Press {t}?")),
            Self::Hotkey => "Press a keyboard shortcut?".into(),
            Self::Drag => "Drag here?".into(),
        }
    }

    fn description(self) -> String {
        match self {
            Self::Click(kind) => format!(
                "{} an element, a point, or a described target without moving the user's cursor. Prefer elementID from screen.observe; use describe for targets missing from the element list.",
                kind.verb()
            ),
            Self::Type => "Type text into an element or point, without moving the user's cursor. With no target, type into the field that already has focus. The text goes in at the insertion point and does not replace selected text; to replace a native field's text, use ui.setValue.".into(),
            Self::SetValue => "Replace an element's whole value in one step: a native text field's text, a pop-up menu's chosen item, a slider or stepper. On a file's name in File Explorer or the file manager (not being edited) it renames the file; give the full new name with its extension. Not for web pages: for a web input, click it and use ui.type; for a web dropdown, click it, then pick with ui.key (down, return), because setting it directly makes macOS ask the user for Automation access.".into(),
            Self::Scroll => "Scroll within an element or window.".into(),
            Self::Key => "Press a key (optionally with modifiers like cmd/shift) in the target app.".into(),
            Self::Hotkey => "Press a key chord like [cmd, shift, s] in the target app.".into(),
            Self::Drag => "Drag between two pixels of the latest screen.observe screenshot. Reviewed: drags have unknown effects.".into(),
        }
    }

    fn schema(self) -> JsonValue {
        match self {
            Self::Click(_) => object_schema(vec![], &[], true),
            Self::Type => object_schema(vec![("text", typed("string"))], &["text"], true),
            Self::SetValue => object_schema(
                vec![
                    ("elementID", described("string", "Compact element id from screen.observe, like e12")),
                    ("value", typed("string")),
                    ("bundleID", described("string", "App to claim and target")),
                ],
                &["elementID", "value"],
                false,
            ),
            Self::Scroll => object_schema(
                vec![("direction", direction_schema()), ("amount", described("integer", "Scroll units (default 3)"))],
                &["direction"],
                true,
            ),
            Self::Key => object_schema(vec![("key", typed("string")), ("modifiers", string_array())], &["key"], true),
            Self::Hotkey => {
                object_schema(vec![("keys", string_array()), ("bundleID", typed("string"))], &["keys"], false)
            }
            Self::Drag => object_schema(
                vec![
                    ("fromX", typed("number")),
                    ("fromY", typed("number")),
                    ("toX", typed("number")),
                    ("toY", typed("number")),
                    ("bundleID", typed("string")),
                ],
                &["fromX", "fromY", "toX", "toY"],
                false,
            ),
        }
    }

    async fn plan(self, request: &Request<'_>) -> Result<Plan, String> {
        match self {
            Self::Click(kind) => {
                let resolved = resolve_target(request).await?;
                Ok(Plan::new(kind.operation(window_target(&resolved.target, request)), resolved.bundle_id.clone())
                    .at(Some(&resolved)))
            }
            Self::Type => {
                let Some(text) = request.string("text") else { return Err("missing text".into()) };
                let focused = !["elementID", "x", "y", "label", "describe"]
                    .iter()
                    .any(|key| request.arguments.get(key).is_some());
                if focused {
                    return Ok(Plan::new(Operation::TypeText { text, target: None }, request.string("bundleID")));
                }
                let resolved = resolve_target(request).await?;
                Ok(Plan::new(
                    Operation::TypeText { text, target: Some(window_target(&resolved.target, request)) },
                    resolved.bundle_id.clone(),
                )
                .at(Some(&resolved)))
            }
            Self::SetValue => {
                let (Some(element_id), Some(value)) = (request.string("elementID"), request.string("value")) else {
                    return Err("needs elementID and value".into());
                };
                let Some(element) = request.observations.resolve_element(&element_id, request.run_id) else {
                    return Err(stale(&element_id));
                };
                Ok(Plan::new(
                    Operation::SetValue {
                        value,
                        target: ComputerTarget::Element {
                            id: element.id,
                            label: non_empty(&element.label),
                            point: None,
                        },
                    },
                    request.observations.snapshot(request.run_id).and_then(|s| s.window).map(|w| w.bundle_id),
                ))
            }
            Self::Scroll => {
                let Some(direction) = request.string("direction").and_then(|raw| Direction::from_raw(&raw)) else {
                    return Err("direction must be up/down/left/right".into());
                };
                let amount = request.number("amount").map_or(3, |amount| amount as i64);
                let resolved = resolve_target(request).await.ok();
                Ok(Plan::new(
                    Operation::Scroll {
                        direction,
                        amount,
                        by: None,
                        target: resolved.as_ref().map(|resolved| window_target(&resolved.target, request)),
                    },
                    resolved.as_ref().and_then(|resolved| resolved.bundle_id.clone()),
                )
                .at(resolved.as_ref()))
            }
            Self::Key => {
                let Some(key) = request.string("key") else { return Err("missing key".into()) };
                let modifiers = request.strings("modifiers");
                let resolved = resolve_target(request).await.ok();
                Ok(Plan::new(
                    Operation::PressKey {
                        key: key.to_lowercase(),
                        modifiers,
                        target: resolved.as_ref().map(|resolved| window_target(&resolved.target, request)),
                    },
                    resolved.as_ref().and_then(|resolved| resolved.bundle_id.clone()),
                )
                .at(resolved.as_ref()))
            }
            Self::Hotkey => {
                let keys = request.strings("keys").unwrap_or_default();
                if keys.is_empty() {
                    return Err("keys must be a non-empty list".into());
                }
                let mut plan = Plan::new(
                    Operation::Hotkey { keys: keys.iter().map(|key| key.to_lowercase()).collect(), target: None },
                    request.string("bundleID"),
                );
                plan.reports_window = false;
                Ok(plan)
            }
            Self::Drag => {
                let (Some(from_x), Some(from_y), Some(to_x), Some(to_y)) =
                    (request.number("fromX"), request.number("fromY"), request.number("toX"), request.number("toY"))
                else {
                    return Err("needs fromX/fromY/toX/toY".into());
                };
                let from = screen_point(from_x, from_y, request);
                let to = screen_point(to_x, to_y, request);
                let mut plan = Plan::new(
                    Operation::Drag {
                        from: window_pixels(from, request),
                        to: window_pixels(to, request),
                        duration_milliseconds: None,
                        steps: None,
                    },
                    request.string("bundleID"),
                );
                plan.actuation = Some(to);
                plan.moves_pointer = false;
                plan.reports_window = false;
                Ok(plan)
            }
        }
    }
}

fn typed(kind: &str) -> JsonValue {
    JsonValue::object([("type", JsonValue::string(kind))])
}

fn described(kind: &str, description: &str) -> JsonValue {
    JsonValue::object([("type", JsonValue::string(kind)), ("description", JsonValue::string(description))])
}

fn string_array() -> JsonValue {
    JsonValue::object([("type", JsonValue::string("array")), ("items", typed("string"))])
}

fn direction_schema() -> JsonValue {
    JsonValue::object([
        ("type", JsonValue::string("string")),
        ("enum", JsonValue::Array(DIRECTIONS.iter().map(|d| JsonValue::string(*d)).collect())),
    ])
}

fn target_properties() -> Vec<(&'static str, JsonValue)> {
    vec![
        ("elementID", described("string", "Compact element id from screen.observe, like e12")),
        (
            "x",
            described(
                "number",
                "Pixel in the latest screen.observe screenshot, from its top-left corner; used when elementID is absent",
            ),
        ),
        ("y", typed("number")),
        ("label", described("string", "Accessible label text to match")),
        (
            "describe",
            described(
                "string",
                &format!(
                    "When the target has no element id: describe it for this {}'s click model. Quote its visible text or name its icon, say where it is relative to nearby controls, and say what it does, e.g. \"gear icon at the top right of the sidebar, opens the action menu\".",
                    perry_core::machine::COMPUTER
                ),
            ),
        ),
        ("bundleID", described("string", "App to claim and target")),
    ]
}

fn object_schema(properties: Vec<(&str, JsonValue)>, required: &[&str], target: bool) -> JsonValue {
    let mut merged: std::collections::BTreeMap<String, JsonValue> = std::collections::BTreeMap::new();
    if target {
        merged.extend(target_properties().into_iter().map(|(key, value)| (key.to_owned(), value)));
    }
    merged.extend(properties.into_iter().map(|(key, value)| (key.to_owned(), value)));
    let mut fields = vec![("type", JsonValue::string("object")), ("properties", JsonValue::Object(merged))];
    if !required.is_empty() {
        fields.push(("required", JsonValue::Array(required.iter().map(|key| JsonValue::string(*key)).collect())));
    }
    JsonValue::object(fields)
}

/// The deps every ui tool shares.
#[derive(Clone)]
pub struct UiTools {
    pub worker: ToolWorkerContext,
    pub workspace: Arc<dyn Workspace>,
    pub codec: Arc<dyn ImageCodec>,
    pub on_actuation: Option<OnActuation>,
    pub locate: Option<LocateTarget>,
}

impl UiTools {
    pub fn executors(self) -> Vec<Arc<dyn ToolExecutor>> {
        let mut executors: Vec<Arc<dyn ToolExecutor>> = ALL
            .into_iter()
            .map(|tool| {
                Arc::new(UiToolExecutor {
                    spec: ToolSpec::new(tool.name(), tool.description(), tool.schema())
                        .tier(TrustTier::Yellow)
                        .surfaces(&[ToolSurface::Agent])
                        .requiring(ModelCapabilities::TOOLS | ModelCapabilities::VISION),
                    tool,
                    tools: self.clone(),
                }) as Arc<dyn ToolExecutor>
            })
            .collect();
        executors.push(Arc::new(UiSteps { spec: steps_spec(), tools: self }));
        executors
    }

    /// `UITools.headline(forTool:target:)`.
    pub fn headline(name: &str, target: Option<&str>) -> Option<String> {
        if name == STEPS_NAME {
            return Some("Do these steps in this app?".into());
        }
        ALL.into_iter().find(|tool| tool.name() == name).map(|tool| tool.headline(target))
    }

    async fn bring_forward(&self, bundle_id: Option<&str>, context: &ToolContext) -> Result<(), BrainError> {
        if context.unattended {
            return Ok(());
        }
        let window = self.worker.observations.snapshot(context.run_id).and_then(|snapshot| snapshot.window);
        let running = self.workspace.running_apps();
        let app = window
            .as_ref()
            .and_then(|window| running.iter().find(|app| i64::from(app.process_id) == i64::from(window.process_id)))
            .or_else(|| bundle_id.and_then(|id| running.iter().find(|app| app.id == id)));
        let Some(app) = app.filter(|app| app.process_id != self.workspace.current_process_id()) else {
            return Ok(());
        };
        let was_active = self.workspace.frontmost().as_ref() == Some(app);
        if !was_active {
            let _ = self.workspace.activate(app);
            cancel::sleep(Duration::from_millis(300)).await.ok();
        }
        Ok(())
    }

    async fn show_actuation(&self, point: CgPoint, label: Option<String>, moves_pointer: bool) {
        if let Some(on_actuation) = &self.on_actuation {
            on_actuation(point, label);
        }
        if self.on_actuation.is_none() && !moves_pointer {
            return;
        }
        let _ = cancel::sleep(Duration::from_millis(if moves_pointer { 120 } else { 350 })).await;
    }

    async fn target_process_id(&self, bundle_id: Option<&str>, run_id: Uuid) -> Option<i64> {
        if let Some(window) = self.worker.observations.snapshot(run_id).and_then(|snapshot| snapshot.window) {
            return Some(i64::from(window.process_id));
        }
        let bundle_id = bundle_id?;
        self.workspace.running_apps().iter().find(|app| app.id == bundle_id).map(|app| i64::from(app.process_id))
    }

    fn require_frontmost(&self, target_process_id: Option<i64>) -> Result<(), BrainError> {
        let Some(target) = target_process_id else { return Ok(()) };
        let frontmost = self.workspace.frontmost().map(|app| i64::from(app.process_id));
        if frontmost != Some(target) {
            return Err(BrainError::Other(NOT_FRONTMOST.into()));
        }
        Ok(())
    }

    async fn verified_result(
        &self,
        call: &ToolCall,
        result: StepResult,
        worker: &dyn ScreenWorker,
        run_id: Uuid,
        located: Option<&str>,
    ) -> ToolResult {
        let message = [located, Some(result.message.as_str())].into_iter().flatten().collect::<Vec<_>>().join("\n");
        if !result.success {
            return ToolResult::text(call.id.clone(), message, true);
        }
        let observations = &self.worker.observations;
        let Ok(hint) = observations.prepare_capture(run_id, None, None) else {
            return ToolResult::text(call.id.clone(), message, false);
        };
        let Ok(after) = observe_window(worker, &hint, observations, self.codec.as_ref(), run_id).await else {
            return ToolResult::text(call.id.clone(), message, false);
        };
        let note = format!(
            "{message}\nThe window after this action is below. Element ids are refreshed, so use these ids from now on."
        );
        let mut content = vec![ModelContentPart::text(note)];
        content.extend(after);
        ToolResult::new(call.id.clone(), content, false)
    }
}

fn file_manager_rename(operation: &Operation, request: &Request<'_>) -> Option<Result<String, String>> {
    let Operation::SetValue { value, target: ComputerTarget::Element { id, .. } } = operation else { return None };
    let window = request.observations.snapshot(request.run_id)?.window?;
    if !super::file_rename::is_file_manager(&window.bundle_id) {
        return None;
    }
    let element = request.observations.resolve_element(id, request.run_id)?;
    if element.role.to_ascii_lowercase().contains("search") {
        return None;
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    let folders = super::file_rename::known_folders(std::path::Path::new(&home));
    super::file_rename::rename(&window.title, &folders, &element.label, value)
}

struct UiToolExecutor {
    spec: ToolSpec,
    tool: UiTool,
    tools: UiTools,
}

#[async_trait]
impl ToolExecutor for UiToolExecutor {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, context: ToolContext) -> Result<ToolResult, BrainError> {
        let request = Request {
            arguments: &call.arguments,
            run_id: context.run_id,
            observations: &self.tools.worker.observations,
            locate: self.tools.locate.as_ref(),
        };
        let plan = match self.tool.plan(&request).await {
            Ok(plan) => plan,
            Err(message) => return Ok(ToolResult::text(call.id, format!("{}: {message}", self.tool.name()), true)),
        };
        if let Some(result) = file_manager_rename(&plan.operation, &request) {
            let failed = result.is_err();
            let message = result.unwrap_or_else(|error| error);
            return Ok(ToolResult::text(call.id, message, failed));
        }
        let action =
            ComputerAction { step_id: call.id.clone(), operation: plan.operation.clone(), expected_window: None };
        self.tools.bring_forward(plan.bundle_id.as_deref(), &context).await?;
        let tools = &self.tools;
        let call = &call;
        tools
            .worker
            .with_worker(context.run_id, application_resources(plan.bundle_id.as_deref()), |worker| async move {
                if let Some(point) = plan.actuation {
                    tools
                        .show_actuation(
                            CgPoint::new(point.x, point.y),
                            plan.actuation_label.clone(),
                            plan.moves_pointer && !context.unattended,
                        )
                        .await;
                }
                let result = {
                    let _acting = crate::maintenance::perf_log::span("action.begin", "action.end");
                    cancellable(worker.execute(&action)).await?
                };
                if !plan.reports_window {
                    return Ok(ToolResult::text(call.id.clone(), result.message.clone(), !result.success));
                }
                Ok(tools.verified_result(call, result, worker.as_ref(), context.run_id, plan.note.as_deref()).await)
            })
            .await
    }
}

struct UiSteps {
    spec: ToolSpec,
    tools: UiTools,
}

struct PlannedStep {
    operation: Operation,
    target: Option<ComputerTarget>,
}

fn steps_spec() -> ToolSpec {
    let item = JsonValue::object([
        ("type", JsonValue::string("object")),
        (
            "properties",
            JsonValue::object([
                (
                    "action",
                    JsonValue::object([
                        ("type", JsonValue::string("string")),
                        (
                            "enum",
                            JsonValue::Array(
                                ["click", "doubleclick", "rightclick", "type", "setValue", "key", "hotkey", "scroll"]
                                    .iter()
                                    .map(|action| JsonValue::string(*action))
                                    .collect(),
                            ),
                        ),
                    ]),
                ),
                ("elementID", typed("string")),
                ("x", described("number", "Screenshot pixel, as in ui.click")),
                ("y", typed("number")),
                ("text", described("string", "For type; with no target it goes to the focused field")),
                ("value", described("string", "For setValue")),
                ("key", described("string", "For key")),
                ("modifiers", string_array()),
                (
                    "keys",
                    JsonValue::object([
                        ("type", JsonValue::string("array")),
                        ("items", typed("string")),
                        ("description", JsonValue::string("For hotkey, like [\"cmd\", \"s\"]")),
                    ]),
                ),
                ("direction", direction_schema()),
                ("amount", typed("number")),
            ]),
        ),
        ("required", JsonValue::Array(vec![JsonValue::string("action")])),
    ]);
    ToolSpec::new(
        STEPS_NAME,
        "Run several actions in one call when you already know them, then see the window once: for example click a row, press return, type a name, press return. Steps run in order and stop at the first failure. Element ids come from the latest screen.observe and stay valid through the batch, so end the batch at a step that opens a new screen and observe before going on.",
        object_schema(
            vec![
                ("bundleID", described("string", "App to claim and target")),
                (
                    "steps",
                    JsonValue::object([
                        ("type", JsonValue::string("array")),
                        ("maxItems", JsonValue::Number(20.0)),
                        ("items", item),
                    ]),
                ),
            ],
            &["steps"],
            false,
        ),
    )
    .tier(TrustTier::Yellow)
    .surfaces(&[ToolSurface::Agent])
    .requiring(ModelCapabilities::TOOLS | ModelCapabilities::VISION)
}

async fn planned_step(request: &Request<'_>) -> Result<PlannedStep, String> {
    let step = request.arguments;
    let targeted = step.get("elementID").is_some() || (step.get("x").is_some() && step.get("y").is_some());
    let resolved = if targeted { resolve_target(request).await.ok() } else { None };
    if targeted && resolved.is_none() {
        let named = request.string("elementID").unwrap_or_else(|| "at x/y".into());
        return Err(stale(&named));
    }
    let pointer = resolved.as_ref().map(|resolved| window_target(&resolved.target, request));
    let target = resolved.as_ref().map(|resolved| resolved.target.clone());
    let planned = |operation: Operation| Ok(PlannedStep { operation, target: target.clone() });
    match request.string("action").as_deref() {
        Some(action @ ("click" | "doubleclick" | "rightclick")) => {
            let Some(pointer) = pointer else { return Err("needs elementID or x/y".into()) };
            match action {
                "doubleclick" => planned(Operation::DoubleClick(pointer)),
                "rightclick" => planned(Operation::RightClick(pointer)),
                _ => planned(Operation::Click(pointer)),
            }
        }
        Some("type") => {
            let Some(text) = request.string("text") else { return Err("type needs text".into()) };
            planned(Operation::TypeText { text, target: pointer })
        }
        Some("setValue") => {
            let (Some(value), Some(id)) =
                (request.string("value"), resolved.as_ref().and_then(|r| r.target.id().map(str::to_owned)))
            else {
                return Err("setValue needs elementID and value".into());
            };
            let label = resolved.as_ref().and_then(|r| r.target.label().map(str::to_owned));
            planned(Operation::SetValue { value, target: ComputerTarget::Element { id, label, point: None } })
        }
        Some("key") => {
            let Some(key) = request.string("key") else { return Err("key needs key".into()) };
            planned(Operation::PressKey {
                key: key.to_lowercase(),
                modifiers: request.strings("modifiers"),
                target: pointer,
            })
        }
        Some("hotkey") => {
            let keys = request.strings("keys").filter(|keys| !keys.is_empty());
            let Some(keys) = keys else { return Err("hotkey needs keys".into()) };
            planned(Operation::Hotkey { keys: keys.iter().map(|key| key.to_lowercase()).collect(), target: pointer })
        }
        Some("scroll") => {
            let Some(direction) = request.string("direction").and_then(|raw| Direction::from_raw(&raw)) else {
                return Err("scroll needs a direction".into());
            };
            let amount = request.number("amount").map_or(3, |amount| amount as i64);
            planned(Operation::Scroll { direction, amount, by: None, target: pointer })
        }
        _ => Err("unknown action".into()),
    }
}

#[async_trait]
impl ToolExecutor for UiSteps {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, context: ToolContext) -> Result<ToolResult, BrainError> {
        let steps = call.arguments.get("steps").and_then(JsonValue::as_array).cloned().unwrap_or_default();
        if steps.is_empty() || steps.len() > 20 {
            return Ok(ToolResult::text(call.id, "ui.steps: needs 1 to 20 steps", true));
        }
        let observations = self.tools.worker.observations.clone();
        let mut planned = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            let request =
                Request { arguments: step, run_id: context.run_id, observations: &observations, locate: None };
            match planned_step(&request).await {
                Ok(next) => planned.push(next),
                Err(message) => {
                    return Ok(ToolResult::text(call.id, format!("ui.steps: step {}: {message}", index + 1), true));
                }
            }
        }
        let bundle_id = call
            .arguments
            .get("bundleID")
            .and_then(JsonValue::as_str)
            .map(str::to_owned)
            .or_else(|| observations.snapshot(context.run_id).and_then(|s| s.window).map(|w| w.bundle_id));
        self.tools.bring_forward(bundle_id.as_deref(), &context).await?;
        let target_process_id = self.tools.target_process_id(bundle_id.as_deref(), context.run_id).await;
        let tools = &self.tools;
        let call = &call;
        tools
            .worker
            .with_worker(context.run_id, application_resources(bundle_id.as_deref()), |worker| async move {
                if context.unattended {
                    let action = ComputerAction {
                        step_id: call.id.clone(),
                        operation: Operation::Steps(planned.iter().map(|step| step.operation.clone()).collect()),
                        expected_window: None,
                    };
                    let result = {
                        let _acting = crate::maintenance::perf_log::span("action.begin", "action.end");
                        cancellable(worker.execute(&action)).await?
                    };
                    return Ok(tools.verified_result(call, result, worker.as_ref(), context.run_id, None).await);
                }
                let mut last = None;
                for (index, step) in planned.iter().enumerate() {
                    cancel::check()?;
                    if let Some(point) = step.target.as_ref().and_then(ComputerTarget::point) {
                        tools
                            .show_actuation(
                                CgPoint::new(point.x, point.y),
                                step.target.as_ref().and_then(|t| t.label().map(str::to_owned)),
                                true,
                            )
                            .await;
                    }
                    if matches!(step.operation, Operation::PressKey { .. }) && tools.on_actuation.is_some() {
                        tools.require_frontmost(target_process_id)?;
                    }
                    let action = ComputerAction {
                        step_id: format!("{}-{index}", call.id),
                        operation: step.operation.clone(),
                        expected_window: None,
                    };
                    let result = {
                        let _acting = crate::maintenance::perf_log::span("action.begin", "action.end");
                        cancellable(worker.execute(&action)).await?
                    };
                    if !result.success {
                        return Ok(ToolResult::text(
                            call.id.clone(),
                            format!("ui.steps: step {}: {}", index + 1, result.message),
                            true,
                        ));
                    }
                    last = Some(result);
                }
                let Some(last) = last else {
                    return Ok(ToolResult::text(call.id.clone(), "ui.steps: needs 1 to 20 steps", true));
                };
                Ok(tools.verified_result(call, last, worker.as_ref(), context.run_id, None).await)
            })
            .await
    }
}
