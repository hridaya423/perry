//! The guide glow, ink marks and the circle-to-ask selection
//! (`Packages/PerryOverlay/Sources/PerryOverlay/InkLayer.swift`).

use perry_platform::geometry::{Point, Rect, Size};
use perry_platform::overlay::{LineCap, Rgba};

use crate::character::{self, Rig};
use crate::ink_stroke;
use crate::state::{GuidanceKind, GuidanceOverlay};
use crate::theme::motion::{AMBIENT_PULSE, Animation, repeat_autoreverse};
use crate::theme::paint::{Canvas, Join, Path};
use crate::theme::{colors, rect, with_opacity};

/// `PerryControlGlowView`'s pulse: `ambientPulse.repeatCount(4, autoreverses: true)`
/// from 0 to 1, starting when the glow appears. Returns the pulse value and
/// whether it still runs.
pub fn glow_pulse(elapsed: f64, reduce_motion: bool) -> (f64, bool) {
    if reduce_motion {
        return (1.0, false);
    }
    repeat_autoreverse(AMBIENT_PULSE, 4, elapsed)
}

/// The glow's opacity by depth into the frame, in points, before the pulse
/// opacity. Swift's code reads five strokes 5 to 1 points wide at 0.55,
/// 0.32, 0.20, 0.13 and 0.08; the Mac's rendering
/// (`docs/port/ui-reference/overlay.guide-highlight.png`, about one pixel per
/// point, measured over light background on three edges) is one smooth
/// decay: about 0.65 at 3 points, 0.4 at 8, 0.3 at 11, 0.27 to 15, 0.15 at
/// 17 and gone by 25. The glow is drawn as one-point rings along this curve.
pub const GLOW_PROFILE: [(f64, f64); 9] = [
    (0.0, 0.67),
    (3.0, 0.67),
    (5.0, 0.60),
    (8.0, 0.45),
    (11.0, 0.33),
    (15.0, 0.28),
    (18.0, 0.14),
    (24.0, 0.04),
    (26.0, 0.0),
];

/// `GLOW_PROFILE` at `depth`, linear between its points.
pub fn glow_opacity_at(depth: f64) -> f64 {
    let pairs = GLOW_PROFILE.windows(2);
    for pair in pairs {
        let ((d0, a0), (d1, a1)) = (pair[0], pair[1]);
        if depth <= d1 {
            return a0 + (a1 - a0) * ((depth - d0) / (d1 - d0)).clamp(0.0, 1.0);
        }
    }
    0.0
}

/// `PerryControlGlowView` (`InkLayer.swift:183-223`) filling `frame`.
pub fn draw_control_glow(canvas: &mut Canvas, frame: Rect, color: Rgba, pulse: f64, reduce_motion: bool) {
    let frame = Rect::new(frame.x, frame.y, frame.width.max(1.0), frame.height.max(1.0));
    let radius = (frame.width.min(frame.height) * 0.05).clamp(10.0, 30.0);
    let blur = if reduce_motion { 0.2 } else { 0.9 + (0.45 - 0.9) * pulse };
    let opacity = if reduce_motion { 0.82 } else { 0.68 + (0.92 - 0.68) * pulse };
    canvas.with_opacity(opacity, |canvas| {
        let depth = GLOW_PROFILE[GLOW_PROFILE.len() - 1].0 as usize;
        for ring in 0..depth {
            let inset = ring as f64;
            let corner = (radius - inset * 0.35).max(2.0);
            let ring_opacity = glow_opacity_at(inset + 0.5);
            border(canvas, frame, inset, corner, 1.0, with_opacity(color, ring_opacity), blur);
        }
        border(canvas, frame, 0.0, radius, 1.4, with_opacity(color, 0.78), blur);
    });
}

/// `RoundedRectangle(cornerRadius:style: .continuous).inset(by:).strokeBorder(lineWidth:)`:
/// the inset and half the line width come off the rect and the corner radius alike.
fn border(canvas: &mut Canvas, frame: Rect, inset: f64, corner: f64, line_width: f64, color: Rgba, blur: f64) {
    let shrink = inset + line_width / 2.0;
    let r = rect::inset(frame, shrink, shrink);
    if r.width <= 0.0 || r.height <= 0.0 {
        return;
    }
    let path = Path::continuous_rounded_rect(r, (corner - shrink).max(0.0));
    let outline = path.stroked(line_width, LineCap::Butt, Join::Miter, 3.0);
    canvas.shadow(&outline, color, blur, Point::default());
}

