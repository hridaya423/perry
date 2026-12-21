//! `DrawTools`: point, ring, arrow, underline, caption, path and clear, which
//! mark the screen through the `overlay` slice. Coordinates are screen points
//! with a top-left origin, so marks need no AppKit flip.

use std::sync::Arc;

use async_trait::async_trait;
use perry_brain::error::BrainError;
use perry_brain::geometry::{CgPoint, CgRect};
use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ModelCapabilities, ToolCall, ToolSpec};
use perry_brain::talk::inline_markup_parser::{DrawCommand, DrawVerb};
use perry_brain::talk::talk_prompt::ElementIndex;
use perry_brain::tools::tool_host::{ToolContext, ToolExecutor, ToolResult};
use perry_overlay::state::{ExternalCursor, GuidanceKind, GuidanceOverlay, GuidanceStyle, OverlayState};
use perry_platform::geometry::{Point, Rect};
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use crate::agent::observations::{AgentObservationStore, rect};

const ACCENT: &str = "#9CCBB6";
const GHOST_CURSOR: Uuid = Uuid::from_u128(0xA6E11C7E_0000_4A00_9E00_000000000007);

/// A change to the overlay that a tool asks the main actor to make.
#[derive(Debug, Clone, PartialEq)]
pub enum OverlayEdit {
    Append(GuidanceOverlay),
    Clear,
    /// `AgentGhostCursor.track`: where the agent is acting, and why.
    GhostCursor {
        point: Point,
        label: Option<String>,
    },
}

/// Where tools send overlay edits; the main actor applies them in order with [`apply`].
pub type OverlaySink = UnboundedSender<OverlayEdit>;

pub fn apply(overlay: &mut OverlayState, edit: OverlayEdit) {
    match edit {
        OverlayEdit::Append(mark) => overlay.guidance_overlays.push(mark),
        OverlayEdit::Clear => overlay.guidance_overlays.clear(),
        OverlayEdit::GhostCursor { point, label } => {
            let mut cursor =
                overlay.external_cursors.iter().find(|cursor| cursor.id == GHOST_CURSOR).cloned().unwrap_or(
                    ExternalCursor {
                        id: GHOST_CURSOR,
                        location: point,
                        caption: None,
                        accent_hex: Some(ACCENT.into()),
                    },
                );
            cursor.location = point;
            cursor.caption = label;
            overlay.external_cursors.retain(|cursor| cursor.id != GHOST_CURSOR);
            overlay.external_cursors.push(cursor);
        }
    }
}

/// `PerryCursorState.apply(_ command: DrawCommand)`.
pub fn apply_command(overlay: &mut OverlayState, command: &DrawCommand) {
    if command.verb == DrawVerb::Clear {
        overlay.guidance_overlays.clear();
    } else if let Some(frame) = command.frame {
        overlay.guidance_overlays.push(overlay_for(
            command.verb,
            frame,
            command.label.as_deref(),
            15.0,
            &command.nearby_frames,
        ));
    }
}

/// `ElementIndex.controlFrames(near:)`: small controls around `area` that a mark should not cover.
pub fn control_frames(index: &ElementIndex, area: CgRect) -> Vec<CgRect> {
    let around = rect::inset(&area, -160.0, -100.0);
    let center = rect::mid(&area);
    index
        .entries
        .iter()
        .map(|entry| entry.element.frame)
        .filter(|frame| {
            *frame != area
                && rect::intersects(frame, &around)
                && !frame.contains(center)
                && frame.width() * frame.height() < 40_000.0
        })
        .collect()
}

fn to_rect(rect: CgRect) -> Rect {
    Rect::new(rect.min_x(), rect.min_y(), rect.width(), rect.height())
}

