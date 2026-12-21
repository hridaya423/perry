//! Paths, transforms and a display-list canvas.
//!
//! The overlay hands surfaces only `Fill`, `Shadow` and `Text` items:
//! strokes are converted to fill outlines here, with SwiftUI's caps and
//! joins, so every surface draws them alike. Contract for surfaces:
//! - `Fill` uses the non-zero winding rule.
//! - `Shadow` draws only the blurred silhouette of `path`, moved by `offset`,
//!   in `color`; `blur` is the Gaussian standard deviation in points, which is
//!   the SwiftUI `radius` of `.shadow` and `.blur`.
//! - `Text.origin` is the left end of the baseline; `weight` is a CSS weight.

use perry_platform::geometry::{Point, Rect};
use perry_platform::overlay::{DisplayItem, DisplayList, LineCap, PathVerb, Rgba};
use tiny_skia::{PathBuilder, PathSegment, Stroke};

use super::rect;
use super::with_opacity;

/// `CGAffineTransform`: `x' = a·x + c·y + tx`, `y' = b·x + d·y + ty`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Affine {
    pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

    pub const fn translate(x: f64, y: f64) -> Self {
        Self { tx: x, ty: y, ..Self::IDENTITY }
    }

    pub const fn scale(x: f64, y: f64) -> Self {
        Self { a: x, d: y, ..Self::IDENTITY }
    }

    pub fn rotate(angle: f64) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self { a: cos, b: sin, c: -sin, d: cos, tx: 0.0, ty: 0.0 }
    }

    /// `self.concatenating(next)`: apply `self`, then `next`.
    pub fn then(self, next: Self) -> Self {
        Self {
            a: self.a * next.a + self.b * next.c,
            b: self.a * next.b + self.b * next.d,
            c: self.c * next.a + self.d * next.c,
            d: self.c * next.b + self.d * next.d,
            tx: self.tx * next.a + self.ty * next.c + next.tx,
            ty: self.tx * next.b + self.ty * next.d + next.ty,
        }
    }

    pub fn apply(&self, p: Point) -> Point {
        Point::new(self.a * p.x + self.c * p.y + self.tx, self.b * p.x + self.d * p.y + self.ty)
    }

    /// The largest factor this transform scales a length by.
    pub fn max_scale(&self) -> f64 {
        (self.a.hypot(self.b)).max(self.c.hypot(self.d))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Path {
    pub verbs: Vec<PathVerb>,
}

/// `0.5523`, the circle constant `PerryBodyShape` uses; SwiftUI's own
/// ellipses use the exact `4/3·(√2 − 1)`.
const KAPPA: f64 = 0.552_284_749_830_793_6;

impl Path {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    pub fn move_to(&mut self, p: Point) {
        self.verbs.push(PathVerb::MoveTo(p));
    }

    pub fn line_to(&mut self, p: Point) {
        self.verbs.push(PathVerb::LineTo(p));
    }

    pub fn quad_to(&mut self, control: Point, to: Point) {
        self.verbs.push(PathVerb::QuadTo(control, to));
    }

    pub fn cubic_to(&mut self, c1: Point, c2: Point, to: Point) {
        self.verbs.push(PathVerb::CubicTo(c1, c2, to));
    }

    pub fn close(&mut self) {
        self.verbs.push(PathVerb::Close);
    }

    pub fn polyline(points: &[Point]) -> Self {
        let mut path = Self::new();
        for (i, p) in points.iter().enumerate() {
            if i == 0 { path.move_to(*p) } else { path.line_to(*p) }
        }
        path
    }

    pub fn polygon(points: &[Point]) -> Self {
        let mut path = Self::polyline(points);
        if !path.is_empty() {
            path.close();
        }
        path
    }

    pub fn rect(r: Rect) -> Self {
        let r = rect::standardized(r);
        Self::polygon(&[
            Point::new(r.min_x(), r.min_y()),
            Point::new(r.max_x(), r.min_y()),
            Point::new(r.max_x(), r.max_y()),
            Point::new(r.min_x(), r.max_y()),
        ])
    }

    /// `Path(ellipseIn:)`: starts at the right-middle point, clockwise in a
    /// top-left (y down) space.
    pub fn ellipse(r: Rect) -> Self {
        let r = rect::standardized(r);
        let (cx, cy, rx, ry) = (r.mid_x(), r.mid_y(), r.width / 2.0, r.height / 2.0);
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        let mut path = Self::new();
        path.move_to(Point::new(cx + rx, cy));
        path.cubic_to(Point::new(cx + rx, cy + ky), Point::new(cx + kx, cy + ry), Point::new(cx, cy + ry));
        path.cubic_to(Point::new(cx - kx, cy + ry), Point::new(cx - rx, cy + ky), Point::new(cx - rx, cy));
        path.cubic_to(Point::new(cx - rx, cy - ky), Point::new(cx - kx, cy - ry), Point::new(cx, cy - ry));
        path.cubic_to(Point::new(cx + kx, cy - ry), Point::new(cx + rx, cy - ky), Point::new(cx + rx, cy));
        path.close();
        path
    }

    /// A rectangle with circular corners of `radius`, limited to half the
    /// shorter side (`.circular` style, and `Capsule`).
    pub fn rounded_rect(r: Rect, radius: f64) -> Self {
        let r = rect::standardized(r);
        let radius = radius.min(r.width / 2.0).min(r.height / 2.0).max(0.0);
        let k = radius * (1.0 - KAPPA);
        let (x0, y0, x1, y1) = (r.min_x(), r.min_y(), r.max_x(), r.max_y());
        let mut path = Self::new();
        path.move_to(Point::new(x0 + radius, y0));
        path.line_to(Point::new(x1 - radius, y0));
        path.cubic_to(Point::new(x1 - k, y0), Point::new(x1, y0 + k), Point::new(x1, y0 + radius));
        path.line_to(Point::new(x1, y1 - radius));
        path.cubic_to(Point::new(x1, y1 - k), Point::new(x1 - k, y1), Point::new(x1 - radius, y1));
        path.line_to(Point::new(x0 + radius, y1));
        path.cubic_to(Point::new(x0 + k, y1), Point::new(x0, y1 - k), Point::new(x0, y1 - radius));
        path.line_to(Point::new(x0, y0 + radius));
        path.cubic_to(Point::new(x0, y0 + k), Point::new(x0 + k, y0), Point::new(x0 + radius, y0));
        path.close();
        path
    }

    pub fn capsule(r: Rect) -> Self {
        let r = rect::standardized(r);
        Self::rounded_rect(r, r.width.min(r.height) / 2.0)
    }

    /// `RoundedRectangle(cornerRadius:style: .continuous)`: Apple's
    /// continuous corner, which starts 1.528665 radii from the corner. When
    /// the side is too short for that, SwiftUI blends towards a circular
    /// corner; this draws the circular corner.
    pub fn continuous_rounded_rect(r: Rect, radius: f64) -> Self {
        let r = rect::standardized(r);
        let limit = r.width.min(r.height) / 2.0;
        if radius <= 0.0 || radius * 1.528_664_83 > limit {
            return Self::rounded_rect(r, radius);
        }
        let (x0, y0, x1, y1) = (r.min_x(), r.min_y(), r.max_x(), r.max_y());
        let p = |x: f64, y: f64| Point::new(x, y);
        let s = radius;
        let mut path = Self::new();
        path.move_to(p(x0 + 1.528_664_83 * s, y0));
        path.line_to(p(x1 - 1.528_664_83 * s, y0));
        path.cubic_to(
            p(x1 - 1.088_492_99 * s, y0),
            p(x1 - 0.868_407_01 * s, y0),
            p(x1 - 0.631_493_99 * s, y0 + 0.074_911 * s),
        );
        path.cubic_to(
            p(x1 - 0.372_824_01 * s, y0 + 0.169_058_99 * s),
            p(x1 - 0.169_058_99 * s, y0 + 0.372_824_01 * s),
            p(x1 - 0.074_911 * s, y0 + 0.631_493_99 * s),
        );
        path.cubic_to(p(x1, y0 + 0.868_407_01 * s), p(x1, y0 + 1.088_492_99 * s), p(x1, y0 + 1.528_664_83 * s));
        path.line_to(p(x1, y1 - 1.528_664_83 * s));
        path.cubic_to(
            p(x1, y1 - 1.088_492_99 * s),
            p(x1, y1 - 0.868_407_01 * s),
            p(x1 - 0.074_911 * s, y1 - 0.631_493_99 * s),
        );
        path.cubic_to(
            p(x1 - 0.169_058_99 * s, y1 - 0.372_824_01 * s),
            p(x1 - 0.372_824_01 * s, y1 - 0.169_058_99 * s),
            p(x1 - 0.631_493_99 * s, y1 - 0.074_911 * s),
        );
        path.cubic_to(p(x1 - 0.868_407_01 * s, y1), p(x1 - 1.088_492_99 * s, y1), p(x1 - 1.528_664_83 * s, y1));
        path.line_to(p(x0 + 1.528_664_83 * s, y1));
        path.cubic_to(
            p(x0 + 1.088_492_99 * s, y1),
            p(x0 + 0.868_407_01 * s, y1),
            p(x0 + 0.631_493_99 * s, y1 - 0.074_911 * s),
        );
        path.cubic_to(
            p(x0 + 0.372_824_01 * s, y1 - 0.169_058_99 * s),
            p(x0 + 0.169_058_99 * s, y1 - 0.372_824_01 * s),
            p(x0 + 0.074_911 * s, y1 - 0.631_493_99 * s),
        );
        path.cubic_to(p(x0, y1 - 0.868_407_01 * s), p(x0, y1 - 1.088_492_99 * s), p(x0, y1 - 1.528_664_83 * s));
        path.line_to(p(x0, y0 + 1.528_664_83 * s));
        path.cubic_to(
            p(x0, y0 + 1.088_492_99 * s),
            p(x0, y0 + 0.868_407_01 * s),
            p(x0 + 0.074_911 * s, y0 + 0.631_493_99 * s),
        );
        path.cubic_to(
            p(x0 + 0.169_058_99 * s, y0 + 0.372_824_01 * s),
            p(x0 + 0.372_824_01 * s, y0 + 0.169_058_99 * s),
            p(x0 + 0.631_493_99 * s, y0 + 0.074_911 * s),
        );
        path.cubic_to(p(x0 + 0.868_407_01 * s, y0), p(x0 + 1.088_492_99 * s, y0), p(x0 + 1.528_664_83 * s, y0));
        path.close();
        path
    }

    /// `Path.addArc(center:radius:startAngle:endAngle:clockwise: false)`:
    /// angles grow towards +y, which is down on screen.
    pub fn arc(center: Point, radius: f64, start: f64, end: f64) -> Self {
        let mut path = Self::new();
        let sweep = end - start;
        let pieces = (sweep.abs() / (std::f64::consts::FRAC_PI_2)).ceil().max(1.0) as usize;
        let step = sweep / pieces as f64;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let at = |angle: f64| Point::new(center.x + radius * angle.cos(), center.y + radius * angle.sin());
        path.move_to(at(start));
        for i in 0..pieces {
            let a0 = start + step * i as f64;
            let a1 = a0 + step;
            let (p0, p3) = (at(a0), at(a1));
            let c1 = Point::new(p0.x - k * radius * a0.sin(), p0.y + k * radius * a0.cos());
            let c2 = Point::new(p3.x + k * radius * a1.sin(), p3.y - k * radius * a1.cos());
            path.cubic_to(c1, c2, p3);
        }
        path
    }

    pub fn append(&mut self, other: &Path) {
        self.verbs.extend_from_slice(&other.verbs);
    }

    pub fn transformed(&self, t: &Affine) -> Self {
        let map = |p: Point| t.apply(p);
        let verbs = self
            .verbs
            .iter()
            .map(|verb| match *verb {
                PathVerb::MoveTo(p) => PathVerb::MoveTo(map(p)),
                PathVerb::LineTo(p) => PathVerb::LineTo(map(p)),
                PathVerb::QuadTo(c, p) => PathVerb::QuadTo(map(c), map(p)),
                PathVerb::CubicTo(c1, c2, p) => PathVerb::CubicTo(map(c1), map(c2), map(p)),
                PathVerb::Close => PathVerb::Close,
            })
            .collect();
        Self { verbs }
    }

    /// The path flattened to polygons, one per subpath, `segments` points per curve.
    pub fn flattened(&self, segments: usize) -> Vec<Vec<Point>> {
        let mut contours: Vec<Vec<Point>> = Vec::new();
        let mut current: Vec<Point> = Vec::new();
        let mut start = Point::default();
        let mut last = Point::default();
        for verb in &self.verbs {
            match *verb {
                PathVerb::MoveTo(p) => {
                    if current.len() > 1 {
                        contours.push(std::mem::take(&mut current));
                    }
                    current = vec![p];
                    start = p;
                    last = p;
                }
                PathVerb::LineTo(p) => {
                    current.push(p);
                    last = p;
                }
                PathVerb::QuadTo(c, p) => {
                    for i in 1..=segments {
                        let t = i as f64 / segments as f64;
                        let u = 1.0 - t;
                        current.push(Point::new(
                            u * u * last.x + 2.0 * u * t * c.x + t * t * p.x,
                            u * u * last.y + 2.0 * u * t * c.y + t * t * p.y,
                        ));
                    }
                    last = p;
                }
                PathVerb::CubicTo(c1, c2, p) => {
                    for i in 1..=segments {
                        let t = i as f64 / segments as f64;
                        let u = 1.0 - t;
                        current.push(Point::new(
                            u * u * u * last.x + 3.0 * u * u * t * c1.x + 3.0 * u * t * t * c2.x + t * t * t * p.x,
                            u * u * u * last.y + 3.0 * u * u * t * c1.y + 3.0 * u * t * t * c2.y + t * t * t * p.y,
                        ));
                    }
                    last = p;
                }
                PathVerb::Close => {
                    if current.len() > 1 {
                        contours.push(std::mem::take(&mut current));
                    }
                    current = vec![start];
                    last = start;
                }
            }
        }
        if current.len() > 1 {
            contours.push(current);
        }
        contours
    }

    /// `Path.boundingRect`: the tight bounds of the curves; `None` when empty.
    pub fn bounds(&self) -> Option<Rect> {
        let points: Vec<Point> = self.flattened(32).into_iter().flatten().collect();
        let first = points.first()?;
        let mut r = Rect::new(first.x, first.y, 0.0, 0.0);
        for p in &points[1..] {
            r = rect::union(r, Rect::new(p.x, p.y, 0.0, 0.0));
        }
        Some(r)
    }

    /// `Path.contains(_:)` with the non-zero winding rule.
    pub fn contains(&self, point: Point) -> bool {
        let mut winding = 0;
        for contour in self.flattened(32) {
            for i in 0..contour.len() {
                let a = contour[i];
                let b = contour[(i + 1) % contour.len()];
                let side = (b.x - a.x) * (point.y - a.y) - (point.x - a.x) * (b.y - a.y);
                if a.y <= point.y {
                    if b.y > point.y && side > 0.0 {
                        winding += 1;
                    }
                } else if b.y <= point.y && side < 0.0 {
                    winding -= 1;
                }
            }
        }
        winding != 0
    }

    pub fn has_close(&self) -> bool {
        self.verbs.contains(&PathVerb::Close)
    }

    fn to_skia(&self) -> Option<tiny_skia::Path> {
        let mut builder = PathBuilder::new();
        let f = |v: f64| v as f32;
        for verb in &self.verbs {
            match *verb {
                PathVerb::MoveTo(p) => builder.move_to(f(p.x), f(p.y)),
                PathVerb::LineTo(p) => builder.line_to(f(p.x), f(p.y)),
                PathVerb::QuadTo(c, p) => builder.quad_to(f(c.x), f(c.y), f(p.x), f(p.y)),
                PathVerb::CubicTo(c1, c2, p) => builder.cubic_to(f(c1.x), f(c1.y), f(c2.x), f(c2.y), f(p.x), f(p.y)),
                PathVerb::Close => builder.close(),
            }
        }
        builder.finish()
    }

    fn from_skia(path: &tiny_skia::Path) -> Self {
        let p = |q: tiny_skia::Point| Point::new(f64::from(q.x), f64::from(q.y));
        let verbs = path
            .segments()
            .map(|segment| match segment {
                PathSegment::MoveTo(a) => PathVerb::MoveTo(p(a)),
                PathSegment::LineTo(a) => PathVerb::LineTo(p(a)),
                PathSegment::QuadTo(c, a) => PathVerb::QuadTo(p(c), p(a)),
                PathSegment::CubicTo(c1, c2, a) => PathVerb::CubicTo(p(c1), p(c2), p(a)),
                PathSegment::Close => PathVerb::Close,
            })
            .collect();
        Self { verbs }
    }

    /// `strokedPath(StrokeStyle(...))`: the outline of this path stroked with
    /// `width`, to be filled with the non-zero rule. `resolution` is the
    /// largest scale the outline will be drawn at, which sets curve precision.
    pub fn stroked(&self, width: f64, cap: LineCap, join: Join, resolution: f64) -> Self {
        if width <= 0.0 {
            return Self::new();
        }
        let Some(path) = self.to_skia() else { return Self::new() };
        let stroke = Stroke {
            width: width as f32,
            line_cap: match cap {
                LineCap::Butt => tiny_skia::LineCap::Butt,
                LineCap::Round => tiny_skia::LineCap::Round,
                LineCap::Square => tiny_skia::LineCap::Square,
            },
            line_join: match join {
                Join::Miter => tiny_skia::LineJoin::Miter,
                Join::Round => tiny_skia::LineJoin::Round,
            },
            ..Stroke::default()
        };
        path.stroke(&stroke, resolution.max(1.0) as f32).map(|outline| Self::from_skia(&outline)).unwrap_or_default()
    }

    /// `trimmedPath(from: 0, to: end)` for a path of straight lines.
    pub fn trimmed_polyline(points: &[Point], end: f64) -> Self {
        let lengths: Vec<f64> = points.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).collect();
        let total: f64 = lengths.iter().sum();
        let mut remaining = end.clamp(0.0, 1.0) * total;
        let mut kept = vec![points[0]];
        for (i, length) in lengths.iter().enumerate() {
            if remaining >= *length {
                kept.push(points[i + 1]);
                remaining -= length;
            } else {
                if remaining > 0.0 {
                    let t = remaining / length;
                    kept.push(Point::new(
                        points[i].x + (points[i + 1].x - points[i].x) * t,
                        points[i].y + (points[i + 1].y - points[i].y) * t,
                    ));
                }
                break;
            }
        }
        if kept.len() < 2 { Self::new() } else { Self::polyline(&kept) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    Miter,
    Round,
}

/// Collects display items, with a SwiftUI-style opacity applied to each.
#[derive(Debug, Clone, PartialEq)]
pub struct Canvas {
    pub items: Vec<DisplayItem>,
    pub opacity: f64,
}

impl Default for Canvas {
    fn default() -> Self {
        Self { items: Vec::new(), opacity: 1.0 }
    }
}

impl Canvas {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn fill(&mut self, path: Path, color: Rgba) {
        if path.is_empty() || self.opacity <= 0.0 || color.alpha <= 0.0 {
            return;
        }
        self.items.push(DisplayItem::Fill { path: path.verbs, color: with_opacity(color, self.opacity) });
    }

    pub fn shadow(&mut self, path: &Path, color: Rgba, radius: f64, offset: Point) {
        if path.is_empty() || self.opacity <= 0.0 || color.alpha <= 0.0 {
            return;
        }
        self.items.push(DisplayItem::Shadow {
            path: path.verbs.clone(),
            color: with_opacity(color, self.opacity),
            blur: radius,
            offset,
        });
    }

    pub fn text(&mut self, origin: Point, text: &str, size: f64, weight: u16, color: Rgba) {
        if text.is_empty() || self.opacity <= 0.0 {
            return;
        }
        self.items.push(DisplayItem::Text {
            origin,
            text: text.to_owned(),
            size,
            weight,
            color: with_opacity(color, self.opacity),
        });
    }

    pub fn with_opacity(&mut self, opacity: f64, draw: impl FnOnce(&mut Canvas)) {
        let saved = self.opacity;
        self.opacity *= opacity.clamp(0.0, 1.0);
        draw(self);
        self.opacity = saved;
    }

    pub fn into_list(self) -> DisplayList {
        DisplayList { items: self.items }
    }
}

/// Clips polygons to the band `y0 <= y < y1` (Sutherland–Hodgman).
pub fn clip_to_band(contours: &[Vec<Point>], y0: f64, y1: f64) -> Path {
    let clip = |polygon: &[Point], keep: &dyn Fn(Point) -> bool, cut: f64| -> Vec<Point> {
        let mut out = Vec::new();
        for i in 0..polygon.len() {
            let a = polygon[i];
            let b = polygon[(i + 1) % polygon.len()];
            let cross = |a: Point, b: Point| {
                let t = (cut - a.y) / (b.y - a.y);
                Point::new(a.x + (b.x - a.x) * t, cut)
            };
            match (keep(a), keep(b)) {
                (true, true) => out.push(b),
                (true, false) => out.push(cross(a, b)),
                (false, true) => {
                    out.push(cross(a, b));
                    out.push(b);
                }
                (false, false) => {}
            }
        }
        out
    };
    let mut path = Path::new();
    for contour in contours {
        let upper = clip(contour, &|p| p.y >= y0, y0);
        let band = clip(&upper, &|p| p.y <= y1, y1);
        if band.len() > 2 {
            path.append(&Path::polygon(&band));
        }
    }
    path
}

/// Passes a display list on only when it differs from the last one passed,
/// by more than `tolerance` points in any coordinate or 1/512 in any color
/// channel, so an unchanged picture is never presented again.
#[derive(Debug, Clone, Default)]
pub struct FrameGate {
    last: Option<DisplayList>,
}

pub const FRAME_TOLERANCE: f64 = 1e-3;

impl FrameGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn offer(&mut self, list: DisplayList) -> Option<DisplayList> {
        if self.last.as_ref().is_some_and(|last| same_list(last, &list)) {
            return None;
        }
        self.last = Some(list.clone());
        Some(list)
    }
}

fn same_point(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= FRAME_TOLERANCE && (a.y - b.y).abs() <= FRAME_TOLERANCE
}

fn same_color(a: Rgba, b: Rgba) -> bool {
    let close = |x: f32, y: f32| (x - y).abs() <= 1.0 / 512.0;
    close(a.red, b.red) && close(a.green, b.green) && close(a.blue, b.blue) && close(a.alpha, b.alpha)
}

fn same_path(a: &[PathVerb], b: &[PathVerb]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|pair| match pair {
            (PathVerb::MoveTo(p), PathVerb::MoveTo(q)) | (PathVerb::LineTo(p), PathVerb::LineTo(q)) => {
                same_point(*p, *q)
            }
            (PathVerb::QuadTo(p1, p2), PathVerb::QuadTo(q1, q2)) => same_point(*p1, *q1) && same_point(*p2, *q2),
            (PathVerb::CubicTo(p1, p2, p3), PathVerb::CubicTo(q1, q2, q3)) => {
                same_point(*p1, *q1) && same_point(*p2, *q2) && same_point(*p3, *q3)
            }
            (PathVerb::Close, PathVerb::Close) => true,
            _ => false,
        })
}

pub fn same_list(a: &DisplayList, b: &DisplayList) -> bool {
    a.items.len() == b.items.len()
        && a.items.iter().zip(&b.items).all(|pair| match pair {
            (DisplayItem::Fill { path: p, color: c }, DisplayItem::Fill { path: q, color: d }) => {
                same_color(*c, *d) && same_path(p, q)
            }
            (
                DisplayItem::Shadow { path: p, color: c, blur: x, offset: o },
                DisplayItem::Shadow { path: q, color: d, blur: y, offset: r },
            ) => same_color(*c, *d) && (x - y).abs() <= FRAME_TOLERANCE && same_point(*o, *r) && same_path(p, q),
            (
                DisplayItem::Text { origin: o, text: t, size: s, weight: w, color: c },
                DisplayItem::Text { origin: p, text: u, size: z, weight: v, color: d },
            ) => same_point(*o, *p) && t == u && s == z && w == v && same_color(*c, *d),
            (a, b) => a == b,
        })
}
