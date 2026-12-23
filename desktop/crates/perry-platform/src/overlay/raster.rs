//! The software rasterizer for display lists (tiny-skia). Reference renders
//! and every native surface draw through it; a surface redraws only the
//! region that changed since its last list.

use tiny_skia::{Color, FillRule, IntSize, Paint, PathBuilder, Pixmap, PixmapPaint, Transform};

use super::font::{self, Segment};
use super::{DisplayItem, DisplayList, PathVerb, Rgba};
use crate::geometry::{Point, Rect};

fn skia_path(verbs: &[PathVerb], scale: f64, dx: f64, dy: f64) -> Option<tiny_skia::Path> {
    let mut builder = PathBuilder::new();
    let x = |v: f64| ((v + dx) * scale) as f32;
    let y = |v: f64| ((v + dy) * scale) as f32;
    for verb in verbs {
        match *verb {
            PathVerb::MoveTo(p) => builder.move_to(x(p.x), y(p.y)),
            PathVerb::LineTo(p) => builder.line_to(x(p.x), y(p.y)),
            PathVerb::QuadTo(c, p) => builder.quad_to(x(c.x), y(c.y), x(p.x), y(p.y)),
            PathVerb::CubicTo(c1, c2, p) => builder.cubic_to(x(c1.x), y(c1.y), x(c2.x), y(c2.y), x(p.x), y(p.y)),
            PathVerb::Close => builder.close(),
        }
    }
    builder.finish()
}

fn skia_color(color: Rgba) -> Color {
    Color::from_rgba(
        color.red.clamp(0.0, 1.0),
        color.green.clamp(0.0, 1.0),
        color.blue.clamp(0.0, 1.0),
        color.alpha.clamp(0.0, 1.0),
    )
    .unwrap_or(Color::TRANSPARENT)
}

fn paint(color: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(skia_color(color));
    paint.anti_alias = true;
    paint
}

/// Three box blurs whose sizes approximate a Gaussian of `sigma`
/// (W. Jarosz, "Fast image convolutions").
fn box_sizes(sigma: f64) -> [usize; 3] {
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut lower = ideal.floor() as i64;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let upper = lower + 2;
    let m = ((12.0 * sigma * sigma - (3 * lower * lower) as f64 - (12 * lower) as f64 - 9.0) / (-4 * lower - 4) as f64)
        .round() as i64;
    let size = |i: i64| (if i < m { lower } else { upper }).max(1) as usize;
    [size(0), size(1), size(2)]
}

fn box_pass(source: &[f32], target: &mut [f32], width: usize, height: usize, radius: usize, horizontal: bool) {
    let (lines, length) = if horizontal { (height, width) } else { (width, height) };
    let at = |line: usize, i: usize| if horizontal { line * width + i } else { i * width + line };
    let scale = 1.0 / (2 * radius + 1) as f32;
    for line in 0..lines {
        let mut sum = 0.0;
        for i in 0..=radius.min(length - 1) {
            sum += source[at(line, i)];
        }
        for i in 0..length {
            target[at(line, i)] = sum * scale;
            if i + radius + 1 < length {
                sum += source[at(line, i + radius + 1)];
            }
            if i >= radius {
                sum -= source[at(line, i - radius)];
            }
        }
    }
}

fn blur(alpha: &mut [f32], width: usize, height: usize, sigma: f64) {
    if sigma < 0.05 {
        return;
    }
    let mut temp = vec![0f32; alpha.len()];
    for size in box_sizes(sigma) {
        let radius = (size - 1) / 2;
        box_pass(alpha, &mut temp, width, height, radius, true);
        box_pass(&temp, alpha, width, height, radius, false);
    }
}

/// Draws `list` into a new `width` by `height` point canvas at `scale`
/// pixels per point, over `background` when given.
pub fn rasterize(list: &DisplayList, width: f64, height: f64, scale: f64, background: Option<Rgba>) -> Pixmap {
    let pixels = PixelRect { x: 0, y: 0, width: (width * scale).ceil() as u32, height: (height * scale).ceil() as u32 };
    rasterize_pixels(list, pixels, scale, background)
}

