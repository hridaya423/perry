//! Captions: their estimated size, where each goes (`CaptionLayout`), and
//! how a caption bubble and the task bubble are drawn
//! (`Packages/PerryOverlay/Sources/PerryOverlay/CaptionLayer.swift`).

use std::collections::BTreeMap;

use perry_platform::displays::Display;
use perry_platform::geometry::{Point, Rect, Size};
use perry_platform::overlay::LineCap;
use uuid::Uuid;

use crate::caption_placer;
use crate::companion_follower::space;
use crate::state::OverlayState;
use crate::theme::paint::{Canvas, Join, Path};
use crate::theme::{colors, rect, with_opacity};

/// Measures one line of text: `(text, point size, weight) -> width` in points.
pub type MeasureText<'a> = &'a dyn Fn(&str, f64, u16) -> f64;

/// The Swift code's own text-width guess, 6.6 points per character at 11
/// points (`CaptionLayer.swift:24`). The shell passes real font metrics.
pub fn estimated_width(text: &str, size: f64, _weight: u16) -> f64 {
    text.chars().count() as f64 * 6.6 * size / 11.0
}

/// SF Pro's line height and ascent per point of size (ascender 1950,
/// descender 494, units per em 2048).
pub const LINE_HEIGHT: f64 = 2444.0 / 2048.0;
pub const ASCENT: f64 = 1950.0 / 2048.0;
pub const SEMIBOLD: u16 = 600;

/// `estimatedCaptionBubbleSize(for:)` (`CaptionLayer.swift:20-33`).
pub fn estimated_caption_bubble_size(caption: &str) -> Size {
    let trimmed = caption.trim();
    if trimmed.is_empty() {
        return Size::new(72.0, 28.0);
    }
    let raw_width = trimmed.chars().count() as f64 * 6.6 + 18.0;
    let width = raw_width.clamp(72.0, 340.0);
    let line_count = ((raw_width / 340.0).ceil() as i64).max(1);
    Size::new(width, line_count.min(5) as f64 * 15.0 + 10.0)
}

/// `captionRect(size:beside:avoiding:preferablyAvoiding:screenFrame:)`
/// (`CaptionLayer.swift:35-41`): placed inside the display's visible frame.
pub fn caption_rect(
    size: Size,
    beside: Rect,
    avoiding: &[Rect],
    preferably_avoiding: &[Rect],
    display: &Display,
) -> Rect {
    caption_placer::place(
        size,
        beside,
        avoiding,
        preferably_avoiding,
        space::local_rect(display.visible_frame, display.frame),
        caption_placer::DEFAULT_MARGIN,
        caption_placer::DEFAULT_GAP,
    )
}

/// `CaptionLayout`: the step label's rect, each mark caption's rect, and
/// every rect a further caption must avoid.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CaptionLayout {
    pub step_label: Option<Rect>,
    pub mark_captions: BTreeMap<Uuid, Option<Rect>>,
    pub obstacles: Vec<Rect>,
}

/// `localMarkRects(in:)` (`CaptionLayer.swift:50-54`): marks and the guide
/// glow on this display, in local coordinates, grown by 6 points.
pub fn local_mark_rects(state: &OverlayState, frame: Rect) -> Vec<Rect> {
    state
        .guidance_overlays
        .iter()
        .map(|o| o.screen_bounds())
        .chain(std::iter::once(state.control_glow_rect))
        .flatten()
        .filter(|r| rect::intersects(*r, frame))
        .map(|r| rect::inset(space::local_rect(r, frame), -6.0, -6.0))
        .collect()
}

/// `captionLayout(in:)` (`CaptionLayer.swift:56-81`): the step label first,
/// then each mark's caption, each avoiding the marks and the captions placed before it.
pub fn caption_layout(state: &OverlayState, display: &Display) -> CaptionLayout {
    let frame = display.frame;
    let marks = local_mark_rects(state, frame);
    let mut layout = CaptionLayout::default();
    let mut placed: Vec<Rect> = Vec::new();
    let mut place = |caption: Option<&str>, beside: Option<Rect>, controls: &[Rect]| -> Option<Rect> {
        let caption = caption.map(str::trim).filter(|c| !c.is_empty())?;
        let screen_rect = beside?;
        if !rect::intersects(screen_rect, frame) {
            return None;
        }
        let avoiding: Vec<Rect> = marks.iter().chain(placed.iter()).copied().collect();
        let local_controls: Vec<Rect> = controls.iter().map(|c| space::local_rect(*c, frame)).collect();
        let r = caption_rect(
            estimated_caption_bubble_size(caption),
            space::local_rect(screen_rect, frame),
            &avoiding,
            &local_controls,
            display,
        );
        placed.push(r);
        Some(r)
    };
    if state.control_glow_rect.is_some() {
        layout.step_label = place(state.control_glow_label.as_deref(), state.control_glow_rect, &[]);
    }
    for overlay in &state.guidance_overlays {
        let r = place(
            overlay.style.caption.as_deref(),
            overlay.screen_bounds(),
            overlay.nearby_controls.as_deref().unwrap_or(&[]),
        );
        layout.mark_captions.insert(overlay.id, r);
    }
    layout.obstacles = marks.into_iter().chain(placed).collect();
    layout
}

