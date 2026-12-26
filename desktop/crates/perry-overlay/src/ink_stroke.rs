//! `InkStroke`, `InkStrokeShape` and `InkColor`
//! (`Packages/PerryOverlay/Sources/PerryOverlay/InkStroke.swift`).

use perry_platform::geometry::{Point, Rect};

use crate::theme::colors::ACCENT_RGB;
use crate::theme::paint::Path;

pub const DEFAULT_STEP: f64 = 2.5;
pub const DEFAULT_JITTER: f64 = 0.6;

/// `InkStroke.SplitMix64`.
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self { state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) }
    }

    /// A generator whose first state is `state`, as the Swift tests' `Seeded`.
    pub fn from_state(state: u64) -> Self {
        Self { state }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// `InkStroke.sampled(through:step:jitter:seed:)`: a centripetal
/// Catmull-Rom spline through `points`, sampled every `step` points of chord
/// and nudged sideways by up to `jitter`.
pub fn sampled(points: &[Point], step: f64, jitter: f64, seed: u64) -> Vec<Point> {
    if points.len() < 2 {
        return points.to_vec();
    }
    let mut output = Vec::new();
    let mut rng = SplitMix64::new(seed);
    let alpha = 0.5;
    let knot = |index: isize| points[index.clamp(0, points.len() as isize - 1) as usize];
    for i in 0..points.len() as isize - 1 {
        let (p0, p1, p2, p3) = (knot(i - 1), knot(i), knot(i + 1), knot(i + 2));
        let t0 = 0.0;
        let t1 = t0 + (p1.x - p0.x).hypot(p1.y - p0.y).powf(alpha).max(1e-4);
        let t2 = t1 + (p2.x - p1.x).hypot(p2.y - p1.y).powf(alpha).max(1e-4);
        let t3 = t2 + (p3.x - p2.x).hypot(p3.y - p2.y).powf(alpha).max(1e-4);
        let chord = (p2.x - p1.x).hypot(p2.y - p1.y);
        let substeps = ((chord / step).ceil() as i64).max(1);
        for s in 0..substeps {
            let t = t1 + (t2 - t1) * s as f64 / substeps as f64;
            output.push(evaluate([p0, p1, p2, p3], [t0, t1, t2, t3], t));
        }
    }
    output.push(points[points.len() - 1]);
    if jitter <= 0.0 || output.len() <= 2 {
        return output;
    }
    for i in 1..output.len() - 1 {
        let (prev, next) = (output[i - 1], output[i + 1]);
        let (dx, dy) = (next.x - prev.x, next.y - prev.y);
        let length = dx.hypot(dy).max(1e-4);
        let normal = Point::new(-dy / length, dx / length);
        let amount = (rng.unit() * 2.0 - 1.0) * jitter;
        output[i] = Point::new(output[i].x + normal.x * amount, output[i].y + normal.y * amount);
    }
    output
}

fn evaluate(p: [Point; 4], t: [f64; 4], at: f64) -> Point {
    let lerp = |a: Point, b: Point, ta: f64, tb: f64| {
        let w = (at - ta) / (tb - ta).max(1e-6);
        Point::new(a.x + (b.x - a.x) * w, a.y + (b.y - a.y) * w)
    };
    let a1 = lerp(p[0], p[1], t[0], t[1]);
    let a2 = lerp(p[1], p[2], t[1], t[2]);
    let a3 = lerp(p[2], p[3], t[2], t[3]);
    let b1 = lerp(a1, a2, t[0], t[2]);
    let b2 = lerp(a2, a3, t[1], t[3]);
    lerp(b1, b2, t[1], t[2])
}

/// Open strokes widen towards the pen over the first 40% of the path.
pub fn widths(count: usize, base_width: f64, _seed: u64) -> Vec<f64> {
    if count == 0 || base_width <= 0.0 {
        return Vec::new();
    }
    (0..count)
        .map(|i| {
            let progress = i as f64 / (count.max(2) - 1) as f64;
            (base_width * (0.25 + 0.75 * (progress / 0.4).min(1.0))).max(0.5)
        })
        .collect()
}

pub fn rectangle(r: Rect) -> Vec<Point> {
    if r.width <= 0.0 || r.height <= 0.0 {
        return Vec::new();
    }
    let radius = 8.0_f64.min(r.width / 2.0).min(r.height / 2.0);
    let corners = [
        (r.max_x() - radius, r.min_y() + radius),
        (r.max_x() - radius, r.max_y() - radius),
        (r.min_x() + radius, r.max_y() - radius),
        (r.min_x() + radius, r.min_y() + radius),
    ];
    let mut control = Vec::with_capacity(29);
    for (i, (x, y)) in corners.into_iter().enumerate() {
        for step in 0..=6 {
            let angle = (i as f64 - 1.0 + f64::from(step) / 6.0) * std::f64::consts::FRAC_PI_2;
            control.push(Point::new(x + radius * angle.cos(), y + radius * angle.sin()));
        }
    }
    control.push(control[0]);
    sampled(&control, DEFAULT_STEP, 0.0, 0)
}

/// `InkStroke.ellipse(in:controlPoints:seed:)`.
pub fn ellipse(r: Rect, count: usize, seed: u64) -> Vec<Point> {
    if count <= 2 || r.width <= 0.0 || r.height <= 0.0 {
        return Vec::new();
    }
    let (rx, ry) = (r.width / 2.0, r.height / 2.0);
    let mut control: Vec<Point> = (0..count)
        .map(|i| {
            let theta = i as f64 / count as f64 * 2.0 * std::f64::consts::PI - std::f64::consts::FRAC_PI_2;
            Point::new(r.mid_x() + rx * theta.cos(), r.mid_y() + ry * theta.sin())
        })
        .collect();
    control.push(control[0]);
    sampled(&control, DEFAULT_STEP, 0.0, seed)
}

/// `InkStroke.point(on:progress:)`: the point `progress` of the way along the polyline.
pub fn point_on(samples: &[Point], progress: f64) -> Option<Point> {
    let first = *samples.first()?;
    if samples.len() < 2 {
        return Some(first);
    }
    let mut lengths = vec![0.0];
    for i in 1..samples.len() {
        lengths.push(lengths[i - 1] + (samples[i].x - samples[i - 1].x).hypot(samples[i].y - samples[i - 1].y));
    }
    let total = *lengths.last()?;
    if total <= 0.0 {
        return Some(first);
    }
    let target = progress.clamp(0.0, 1.0) * total;
    for i in 1..samples.len() {
        if lengths[i] >= target {
            let segment = lengths[i] - lengths[i - 1];
            if segment <= 0.0 {
                return Some(samples[i]);
            }
            let t = (target - lengths[i - 1]) / segment;
            return Some(Point::new(
                samples[i - 1].x + (samples[i].x - samples[i - 1].x) * t,
                samples[i - 1].y + (samples[i].y - samples[i - 1].y) * t,
            ));
        }
    }
    samples.last().copied()
}

/// `InkStrokeShape.path(in:)`: the variable-width ribbon of the first
/// `progress` of the samples. Empty unless every sample has a width.
pub fn stroke_shape(samples: &[Point], widths: &[f64], progress: f64) -> Path {
    let mut path = Path::new();
    if samples.len() < 2 || widths.len() != samples.len() {
        return path;
    }
    let clamped = progress.clamp(0.0, 1.0);
    let count = ((samples.len() as f64 * clamped).ceil() as usize).max(2);
    let center = &samples[..count];
    let half: Vec<f64> = widths[..count].iter().map(|w| w / 2.0).collect();
    let normal = |i: usize| {
        let prev = center[i.saturating_sub(1)];
        let next = center[(i + 1).min(center.len() - 1)];
        let (dx, dy) = (next.x - prev.x, next.y - prev.y);
        let length = dx.hypot(dy).max(1e-4);
        Point::new(-dy / length, dx / length)
    };
    let n0 = normal(0);
    path.move_to(Point::new(center[0].x + n0.x * half[0], center[0].y + n0.y * half[0]));
    for i in 1..center.len() {
        let n = normal(i);
        path.line_to(Point::new(center[i].x + n.x * half[i], center[i].y + n.y * half[i]));
    }
    for i in (0..center.len()).rev() {
        let n = normal(i);
        path.line_to(Point::new(center[i].x - n.x * half[i], center[i].y - n.y * half[i]));
    }
    path.close();
    path
}

/// `InkColor`: orange ink adjusted for background luminance.
pub mod ink_color {
    use super::ACCENT_RGB;

    pub fn on_dark_hex() -> String {
        format!("{ACCENT_RGB:X}")
    }

    pub const ON_LIGHT_HEX: &str = "B84300";
    pub const THRESHOLD: f64 = 0.45;

    /// Mean Rec. 601 luminance of RGBA pixels, 0 to 1; `None` for no whole pixel.
    pub fn luminance(rgba: &[u8]) -> Option<f64> {
        let count = rgba.len() / 4;
        if count == 0 {
            return None;
        }
        let sum: f64 = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]))
            .sum();
        Some(sum / (count as f64 * 255.0))
    }

    pub fn hex(luminance: f64) -> String {
        if luminance < THRESHOLD { on_dark_hex() } else { ON_LIGHT_HEX.to_owned() }
    }
}
