//! `ScreenTools`: screen.observe, screen.desktop, screen.zoom and clipboard.read,
//! plus `ScreenCrop`, `ModelImage` and `observeWindow`.

use std::collections::BTreeSet;
use std::sync::Arc;

use async_trait::async_trait;
use perry_brain::error::BrainError;
use perry_brain::geometry::{CgRect, CgSize};
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ModelCapabilities, ModelContentPart, ToolCall, ToolSpec};
use perry_brain::talk::talk_prompt::ElementIndex;
use perry_brain::talk::tool_surface::ToolSurface;
use perry_brain::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};
use perry_drivers::ScreenWorker;
use perry_guide::app_skill_library::AppSkillLibrary;
use perry_guide::ax_models::AXSensitivity;
use perry_platform::clipboard::Clipboard;
use perry_platform::image_codec::ImageCodec;
use uuid::Uuid;

use crate::agent::observations::{AgentObservationStore, Snapshot, observed_element, rect};
use crate::agent::worker_context::{ToolWorkerContext, application_resources, cancellable};

const UNLABELED_CONTAINERS: [&str; 9] = [
    "AXRow",
    "AXCell",
    "AXList",
    "AXGroup",
    "AXScrollArea",
    "AXSplitGroup",
    "AXLayoutArea",
    "AXLayoutItem",
    "AXColumn",
];

/// `ModelImage.fitting`: a screenshot no wider than `max_width` and at most 1568 pixels on its long edge.
#[derive(Debug, Clone, PartialEq)]
pub struct FittedImage {
    pub data: Vec<u8>,
    pub mime_type: String,
    pub size: CgSize,
    pub source_width: f64,
}

pub struct ModelImage;

impl ModelImage {
    pub const MAX_LONG_EDGE: f64 = 1568.0;

    pub fn fitting(codec: &dyn ImageCodec, data: &[u8], mime_type: &str, max_width: Option<f64>) -> FittedImage {
        let unchanged = |size: CgSize, source_width: f64| FittedImage {
            data: data.to_vec(),
            mime_type: mime_type.to_owned(),
            size,
            source_width,
        };
        let Some(image) = codec.decode(data) else { return unchanged(CgSize::default(), 0.0) };
        let source = CgSize::new(f64::from(image.width), f64::from(image.height));
        let scale = 1f64
            .min(Self::MAX_LONG_EDGE / source.width.max(source.height))
            .min(max_width.unwrap_or(source.width) / source.width);
        if scale >= 1.0 {
            return unchanged(source, source.width);
        }
        let size = CgSize::new((source.width * scale).round(), (source.height * scale).round());
        let scaled = codec.resize(&image, size.width as u32, size.height as u32);
        match codec.encode_jpeg(&scaled, 0.85) {
            Some(jpeg) => FittedImage { data: jpeg, mime_type: "image/jpeg".into(), size, source_width: source.width },
            None => unchanged(source, source.width),
        }
    }
}

pub struct ScreenCrop;

impl ScreenCrop {
    /// `ScreenCrop.jpeg`: `rect` in window points, scaled to the capture's pixels.
    pub fn jpeg(codec: &dyn ImageCodec, data: &[u8], rect: CgRect, window_size: CgSize) -> Option<Vec<u8>> {
        let image = codec.decode(data)?;
        let scale = if window_size.width > 0.0 { f64::from(image.width) / window_size.width } else { 1.0 };
        let pixel =
            CgRect::new(rect.min_x() * scale, rect.min_y() * scale, rect.width() * scale, rect.height() * scale)
                .integral();
        if pixel.width() <= 0.0 || pixel.height() <= 0.0 {
            return None;
        }
        let bounds = CgRect::new(0.0, 0.0, f64::from(image.width), f64::from(image.height));
        let inside = rect::intersection(&pixel, &bounds).filter(|inside| !rect::is_empty(inside))?;
        let cropped = codec.crop(
            &image,
            inside.min_x() as u32,
            inside.min_y() as u32,
            inside.width() as u32,
            inside.height() as u32,
        )?;
        codec.encode_jpeg(&cropped, 0.8)
    }
}