fn style(line_width: f64, fill_opacity: f64, caption: Option<&str>) -> GuidanceStyle {
    GuidanceStyle {
        accent_hex: Some(ACCENT.into()),
        line_width: line_width.clamp(1.0, 48.0),
        fill_opacity: fill_opacity.clamp(0.0, 0.65),
        caption: caption.map(perry_core::text::trim).filter(|caption| !caption.is_empty()).map(str::to_owned),
    }
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

fn mark(
    kind: GuidanceKind,
    points: Vec<Point>,
    area: Option<Rect>,
    style: GuidanceStyle,
    duration: f64,
) -> GuidanceOverlay {
    GuidanceOverlay {
        id: Uuid::new_v4(),
        kind,
        points,
        rect: area,
        style,
        duration: duration.clamp(0.2, 60.0),
        created_at: now(),
        nearby_controls: None,
    }
}

/// `PerryGuidanceOverlay.scribble`.
pub fn scribble(points: Vec<Point>, line_width: f64, caption: Option<&str>, duration: f64) -> GuidanceOverlay {
    mark(GuidanceKind::Scribble, points, None, style(line_width, 0.0, caption), duration)
}

/// `pointMark(center:)`: a lead-in stroke from below left into a small circle.
pub fn point_mark(center: Point, caption: Option<&str>, duration: f64) -> GuidanceOverlay {
    let radius = 13.0;
    let start = -std::f64::consts::PI * 0.75;
    let mut points = vec![
        Point::new(center.x - 34.0, center.y + 48.0),
        Point::new(center.x + radius * start.cos(), center.y - radius * start.sin()),
    ];
    for i in 1..=16 {
        let theta = start + f64::from(i) / 16.0 * 2.0 * std::f64::consts::PI;
        points.push(Point::new(center.x + radius * theta.cos(), center.y - radius * theta.sin()));
    }
    scribble(points, 4.5, caption, duration)
}

/// `arrowMark(to:)`: an arrow from below that points up at the bottom edge.
pub fn arrow_mark(area: Rect, caption: Option<&str>, duration: f64) -> GuidanceOverlay {
    let tip = Point::new((area.min_x() + area.max_x()) / 2.0, area.max_y() + 4.0);
    let tail = Point::new(tip.x, area.max_y() + 40.0);
    scribble(
        vec![tail, tip, Point::new(tip.x - 6.5, tip.y + 12.0), tip, Point::new(tip.x + 6.5, tip.y + 12.0)],
        5.0,
        caption,
        duration,
    )
}

/// `underlineMark(below:)`.
pub fn underline_mark(area: Rect, caption: Option<&str>, duration: f64) -> GuidanceOverlay {
    scribble(
        vec![Point::new(area.min_x(), area.max_y() + 4.0), Point::new(area.max_x(), area.max_y() + 4.0)],
        4.0,
        caption,
        duration,
    )
}

/// `ringMark(around:)`: an ellipse 8 points outside the rectangle.
pub fn ring_mark(area: Rect, caption: Option<&str>, duration: f64) -> GuidanceOverlay {
    let padded =
        Rect::new(area.min_x() - 8.0, area.min_y() - 8.0, (area.width).abs() + 16.0, (area.height).abs() + 16.0);
    mark(GuidanceKind::Ellipse, Vec::new(), Some(padded), style(4.0, 0.05, caption), duration)
}

/// `DrawVerb.overlay(axRect:label:duration:near:)`.
pub fn overlay_for(
    verb: DrawVerb,
    area: CgRect,
    label: Option<&str>,
    duration: f64,
    near: &[CgRect],
) -> GuidanceOverlay {
    let target = to_rect(area);
    let mut overlay = match verb {
        DrawVerb::Point => {
            let center = rect::mid(&area);
            point_mark(Point::new(center.x, center.y), label, duration)
        }
        DrawVerb::Arrow => arrow_mark(target, label, duration),
        DrawVerb::Underline => underline_mark(target, label, duration),
        DrawVerb::Ring | DrawVerb::Caption | DrawVerb::Clear => ring_mark(target, label, duration),
    };
    overlay.nearby_controls = Some(near.iter().copied().map(to_rect).collect());
    overlay
}

pub struct DrawTools {
    pub overlay: OverlaySink,
    pub observations: Arc<AgentObservationStore>,
}

fn number_property(description: Option<&str>) -> JsonValue {
    match description {
        Some(text) => {
            JsonValue::object([("type", JsonValue::string("number")), ("description", JsonValue::string(text))])
        }
        None => JsonValue::object([("type", JsonValue::string("number"))]),
    }
}

impl DrawTools {
    pub fn executors(self) -> Vec<Arc<dyn ToolExecutor>> {
        let mut executors: Vec<Arc<dyn ToolExecutor>> =
            [DrawVerb::Point, DrawVerb::Ring, DrawVerb::Arrow, DrawVerb::Underline, DrawVerb::Caption]
                .into_iter()
                .map(|verb| {
                    Arc::new(DrawVerbExecutor {
                        spec: verb_spec(verb),
                        verb,
                        overlay: self.overlay.clone(),
                        observations: self.observations.clone(),
                    }) as Arc<dyn ToolExecutor>
                })
                .collect();
        executors.push(Arc::new(PathDraw {
            spec: path_spec(),
            overlay: self.overlay.clone(),
            observations: self.observations,
        }));
        executors.push(Arc::new(ClearDraw {
            spec: ToolSpec::new(
                "clear",
                "Clear all drawn marks.",
                JsonValue::object([("type", JsonValue::string("object")), ("properties", JsonValue::empty_object())]),
            ),
            overlay: self.overlay,
        }));
        executors
    }
}

fn verb_spec(verb: DrawVerb) -> ToolSpec {
    let schema = JsonValue::object([
        ("type", JsonValue::string("object")),
        (
            "properties",
            JsonValue::object([
                (
                    "elementID",
                    JsonValue::object([
                        ("type", JsonValue::string("string")),
                        ("description", JsonValue::string("Compact element id from screen.observe, like e12")),
                    ]),
                ),
                (
                    "x",
                    number_property(Some(
                        "Pixels in the latest screen.observe screenshot, from its top-left corner; used when elementID is absent",
                    )),
                ),
                ("y", number_property(None)),
                ("label", JsonValue::object([("type", JsonValue::string("string"))])),
                ("duration", number_property(Some("Seconds the mark stays visible (default 15)"))),
            ]),
        ),
    ]);
    ToolSpec::new(
        verb.raw_value(),
        format!(
            "Draw a {} mark on an element (compact id like e12) or at x, y pixels in the latest screen.observe screenshot.",
            verb.raw_value()
        ),
        schema,
    )
    .requiring(ModelCapabilities::TOOLS | ModelCapabilities::VISION)
}

fn path_spec() -> ToolSpec {
    let point = JsonValue::object([
        ("type", JsonValue::string("object")),
        ("properties", JsonValue::object([("x", number_property(None)), ("y", number_property(None))])),
        ("required", JsonValue::Array(vec![JsonValue::string("x"), JsonValue::string("y")])),
    ]);
    let schema = JsonValue::object([
        ("type", JsonValue::string("object")),
        (
            "properties",
            JsonValue::object([
                ("points", JsonValue::object([("type", JsonValue::string("array")), ("items", point)])),
                ("label", JsonValue::object([("type", JsonValue::string("string"))])),
                ("duration", number_property(None)),
            ]),
        ),
        ("required", JsonValue::Array(vec![JsonValue::string("points")])),
    ]);
    ToolSpec::new(
        "path",
        "Draw a freehand stroke through points given as pixels in the latest screen.observe screenshot.",
        schema,
    )
    .requiring(ModelCapabilities::TOOLS | ModelCapabilities::VISION)
}

struct DrawVerbExecutor {
    spec: ToolSpec,
    verb: DrawVerb,
    overlay: OverlaySink,
    observations: Arc<AgentObservationStore>,
}

#[async_trait]
impl ToolExecutor for DrawVerbExecutor {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, context: ToolContext) -> Result<ToolResult, BrainError> {
        let arguments = &call.arguments;
        let name = self.verb.raw_value();
        let label = arguments.get("label").and_then(JsonValue::as_str);
        let duration = arguments.get("duration").and_then(JsonValue::as_f64).unwrap_or(15.0);
        let (area, nearby) = if let Some(element_id) = arguments.get("elementID").and_then(JsonValue::as_str) {
            let Some(element) = self.observations.resolve_element(element_id, context.run_id) else {
                return Ok(ToolResult::text(
                    call.id,
                    format!("{name}: element {element_id} is stale or unknown — run screen.observe again"),
                    true,
                ));
            };
            let nearby = self
                .observations
                .snapshot(context.run_id)
                .map(|snapshot| control_frames(&snapshot.index, element.frame))
                .unwrap_or_default();
            (element.frame, nearby)
        } else if let (Some(x), Some(y)) =
            (arguments.get("x").and_then(JsonValue::as_f64), arguments.get("y").and_then(JsonValue::as_f64))
        {
            let point = self.observations.screen_point(CgPoint::new(x, y), context.run_id);
            (CgRect::new(point.x - 12.0, point.y - 12.0, 24.0, 24.0), Vec::new())
        } else {
            return Ok(ToolResult::text(call.id, format!("{name}: needs elementID or x/y"), true));
        };
        let _ = self.overlay.send(OverlayEdit::Append(overlay_for(self.verb, area, label, duration, &nearby)));
        Ok(ToolResult::text(call.id, format!("drew {name}"), false))
    }
}