/// A rectangle of device pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = (self.x + self.width as i32).max(other.x + other.width as i32);
        let bottom = (self.y + self.height as i32).max(other.y + other.height as i32);
        Self { x, y, width: (right - x) as u32, height: (bottom - y) as u32 }
    }

    fn clipped(self, width: u32, height: u32) -> Option<Self> {
        let x = self.x.max(0);
        let y = self.y.max(0);
        let right = (self.x + self.width as i32).min(width as i32);
        let bottom = (self.y + self.height as i32).min(height as i32);
        (right > x && bottom > y).then(|| Self { x, y, width: (right - x) as u32, height: (bottom - y) as u32 })
    }
}

/// Draws the part of `list` inside `pixels` (device pixels of a canvas at
/// `scale` pixels per point); the pixmap's origin is the region's corner.
pub fn rasterize_pixels(list: &DisplayList, pixels: PixelRect, scale: f64, background: Option<Rgba>) -> Pixmap {
    let mut pixmap = Pixmap::new(pixels.width.max(1), pixels.height.max(1)).expect("canvas has a size");
    if let Some(background) = background {
        pixmap.fill(skia_color(background));
    }
    let (dx, dy) = (-f64::from(pixels.x) / scale, -f64::from(pixels.y) / scale);
    for item in &list.items {
        match item {
            DisplayItem::Fill { path, color } => {
                if let Some(path) = skia_path(path, scale, dx, dy) {
                    pixmap.fill_path(&path, &paint(*color), FillRule::Winding, Transform::identity(), None);
                }
            }
            DisplayItem::Stroke { path, color, width, cap } => {
                if let Some(path) = skia_path(path, scale, dx, dy) {
                    let stroke = tiny_skia::Stroke {
                        width: (*width * scale) as f32,
                        line_cap: match cap {
                            super::LineCap::Butt => tiny_skia::LineCap::Butt,
                            super::LineCap::Round => tiny_skia::LineCap::Round,
                            super::LineCap::Square => tiny_skia::LineCap::Square,
                        },
                        line_join: tiny_skia::LineJoin::Round,
                        ..tiny_skia::Stroke::default()
                    };
                    pixmap.stroke_path(&path, &paint(*color), &stroke, Transform::identity(), None);
                }
            }
            DisplayItem::Shadow { path, color, blur: sigma, offset } => {
                draw_shadow(&mut pixmap, path, *color, *sigma, Point::new(offset.x + dx, offset.y + dy), scale)
            }
            DisplayItem::Text { origin, text, size, weight, color } => {
                draw_text(&mut pixmap, Point::new(origin.x + dx, origin.y + dy), text, *size, *weight, *color, scale)
            }
        }
    }
    pixmap
}

fn draw_text(pixmap: &mut Pixmap, origin: Point, text: &str, size: f64, weight: u16, color: Rgba, scale: f64) {
    let Some(font) = font::system_font(weight) else { return };
    let size = size as f32;
    let units = font.units_scale(size) * scale as f32;
    let mut pen = (origin.x * scale) as f32;
    let baseline = (origin.y * scale) as f32;
    let mut segments = Vec::new();
    let mut builder = PathBuilder::new();
    for c in text.chars() {
        let glyph = font.glyph(c);
        segments.clear();
        font.outline(glyph, [units, 0.0, 0.0, -units, pen, baseline], &mut segments, 0);
        for segment in &segments {
            match *segment {
                Segment::MoveTo(x, y) => builder.move_to(x, y),
                Segment::LineTo(x, y) => builder.line_to(x, y),
                Segment::QuadTo(cx, cy, x, y) => builder.quad_to(cx, cy, x, y),
                Segment::Close => builder.close(),
            }
        }
        pen += font.advance(glyph, size) * scale as f32;
    }
    if let Some(path) = builder.finish() {
        pixmap.fill_path(&path, &paint(color), FillRule::Winding, Transform::identity(), None);
    }
}