/// `observeWindow`: captures the window, indexes its elements for this run, and describes both to the model.
pub async fn observe_window(
    worker: &dyn ScreenWorker,
    hint: &perry_drivers::models::screen::ScreenTargetHint,
    observations: &AgentObservationStore,
    codec: &dyn ImageCodec,
    run_id: Uuid,
) -> Result<Vec<ModelContentPart>, BrainError> {
    let _observing = crate::maintenance::perf_log::span("observe.begin", "observe.end");
    let captured = cancellable(worker.capture(Some(hint), true)).await?;
    let target = &captured.target;
    let window = CgRect::new(target.x, target.y, target.width, target.height);
    let elements = captured
        .accessibility_snapshot_model
        .as_ref()
        .map(|snapshot| snapshot.elements.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|element| element.sensitivity != AXSensitivity::Secure)
        .filter_map(|element| {
            let detail = captured.element_details.get(&element.stable_id);
            let frame = CgRect::new(element.frame.x, element.frame.y, element.frame.width, element.frame.height);
            let named = !element.label.as_deref().unwrap_or_default().is_empty()
                || detail.is_some_and(|detail| detail.value.is_some());
            let container = UNLABELED_CONTAINERS.contains(&element.raw_role.as_deref().unwrap_or_default());
            (rect::intersects(&frame, &window) && (named || !container))
                .then(|| observed_element(element, target.window_id, detail))
        })
        .collect::<Vec<_>>();
    let index = ElementIndex::new(&elements, &observations.next_id_prefix(run_id));
    let image = ModelImage::fitting(codec, &captured.screenshot_data, &captured.screenshot_mime_type, None);
    let snapshot = Snapshot {
        index: index.clone(),
        window: Some(target.clone()),
        screenshot_data: Some(image.data.clone()),
        window_bounds: Some(window),
        image_size: Some(image.size),
        driver_scale: if window.width() > 0.0 { image.source_width / window.width() } else { 1.0 },
    };
    let entries = index
        .entries
        .iter()
        .map(|entry| {
            let shown = snapshot.image_rect(entry.element.frame);
            let mut fields = vec![
                ("id", JsonValue::string(entry.compact_id.clone())),
                ("role", JsonValue::string(entry.element.role.clone())),
                ("label", JsonValue::string(entry.element.label.clone())),
                ("x", JsonValue::Number(shown.min_x().round())),
                ("y", JsonValue::Number(shown.min_y().round())),
                ("w", JsonValue::Number(shown.width().round())),
                ("h", JsonValue::Number(shown.height().round())),
            ];
            if let Some(value) = &entry.element.value {
                fields.push(("value", JsonValue::string(value.chars().take(200).collect::<String>())));
            }
            JsonValue::object(fields)
        })
        .collect();
    observations.store(snapshot, run_id);
    let mut summary = vec![
        ("app", JsonValue::string(target.bundle_id.clone())),
        ("window", JsonValue::string(target.title.clone())),
        ("onScreen", JsonValue::Bool(target.is_on_screen)),
        (
            "coordinates",
            JsonValue::string(
                "x, y, w, h are pixels in the screenshot below, from its top-left corner; ui and zoom tools take the same pixels",
            ),
        ),
        ("elements", JsonValue::Array(entries)),
    ];
    if !captured.tree_complete {
        summary.push((
            "complete",
            JsonValue::string(
                "no: the window's accessibility tree was cut short, so some controls are missing; use the screenshot",
            ),
        ));
    }
    Ok(vec![
        ModelContentPart::text(JsonValue::object(summary).to_json_string()),
        ModelContentPart::image(image.data, image.mime_type),
    ])
}

fn object_schema(properties: Vec<(&str, JsonValue)>, required: &[&str]) -> JsonValue {
    let mut fields = vec![("type", JsonValue::string("object")), ("properties", JsonValue::object(properties))];
    if !required.is_empty() {
        fields.push(("required", JsonValue::Array(required.iter().map(|key| JsonValue::string(*key)).collect())));
    }
    JsonValue::object(fields)
}

fn typed(kind: &str) -> JsonValue {
    JsonValue::object([("type", JsonValue::string(kind))])
}

fn described(kind: &str, description: &str) -> JsonValue {
    JsonValue::object([("type", JsonValue::string(kind)), ("description", JsonValue::string(description))])
}