struct PathDraw {
    spec: ToolSpec,
    overlay: OverlaySink,
    observations: Arc<AgentObservationStore>,
}

#[async_trait]
impl ToolExecutor for PathDraw {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, context: ToolContext) -> Result<ToolResult, BrainError> {
        let points: Vec<Point> = call
            .arguments
            .get("points")
            .and_then(JsonValue::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| {
                        let x = value.get("x").and_then(JsonValue::as_f64)?;
                        let y = value.get("y").and_then(JsonValue::as_f64)?;
                        let point = self.observations.screen_point(CgPoint::new(x, y), context.run_id);
                        Some(Point::new(point.x, point.y))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if points.len() < 2 {
            return Ok(ToolResult::text(call.id, "path: needs at least 2 points", true));
        }
        let count = points.len();
        let stroke = scribble(
            points,
            4.0,
            call.arguments.get("label").and_then(JsonValue::as_str),
            call.arguments.get("duration").and_then(JsonValue::as_f64).unwrap_or(15.0),
        );
        let _ = self.overlay.send(OverlayEdit::Append(stroke));
        Ok(ToolResult::text(call.id, format!("drew path ({count} points)"), false))
    }
}

struct ClearDraw {
    spec: ToolSpec,
    overlay: OverlaySink,
}

#[async_trait]
impl ToolExecutor for ClearDraw {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    async fn run(&self, call: ToolCall, _context: ToolContext) -> Result<ToolResult, BrainError> {
        let _ = self.overlay.send(OverlayEdit::Clear);
        Ok(ToolResult::text(call.id, "cleared", false))
    }
}