#[derive(PartialEq)]
struct ShadowKey {
    points: Vec<(i32, i32)>,
    sigma: i64,
    width: u32,
    height: u32,
}

const SHADOW_CACHE: usize = 64;

thread_local! {
    static SHADOWS: std::cell::RefCell<Vec<(ShadowKey, std::rc::Rc<Vec<u8>>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn shadow_mask(path: &tiny_skia::Path, key: ShadowKey, left: f32, top: f32, sigma: f64) -> std::rc::Rc<Vec<u8>> {
    SHADOWS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(index) = cache.iter().position(|(k, _)| *k == key) {
            let entry = cache.remove(index);
            let mask = entry.1.clone();
            cache.insert(0, entry);
            return mask;
        }
        let (w, h) = (key.width, key.height);
        let mut alpha = match Pixmap::new(w, h) {
            Some(mut mask) => {
                mask.fill_path(
                    path,
                    &paint(Rgba { red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0 }),
                    FillRule::Winding,
                    Transform::from_translate(-left, -top),
                    None,
                );
                mask.pixels().iter().map(|p| f32::from(p.alpha()) / 255.0).collect()
            }
            None => vec![0.0; (w * h) as usize],
        };
        blur(&mut alpha, w as usize, h as usize, sigma);
        let mask = std::rc::Rc::new(alpha.into_iter().map(|a| (a.clamp(0.0, 1.0) * 255.0).round() as u8).collect());
        cache.insert(0, (key, std::rc::Rc::clone(&mask)));
        cache.truncate(SHADOW_CACHE);
        mask
    })
}