fn observing_spec(name: &str, description: &str, schema: JsonValue) -> ToolSpec {
    ToolSpec::new(name, description, schema)
        .surfaces(&[ToolSurface::Talk, ToolSurface::Guide, ToolSurface::Agent])
        .requiring(ModelCapabilities::TOOLS | ModelCapabilities::VISION)
        .read_only(true)
}

fn string_argument<'a>(call: &'a ToolCall, key: &str) -> Option<&'a str> {
    call.arguments.get(key).and_then(JsonValue::as_str)
}

/// `ScreenTools`.
pub struct ScreenTools {
    pub worker: ToolWorkerContext,
    pub skills: Option<Arc<AppSkillLibrary>>,
    pub codec: Arc<dyn ImageCodec>,
    pub clipboard: Arc<dyn Clipboard>,
}

impl ScreenTools {
    pub fn executors(self) -> Vec<Arc<dyn ToolExecutor>> {
        vec![
            Arc::new(ScreenObserve {
                spec: observing_spec(
                    "screen.observe",
                    "Capture a window's accessibility tree and screenshot. Returns compact element ids for draw/act tools.",
                    object_schema(
                        vec![
                            (
                                "bundleID",
                                described(
                                    "string",
                                    "Target app bundle id; defaults to the window captured for this run",
                                ),
                            ),
                            ("windowTitle", typed("string")),
                        ],
                        &[],
                    ),
                ),
                worker: self.worker.clone(),
                skills: self.skills,
                codec: self.codec.clone(),
            }),
            Arc::new(ScreenDesktop {
                spec: observing_spec(
                    "screen.desktop",
                    "Screenshot the selected window. Returns the image plus its window identity.",
                    object_schema(vec![], &[]),
                ),
                worker: self.worker.clone(),
            }),
            Arc::new(ScreenZoom {
                spec: observing_spec(
                    "screen.zoom",
                    "Capture a window, cropped to a rect (x, y, w, h in the same screenshot pixels screen.observe reports).",
                    object_schema(
                        vec![
                            ("bundleID", typed("string")),
                            ("x", typed("number")),
                            ("y", typed("number")),
                            ("w", typed("number")),
                            ("h", typed("number")),
                        ],
                        &["x", "y", "w", "h"],
                    ),
                ),
                worker: self.worker,
                codec: self.codec,
            }),
            Arc::new(ClipboardRead {
                spec: ToolSpec::new("clipboard.read", "Read the current clipboard text.", object_schema(vec![], &[]))
                    .surfaces(&[ToolSurface::Talk, ToolSurface::Guide, ToolSurface::Agent])
                    .read_only(true),
                clipboard: self.clipboard,
            }),
        ]
    }
}

struct ScreenObserve {
    spec: ToolSpec,
    worker: ToolWorkerContext,
    skills: Option<Arc<AppSkillLibrary>>,
    codec: Arc<dyn ImageCodec>,
}

#[async_trait]
impl ToolExecutor for ScreenObserve {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, context: ToolContext) -> Result<ToolResult, BrainError> {
        let bundle_id = string_argument(&call, "bundleID");
        let observations = self.worker.observations.clone();
        let hint = observations
            .prepare_capture(context.run_id, bundle_id, string_argument(&call, "windowTitle"))
            .map_err(crate::agent::worker_lease::worker_error)?;
        let resources = application_resources(bundle_id);
        let codec = self.codec.clone();
        let skills = self.skills.clone();
        self.worker
            .with_worker(context.run_id, resources, |worker| async move {
                let mut content =
                    observe_window(worker.as_ref(), &hint, &observations, codec.as_ref(), context.run_id).await?;
                if context.surface == ToolSurface::Agent {
                    let bundle = observations.snapshot(context.run_id).and_then(|snapshot| snapshot.window);
                    if let Some(skill) = skills.and_then(|skills| {
                        skills.prompt_context(bundle.as_ref().map(|window| window.bundle_id.as_str()))
                    }) {
                        content.push(ModelContentPart::text(skill));
                    }
                }
                Ok(ToolResult::new(call.id.clone(), content, false))
            })
            .await
    }
}

struct ScreenDesktop {
    spec: ToolSpec,
    worker: ToolWorkerContext,
}