/// Text broken into lines no wider than `max_width`, at most `limit` lines,
/// the last one ending in "…" when text was cut.
pub fn wrap(text: &str, size: f64, weight: u16, max_width: f64, limit: usize, measure: MeasureText) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let candidate = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if line.is_empty() || measure(&candidate, size, weight) <= max_width {
                line = candidate;
            } else {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            }
        }
        lines.push(line);
    }
    if lines.len() > limit {
        lines.truncate(limit);
        let last = lines.last_mut().expect("limit is at least one line");
        while !last.is_empty() && measure(&format!("{last}…"), size, weight) > max_width {
            last.pop();
        }
        last.push('…');
    }
    lines
}

/// A text block laid out for drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct TextBlock {
    pub lines: Vec<String>,
    pub size: Size,
}

pub fn layout_text(
    text: &str,
    font_size: f64,
    weight: u16,
    max_width: f64,
    limit: usize,
    measure: MeasureText,
) -> TextBlock {
    let lines = wrap(text, font_size, weight, max_width, limit, measure);
    let width = lines.iter().map(|l| measure(l, font_size, weight)).fold(0.0, f64::max).min(max_width);
    let height = lines.len() as f64 * font_size * LINE_HEIGHT;
    TextBlock { lines, size: Size::new(width, height) }
}

pub fn draw_text(
    canvas: &mut Canvas,
    block: &TextBlock,
    top_left: Point,
    font_size: f64,
    weight: u16,
    color: perry_platform::overlay::Rgba,
) {
    for (i, line) in block.lines.iter().enumerate() {
        let baseline = top_left.y + i as f64 * font_size * LINE_HEIGHT + font_size * ASCENT;
        canvas.text(Point::new(top_left.x, baseline), line, font_size, weight, color);
    }
}

/// `PerryCaptionBubble` (`CaptionLayer.swift:84-117`): 11-point semibold
/// rounded black text on a white bubble, padding 9 by 5, radius 7, at most
/// 340 wide and 5 lines, centred on `position`. `opacity` is the caption
/// opacity preference, kept within 0.55...1.
pub fn draw_caption_bubble(
    canvas: &mut Canvas,
    caption: &str,
    position: Point,
    opacity: f64,
    measure: MeasureText,
) -> Rect {
    let opacity = opacity.clamp(0.55, 1.0);
    let block = layout_text(caption, 11.0, SEMIBOLD, 340.0 - 18.0, 5, measure);
    let bubble = rect::from_center(position, Size::new(block.size.width + 18.0, block.size.height + 10.0));
    draw_background(canvas, bubble, opacity);
    draw_text(canvas, &block, Point::new(bubble.x + 9.0, bubble.y + 5.0), 11.0, SEMIBOLD, colors::CAPTION_TEXT);
    bubble
}

/// The task bubble's size (`CaptionLayer.swift:162-175`): 11-point semibold,
/// 3 lines, padding 9 by 5, at most 300 wide.
pub fn task_bubble_size(text: &str, measure: MeasureText) -> (TextBlock, Size) {
    let block = layout_text(text, 11.0, SEMIBOLD, 300.0 - 18.0, 3, measure);
    let size = Size::new(block.size.width + 18.0, block.size.height + 10.0);
    (block, size)
}

pub fn draw_task_bubble(canvas: &mut Canvas, block: &TextBlock, bubble: Rect) {
    draw_background(canvas, bubble, 1.0);
    draw_text(canvas, block, Point::new(bubble.x + 9.0, bubble.y + 5.0), 11.0, SEMIBOLD, colors::CAPTION_TEXT);
}

/// `TaskBubbleLayer.bubbleText` (`CaptionLayer.swift:143-148`).
pub fn task_bubble_text(state: &OverlayState) -> Option<String> {
    state
        .agent_task_bubble_text
        .as_deref()
        .or(state.task_bubble_text.as_deref())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

fn draw_background(canvas: &mut Canvas, bubble: Rect, opacity: f64) {
    let shape = Path::continuous_rounded_rect(bubble, 7.0);
    canvas.shadow(&shape, with_opacity(colors::SHADOW, opacity), 8.0, Point::new(0.0, 2.0));
    canvas.fill(shape, with_opacity(colors::CAPTION_SURFACE, opacity));
    let edge = Path::continuous_rounded_rect(rect::inset(bubble, 0.5, 0.5), 6.5);
    canvas.fill(edge.stroked(1.0, LineCap::Butt, Join::Round, 3.0), colors::CAPTION_EDGE);
}