/// Blurred masks are cached by the path's shape at a quarter-pixel
/// position, so a shadow that only moves or stays put is not blurred again.
fn draw_shadow(pixmap: &mut Pixmap, verbs: &[PathVerb], color: Rgba, sigma: f64, offset: Point, scale: f64) {
    let Some(path) = skia_path(verbs, scale, offset.x, offset.y) else { return };
    let bounds = path.bounds();
    let pad = (sigma * scale * 3.0).ceil() as i32 + 2;
    let left = bounds.left().floor() as i32 - pad;
    let top = bounds.top().floor() as i32 - pad;
    let right = bounds.right().ceil() as i32 + pad;
    let bottom = bounds.bottom().ceil() as i32 + pad;
    if right <= 0 || bottom <= 0 || left >= pixmap.width() as i32 || top >= pixmap.height() as i32 {
        return;
    }
    let (w, h) = ((right - left) as u32, (bottom - top) as u32);
    let key = ShadowKey {
        points: path
            .points()
            .iter()
            .map(|p| (((p.x - left as f32) * 4.0).round() as i32, ((p.y - top as f32) * 4.0).round() as i32))
            .collect(),
        sigma: (sigma * scale * 64.0).round() as i64,
        width: w,
        height: h,
    };
    let mask = shadow_mask(&path, key, left as f32, top as f32, sigma * scale);
    let mut data = Vec::with_capacity(mask.len() * 4);
    for &m in mask.iter() {
        let a = (f32::from(m) / 255.0 * color.alpha).clamp(0.0, 1.0);
        data.extend_from_slice(&[
            (color.red * a * 255.0).round() as u8,
            (color.green * a * 255.0).round() as u8,
            (color.blue * a * 255.0).round() as u8,
            (a * 255.0).round() as u8,
        ]);
    }
    let Some(shadow) = Pixmap::from_vec(data, IntSize::from_wh(w, h).expect("non-empty")) else { return };
    pixmap.draw_pixmap(left, top, shadow.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

fn path_bounds(path: &[PathVerb]) -> Option<Rect> {
    let mut points = path.iter().flat_map(|verb| match *verb {
        PathVerb::MoveTo(p) | PathVerb::LineTo(p) => vec![p],
        PathVerb::QuadTo(c, p) => vec![c, p],
        PathVerb::CubicTo(a, b, p) => vec![a, b, p],
        PathVerb::Close => vec![],
    });
    let first = points.next()?;
    let (mut min, mut max) = (first, first);
    for p in points {
        min = Point::new(min.x.min(p.x), min.y.min(p.y));
        max = Point::new(max.x.max(p.x), max.y.max(p.y));
    }
    Some(Rect::new(min.x, min.y, max.x - min.x, max.y - min.y))
}

fn outset(r: Rect, by: f64) -> Rect {
    Rect::new(r.x - by, r.y - by, r.width + by * 2.0, r.height + by * 2.0)
}

/// The points `item` can paint.
pub fn item_bounds(item: &DisplayItem) -> Option<Rect> {
    match item {
        DisplayItem::Fill { path, .. } => path_bounds(path),
        DisplayItem::Stroke { path, width, .. } => path_bounds(path).map(|r| outset(r, *width)),
        DisplayItem::Shadow { path, blur, offset, .. } => path_bounds(path)
            .map(|r| outset(Rect::new(r.x + offset.x, r.y + offset.y, r.width, r.height), blur * 3.0 + 2.0)),
        DisplayItem::Text { origin, text, size, weight, .. } => {
            let width = font::measure(text, *size, *weight).unwrap_or(text.chars().count() as f64 * size * 0.7);
            Some(Rect::new(origin.x - size * 0.2, origin.y - size * 1.2, width + size * 0.4, size * 1.6))
        }
    }
}

fn to_pixels(r: Rect, scale: f64) -> PixelRect {
    let x = (r.x * scale).floor() as i32 - 1;
    let y = (r.y * scale).floor() as i32 - 1;
    let right = (r.max_x() * scale).ceil() as i32 + 1;
    let bottom = (r.max_y() * scale).ceil() as i32 + 1;
    PixelRect { x, y, width: (right - x).max(0) as u32, height: (bottom - y).max(0) as u32 }
}

/// The device pixels `list` can paint on a canvas at `scale`.
pub fn list_pixels(list: &DisplayList, scale: f64) -> Option<PixelRect> {
    list.items.iter().filter_map(item_bounds).map(|r| to_pixels(r, scale)).reduce(PixelRect::union)
}

/// Pixels to write at `at` on a surface: premultiplied BGRA, rows top-down,
/// `width * 4` bytes each, which is both X11's 32-bit `ZPixmap` on a
/// little-endian server and a Windows top-down DIB.
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    pub at: PixelRect,
    pub bgra: Vec<u8>,
}

/// One surface's software canvas: turns each new list into the patch that
/// clears what the last list painted and draws the new one.
#[derive(Debug, Clone)]
pub struct SoftwareCanvas {
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    painted: Option<PixelRect>,
    last: Option<DisplayList>,
}

impl SoftwareCanvas {
    pub fn new(width: u32, height: u32, scale: f64) -> Self {
        Self { width, height, scale, painted: None, last: None }
    }

    /// The patch for `list`, `None` when it equals the last list or paints nothing where nothing was.
    pub fn render(&mut self, list: &DisplayList) -> Option<Patch> {
        if self.last.as_ref() == Some(list) {
            return None;
        }
        let now = list_pixels(list, self.scale).and_then(|p| p.clipped(self.width, self.height));
        let dirty = match (self.painted, now) {
            (Some(a), Some(b)) => a.union(b),
            (a, b) => a.or(b)?,
        };
        self.painted = now;
        self.last = Some(list.clone());
        let pixmap = rasterize_pixels(list, dirty, self.scale, None);
        let mut bgra = pixmap.take();
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Some(Patch { at: dirty, bgra })
    }

    /// The whole last list again, after the system dropped the surface's pixels.
    pub fn repaint(&mut self) -> Option<Patch> {
        let list = self.last.take()?;
        self.painted = None;
        self.render(&list)
    }
}
