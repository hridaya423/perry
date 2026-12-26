#![allow(dead_code)]

use std::path::PathBuf;

use perry_overlay::theme::raster;
use perry_platform::displays::Display;
use perry_platform::geometry::Rect;
use perry_platform::overlay::{DisplayList, Rgba};
use tiny_skia::Pixmap;

pub fn display(frame: Rect) -> Display {
    Display { id: "test".into(), frame, visible_frame: frame, scale: 2.0, has_notch: false }
}

pub fn measure(text: &str, size: f64, weight: u16) -> f64 {
    perry_overlay::caption_layer::estimated_width(text, size, weight)
}

/// `build/evidence/overlay/<name>` at the repository root.
pub fn evidence(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../build/evidence/overlay");
    std::fs::create_dir_all(&dir).expect("evidence directory");
    dir.join(name)
}

pub fn render(list: &DisplayList, width: f64, height: f64, scale: f64, background: Option<Rgba>) -> Pixmap {
    raster::rasterize(list, width, height, scale, background)
}

/// Straight (not premultiplied) RGBA in 0...1.
pub fn pixel(pixmap: &Pixmap, x: u32, y: u32) -> [f64; 4] {
    let p = pixmap.pixel(x, y).expect("in bounds").demultiply();
    [
        f64::from(p.red()) / 255.0,
        f64::from(p.green()) / 255.0,
        f64::from(p.blue()) / 255.0,
        f64::from(p.alpha()) / 255.0,
    ]
}

/// `InkRenderTests.isInk`.
pub fn is_ink(c: [f64; 4]) -> bool {
    c[3] > 0.5 && c[0] > 0.95 && (c[1] - 0.51).abs() < 0.05 && (c[2] - 0.17).abs() < 0.05
}

/// Measure the bubble, independent of the system font's glyph widths.
pub fn is_caption(c: [f64; 4]) -> bool {
    c[3] > 0.8 && c[0] < 0.1 && c[1] < 0.1 && c[2] < 0.1
}

/// The bounds, in points, of the pixels that match.
pub fn pixel_bounds(pixmap: &Pixmap, scale: f64, matches: impl Fn([f64; 4]) -> bool) -> Option<Rect> {
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for y in 0..pixmap.height() {
        for x in 0..pixmap.width() {
            if matches(pixel(pixmap, x, y)) {
                bounds = Some(match bounds {
                    None => (x, y, x, y),
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                });
            }
        }
    }
    bounds.map(|(x0, y0, x1, y1)| {
        Rect::new(
            f64::from(x0) / scale,
            f64::from(y0) / scale,
            f64::from(x1 - x0 + 1) / scale,
            f64::from(y1 - y0 + 1) / scale,
        )
    })
}

pub fn count_pixels(pixmap: &Pixmap, step: u32, matches: impl Fn([f64; 4]) -> bool) -> usize {
    let mut count = 0;
    for y in (0..pixmap.height()).step_by(step as usize) {
        for x in (0..pixmap.width()).step_by(step as usize) {
            if matches(pixel(pixmap, x, y)) {
                count += 1;
            }
        }
    }
    count
}