/// The draw-on progress of a mark `elapsed` seconds after it appeared, and
/// whether it is still drawing (`InkLayer.swift:151-176`, `:257-263`, `:436-442`).
pub fn draw_progress(overlay: &GuidanceOverlay, elapsed: f64, reduce_motion: bool) -> (f64, bool) {
    if reduce_motion {
        return (1.0, false);
    }
    let animation = match overlay.kind {
        GuidanceKind::Scribble => Animation::ease_in_out((overlay.duration * 0.20).clamp(0.35, 1.2)),
        GuidanceKind::Rectangle | GuidanceKind::Ellipse => {
            Animation::ease_out((overlay.duration * 0.22).clamp(0.38, 0.95))
        }
    };
    let Animation::Timing { curve, duration, .. } = animation else { unreachable!("draw-on is a timing curve") };
    (curve.value(elapsed / duration), elapsed < duration)
}

/// A working-mood character riding the pen tip, with its glow.
fn draw_pen(canvas: &mut Canvas, tip: Point, color: Rgba, size: f64) {
    let body_tip = character::body::TIP;
    let body = character::body::unit_path();
    let silhouette = body.transformed(
        &crate::theme::paint::Affine::scale(size, size)
            .then(crate::theme::paint::Affine::translate(tip.x - body_tip.x * size, tip.y - body_tip.y * size)),
    );
    canvas.shadow(&silhouette, with_opacity(color, 0.65), 6.0, Point::default());
    canvas.fill(silhouette.stroked(0.07 * size, LineCap::Butt, Join::Round, 3.0), colors::CARBON);
    canvas.fill(silhouette, colors::ACCENT);
}

/// One guidance mark in local coordinates, at draw-on `progress`.
/// `pen` is the riding character's rig while the mark still draws.
pub fn draw_mark(
    canvas: &mut Canvas,
    overlay: &GuidanceOverlay,
    frame: Rect,
    progress: f64,
    pen: Option<&Rig>,
    reduce_motion: bool,
) {
    let color = crate::theme::accent_color(overlay.style.accent_hex.as_deref());
    let line_width = overlay.style.line_width;
    match overlay.kind {
        GuidanceKind::Scribble => {
            let local: Vec<Point> =
                overlay.points.iter().map(|p| crate::companion_follower::space::local_point(*p, frame)).collect();
            let samples = ink_stroke::sampled(&local, ink_stroke::DEFAULT_STEP, 0.0, 0);
            let widths = ink_stroke::widths(samples.len(), line_width, 0);
            let shape = ink_stroke::stroke_shape(&samples, &widths, progress);
            let (glow, radius) = if reduce_motion { (0.30, 2.0) } else { (0.68, 7.0) };
            canvas.shadow(&shape, with_opacity(color, glow), radius, Point::default());
            canvas.fill(shape, color);
            if let (Some(_), Some(tip)) = (pen, ink_stroke::point_on(&samples, progress))
                && !reduce_motion
                && progress < 0.995
            {
                draw_pen(canvas, tip, color, 24.0);
            }
        }
        GuidanceKind::Rectangle | GuidanceKind::Ellipse => {
            let Some(screen_rect) = overlay.rect.map(rect::standardized) else { return };
            let local = crate::companion_follower::space::local_rect(screen_rect, frame);
            let ellipse = overlay.kind == GuidanceKind::Ellipse;
            let ink_rect = rect::inset(Rect::new(local.x, local.y, local.width, local.height), line_width, line_width);
            let samples = if ellipse { ink_stroke::ellipse(ink_rect, 32, 1) } else { ink_stroke::rectangle(ink_rect) };
            let widths = vec![line_width; samples.len()];
            let fill_shape = if ellipse { Path::ellipse(local) } else { Path::rect(local) };
            canvas.fill(fill_shape, with_opacity(color, overlay.style.fill_opacity * progress));
            let shape = ink_stroke::stroke_shape(&samples, &widths, progress);
            let (glow, radius) = if reduce_motion { (0.30, 2.0) } else { (0.70, 9.0) };
            canvas.shadow(&shape, with_opacity(color, glow), radius, Point::default());
            canvas.fill(shape, color);
            if pen.is_some()
                && !reduce_motion
                && progress < 0.995
                && let Some(tip) = ink_stroke::point_on(&samples, progress)
            {
                draw_pen(canvas, tip, color, 24.0);
            }
        }
    }
}

