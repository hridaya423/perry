//! `NotchShape` (`App/Notch/NotchShape.swift`): the notch outline whose top
//! corners flare out into the screen edge and whose bottom corners round off.
//! The closed tab is drawn natively; the open surface is the web shell's,
//! and `surface` draws it here only for reference renders.

use perry_platform::geometry::{Point, Rect};

use crate::theme::colors;
use crate::theme::paint::{Canvas, Join, Path, clip_to_band};
use crate::theme::with_opacity;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NotchShape {
    pub top_radius: f64,
    pub bottom_radius: f64,
}

impl NotchShape {
    pub const CLOSED: Self = Self { top_radius: 6.0, bottom_radius: 14.0 };
    pub const OPEN: Self = Self { top_radius: 18.0, bottom_radius: 22.0 };

    /// `animatableData`: both radii, animated together.
    pub fn animatable_data(&self) -> (f64, f64) {
        (self.top_radius, self.bottom_radius)
    }

    pub fn set_animatable_data(&mut self, data: (f64, f64)) {
        (self.top_radius, self.bottom_radius) = data;
    }

    pub fn path(&self, r: Rect) -> Path {
        let (top, bottom) = (self.top_radius, self.bottom_radius);
        let (x0, y0, x1, y1) = (r.min_x(), r.min_y(), r.max_x(), r.max_y());
        let p = Point::new;
        let mut path = Path::new();
        path.move_to(p(x0, y0));
        path.quad_to(p(x0 + top, y0), p(x0 + top, y0 + top));
        path.line_to(p(x0 + top, y1 - bottom));
        path.quad_to(p(x0 + top, y1), p(x0 + top + bottom, y1));
        path.line_to(p(x1 - top - bottom, y1));
        path.quad_to(p(x1 - top, y1), p(x1 - top, y1 - bottom));
        path.line_to(p(x1 - top, y0 + top));
        path.quad_to(p(x1 - top, y0), p(x1, y0));
        path.close();
        path
    }

    /// `surface(crown:lifted:)` (`NotchShape.swift:40-53`): canvas fill, a
    /// black crown solid to `crown` and fading out over 80 points, a 1-point
    /// rim fading from clear to white 0.16, and two lift shadows. SwiftUI's
    /// gradients are drawn as 1-point bands.
    pub fn surface(&self, canvas: &mut Canvas, r: Rect, crown: f64, lifted: bool) {
        let shape = self.path(r);
        if lifted {
            canvas.shadow(&shape, with_opacity(colors::BLACK, 0.45), 18.0, Point::new(0.0, 8.0));
            canvas.shadow(&shape, with_opacity(colors::BLACK, 0.35), 2.0, Point::new(0.0, 1.0));
        }
        canvas.fill(shape.clone(), colors::CANVAS);
        let contours = shape.flattened(24);
        let solid_to = crown / (crown + 80.0);
        let height = crown + 80.0;
        let mut y = 0.0;
        while y < height {
            let band = clip_to_band(&contours, r.min_y() + y, r.min_y() + (y + 1.0).min(height));
            let location = (y + 0.5) / height;
            let alpha = if location <= solid_to { 1.0 } else { 1.0 - (location - solid_to) / (1.0 - solid_to) };
            canvas.fill(band, with_opacity(colors::CROWN, alpha));
            y += 1.0;
        }
        let rim = shape.stroked(1.0, perry_platform::overlay::LineCap::Butt, Join::Miter, 4.0).flattened(8);
        let mut y = r.min_y() - 1.0;
        while y < r.max_y() + 1.0 {
            let location = ((y + 0.5 - r.min_y()) / r.height).clamp(0.0, 1.0);
            canvas.fill(clip_to_band(&rim, y, y + 1.0), colors::veil(0.16 * location));
            y += 1.0;
        }
    }
}