#[async_trait]
impl ToolExecutor for ScreenDesktop {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, context: ToolContext) -> Result<ToolResult, BrainError> {
        let observations = self.worker.observations.clone();
        let hint = observations
            .prepare_capture(context.run_id, None, None)
            .map_err(crate::agent::worker_lease::worker_error)?;
        self.worker
            .with_worker(context.run_id, BTreeSet::new(), |worker| async move {
                let captured = cancellable(worker.capture(Some(&hint), true)).await?;
                observations.set_target(captured.target.hint(), context.run_id);
                Ok(ToolResult::new(
                    call.id.clone(),
                    vec![
                        ModelContentPart::text(format!("{} — {}", captured.target.bundle_id, captured.target.title)),
                        ModelContentPart::image(captured.screenshot_data, captured.screenshot_mime_type),
                    ],
                    false,
                ))
            })
            .await
    }
}

struct ScreenZoom {
    spec: ToolSpec,
    worker: ToolWorkerContext,
    codec: Arc<dyn ImageCodec>,
}

fn swift_number(value: f64) -> String {
    format!("{value:?}")
}

#[async_trait]
impl ToolExecutor for ScreenZoom {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, context: ToolContext) -> Result<ToolResult, BrainError> {
        let number = |key: &str| call.arguments.get(key).and_then(JsonValue::as_f64);
        let (Some(x), Some(y), Some(w), Some(h)) = (number("x"), number("y"), number("w"), number("h")) else {
            return Ok(ToolResult::text(call.id, "screen.zoom: needs positive x, y, w, h", true));
        };
        if w <= 0.0 || h <= 0.0 {
            return Ok(ToolResult::text(call.id, "screen.zoom: needs positive x, y, w, h", true));
        }
        let area = CgRect::new(x, y, w, h);
        let bundle_id = string_argument(&call, "bundleID");
        let observations = self.worker.observations.clone();
        let where_ = format!("({},{},{},{})", swift_number(x), swift_number(y), swift_number(w), swift_number(h));
        if let Some(cached) = observations.snapshot(context.run_id)
            && let (Some(shot), Some(window)) = (&cached.screenshot_data, &cached.window)
            && bundle_id.is_none_or(|id| id.to_lowercase() == window.bundle_id.to_lowercase())
            && let Some(data) = ScreenCrop::jpeg(
                self.codec.as_ref(),
                shot,
                area,
                cached.image_size.unwrap_or(CgSize::new(window.width, window.height)),
            )
        {
            return Ok(ToolResult::new(
                call.id,
                vec![
                    ModelContentPart::text(format!(
                        "{} — {} @ {where_} [cached capture]",
                        window.bundle_id, window.title
                    )),
                    ModelContentPart::image(data, "image/jpeg"),
                ],
                false,
            ));
        }
        let hint = observations
            .prepare_capture(context.run_id, bundle_id, None)
            .map_err(crate::agent::worker_lease::worker_error)?;
        let codec = self.codec.clone();
        self.worker
            .with_worker(context.run_id, application_resources(bundle_id), |worker| async move {
                let captured = cancellable(worker.capture(Some(&hint), true)).await?;
                observations.set_target(captured.target.hint(), context.run_id);
                let image = ModelImage::fitting(
                    codec.as_ref(),
                    &captured.screenshot_data,
                    &captured.screenshot_mime_type,
                    None,
                );
                let Some(data) = ScreenCrop::jpeg(codec.as_ref(), &image.data, area, image.size) else {
                    return Ok(ToolResult::text(call.id.clone(), "screen.zoom: could not crop capture", true));
                };
                Ok(ToolResult::new(
                    call.id.clone(),
                    vec![
                        ModelContentPart::text(format!(
                            "{} — {} @ {where_}",
                            captured.target.bundle_id, captured.target.title
                        )),
                        ModelContentPart::image(data, "image/jpeg"),
                    ],
                    false,
                ))
            })
            .await
    }
}

struct ClipboardRead {
    spec: ToolSpec,
    clipboard: Arc<dyn Clipboard>,
}

#[async_trait]
impl ToolExecutor for ClipboardRead {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        let text = self.clipboard.get_text().unwrap_or_else(|| "(clipboard has no text)".into());
        Ok(ToolResult::text(call.id, text, false))
    }
}