/// `PerryFadingTrailView` (`InkLayer.swift:267-331`): the circle-to-ask drag
/// trail, in bands of three points that fade in towards the newest.
pub fn draw_selection_trail(canvas: &mut Canvas, points: &[Point], dimmed: bool, reduce_motion: bool) {
    if points.len() < 2 {
        return;
    }
    let overall = if dimmed { 0.35 } else { 1.0 };
    let color = colors::SELECTION;
    canvas.with_opacity(overall, |canvas| {
        for range in band_ranges(points.len()) {
            let progress = {
                let mid = (range.start + range.end - 1) as f64 / 2.0;
                (mid / (points.len() - 1) as f64).clamp(0.0, 1.0)
            };
            let opacity = (0.08 + (0.95 - 0.08) * progress) * overall;
            let width = 2.2 + (5.0 - 2.2) * progress;
            let outline = smooth_path(&points[range]).stroked(width, LineCap::Round, Join::Round, 3.0);
            let (glow, radius) =
                if reduce_motion { (opacity * 0.15, 1.5) } else { (opacity * 0.55, 2.5 + 4.5 * progress) };
            canvas.shadow(&outline, with_opacity(color, glow), radius, Point::default());
            canvas.fill(outline, with_opacity(color, opacity));
        }
        if let Some(last) = points.last()
            && overall > 0.5
        {
            let dot = Path::ellipse(rect::from_center(*last, Size::new(8.0, 8.0)));
            canvas.shadow(&dot, with_opacity(color, 0.75 * overall), 5.0, Point::default());
            canvas.fill(dot, with_opacity(color, 0.95 * overall));
        }
    });
}

fn band_ranges(count: usize) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    while start < count - 1 {
        let end = count.min(start + 3 + 1);
        ranges.push(start..end);
        if end >= count {
            break;
        }
        start = end - 1;
    }
    ranges
}

/// `PerrySmoothScribblePath`: quadratic curves through the midpoints.
fn smooth_path(points: &[Point]) -> Path {
    let mut path = Path::new();
    let Some(first) = points.first() else { return path };
    path.move_to(*first);
    if points.len() <= 2 {
        if let Some(last) = points.last() {
            path.line_to(*last);
        }
        return path;
    }
    for index in 1..points.len() {
        let current = points[index];
        if index < points.len() - 1 {
            let next = points[index + 1];
            path.quad_to(current, Point::new((current.x + next.x) / 2.0, (current.y + next.y) / 2.0));
        } else {
            path.quad_to(current, current);
        }
    }
    path
}

/// The selection's snapped rectangle and its label chip
/// (`InkLayer.swift:86-116`). Swift positions the chip inside the highlight's
/// own frame, so it lands one rect origin away from the rect; here it sits
/// centred 14 points above the rect, as intended.
pub fn draw_snapped_highlight(
    canvas: &mut Canvas,
    local: Rect,
    label: Option<&str>,
    measure: crate::caption_layer::MeasureText,
) {
    let frame = Rect::new(local.x, local.y, local.width.max(1.0), local.height.max(1.0));
    let color = colors::SELECTION;
    let shape = Path::continuous_rounded_rect(frame, 10.0);
    canvas.fill(shape.clone(), with_opacity(color, 0.10));
    let outline = shape.stroked(2.4, LineCap::Butt, Join::Miter, 3.0);
    canvas.shadow(&outline, with_opacity(color, 0.55), 8.0, Point::default());
    canvas.fill(outline, with_opacity(color, 0.92));
    if let Some(label) = label.map(str::trim).filter(|l| !l.is_empty()) {
        label_chip(canvas, label, snapped_label_center(frame), measure);
    }
}

/// `snapped_label_center`: where the selection label's centre goes.
pub fn snapped_label_center(local: Rect) -> Point {
    Point::new(local.mid_x(), (local.min_y() - 14.0).max(14.0))
}

/// 11-point semibold white text on a black 0.72 capsule, padding 8 by 4.
fn label_chip(canvas: &mut Canvas, label: &str, center: Point, measure: crate::caption_layer::MeasureText) {
    let block =
        crate::caption_layer::layout_text(label, 11.0, crate::caption_layer::SEMIBOLD, f64::INFINITY, 1, measure);
    let chip = rect::from_center(center, Size::new(block.size.width + 16.0, block.size.height + 8.0));
    canvas.fill(Path::capsule(chip), colors::LABEL_BACKGROUND);
    crate::caption_layer::draw_text(
        canvas,
        &block,
        Point::new(chip.x + 8.0, chip.y + 4.0),
        11.0,
        crate::caption_layer::SEMIBOLD,
        colors::LABEL_FOREGROUND,
    );
}
