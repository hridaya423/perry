//! `PerryGuidanceOverlay` and its marks
//! (`Packages/PerryOverlay/Sources/PerryOverlay/GuidanceModels.swift`).
//!
//! Coordinates are global and top-left (y grows down), where the Mac uses
//! AppKit's bottom-left space. Marks that sit "below" or "above" an element
//! keep their on-screen side, so their y offsets change sign.

use std::time::{SystemTime, UNIX_EPOCH};

use perry_platform::geometry::{Point, Rect};
use uuid::Uuid;

use crate::state::{GuidanceKind, GuidanceOverlay, GuidanceStyle};
use crate::theme::rect;

fn unix_now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// `PerryGuidancePoint.clamped(to:)`.
pub fn clamp_point(point: Point, bounds: Rect) -> Point {
    Point::new(point.x.max(bounds.min_x()).min(bounds.max_x()), point.y.max(bounds.min_y()).min(bounds.max_y()))
}

/// `PerryGuidanceRect(CGRect)`: the origin is kept and the size made
/// positive, as `CGRect.width` and `.height` are.
pub fn guidance_rect(r: Rect) -> Rect {
    Rect::new(r.x, r.y, r.width.abs(), r.height.abs())
}

/// `PerryGuidanceRect.clamped(to:)`.
pub fn clamp_rect(r: Rect, bounds: Rect) -> Rect {
    rect::intersection(rect::standardized(r), bounds).unwrap_or(Rect::new(bounds.min_x(), bounds.min_y(), 0.0, 0.0))
}

impl GuidanceStyle {
    /// `PerryGuidanceStyle.init` (`GuidanceModels.swift:86-91`).
    pub fn new(accent_hex: Option<&str>, line_width: f64, fill_opacity: f64, caption: Option<&str>) -> Self {
        Self {
            accent_hex: accent_hex.map(str::to_owned),
            line_width: line_width.clamp(1.0, 48.0),
            fill_opacity: fill_opacity.clamp(0.0, 0.65),
            caption: caption.map(str::trim).filter(|c| !c.is_empty()).map(str::to_owned),
        }
    }
}

impl Default for GuidanceStyle {
    fn default() -> Self {
        Self::new(None, 5.0, 0.12, None)
    }
}

impl GuidanceOverlay {
    /// `PerryGuidanceOverlay.init` (`GuidanceModels.swift:104-120`).
    pub fn new(
        kind: GuidanceKind,
        points: Vec<Point>,
        rect: Option<Rect>,
        style: GuidanceStyle,
        duration: f64,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind,
            points,
            rect,
            style,
            duration: duration.clamp(0.2, 60.0),
            created_at: unix_now(),
            nearby_controls: None,
        }
    }

    /// `screenBounds`; `None` for `CGRect.null`.
    pub fn screen_bounds(&self) -> Option<Rect> {
        match self.kind {
            GuidanceKind::Rectangle | GuidanceKind::Ellipse => self.rect.map(rect::standardized),
            GuidanceKind::Scribble => {
                let first = self.points.first()?;
                Some(self.points[1..].iter().fold(Rect::new(first.x, first.y, 0.0, 0.0), |partial, p| {
                    rect::union(partial, Rect::new(p.x, p.y, 0.0, 0.0))
                }))
            }
        }
    }

    pub fn clamped(&self, bounds: Rect) -> Self {
        Self {
            points: self.points.iter().map(|p| clamp_point(*p, bounds)).collect(),
            rect: self.rect.map(|r| clamp_rect(r, bounds)),
            ..self.clone()
        }
    }

    pub fn translated(&self, delta: Point) -> Self {
        Self {
            points: self.points.iter().map(|p| Point::new(p.x + delta.x, p.y + delta.y)).collect(),
            rect: self.rect.map(|r| Rect::new(r.x + delta.x, r.y + delta.y, r.width, r.height)),
            nearby_controls: self
                .nearby_controls
                .as_ref()
                .map(|c| c.iter().map(|r| rect::offset(*r, delta.x, delta.y)).collect()),
            ..self.clone()
        }
    }

    pub fn scribble(
        points: &[Point],
        accent_hex: Option<&str>,
        line_width: f64,
        caption: Option<&str>,
        duration: f64,
    ) -> Self {
        Self::new(
            GuidanceKind::Scribble,
            points.to_vec(),
            None,
            GuidanceStyle::new(accent_hex, line_width, 0.0, caption),
            duration,
        )
    }

    pub fn rectangle(
        r: Rect,
        accent_hex: Option<&str>,
        line_width: f64,
        fill_opacity: f64,
        caption: Option<&str>,
        duration: f64,
    ) -> Self {
        Self::new(
            GuidanceKind::Rectangle,
            Vec::new(),
            Some(rect::standardized(guidance_rect(r))),
            GuidanceStyle::new(accent_hex, line_width, fill_opacity, caption),
            duration,
        )
    }

    pub fn ellipse(
        r: Rect,
        accent_hex: Option<&str>,
        line_width: f64,
        fill_opacity: f64,
        caption: Option<&str>,
        duration: f64,
    ) -> Self {
        Self::new(
            GuidanceKind::Ellipse,
            Vec::new(),
            Some(rect::standardized(guidance_rect(r))),
            GuidanceStyle::new(accent_hex, line_width, fill_opacity, caption),
            duration,
        )
    }

    /// `pointMark(center:)` (`GuidanceModels.swift:207-224`): a 13-point
    /// circle with a leader from the lower left.
    pub fn point_mark(center: Point, accent_hex: Option<&str>, caption: Option<&str>, duration: f64) -> Self {
        let radius = 13.0;
        let start_angle = -std::f64::consts::PI * 0.75;
        let mut points = vec![
            Point::new(center.x - 34.0, center.y + 48.0),
            Point::new(center.x + radius * start_angle.cos(), center.y - radius * start_angle.sin()),
        ];
        for i in 1..=16 {
            let theta = start_angle + f64::from(i) / 16.0 * 2.0 * std::f64::consts::PI;
            points.push(Point::new(center.x + radius * theta.cos(), center.y - radius * theta.sin()));
        }
        Self::scribble(&points, accent_hex, 4.5, caption, duration)
    }

    /// `arrowMark(to:)` (`GuidanceModels.swift:226-243`): an arrow from below
    /// whose head stops 4 points short of the element.
    pub fn arrow_mark(to: Rect, accent_hex: Option<&str>, caption: Option<&str>, duration: f64) -> Self {
        let r = rect::standardized(to);
        let tip = Point::new(r.mid_x(), r.max_y() + 4.0);
        let tail = Point::new(r.mid_x(), r.max_y() + 40.0);
        Self::scribble(
            &[tail, tip, Point::new(tip.x - 6.5, tip.y + 12.0), tip, Point::new(tip.x + 6.5, tip.y + 12.0)],
            accent_hex,
            5.0,
            caption,
            duration,
        )
    }

    /// `underlineMark(below:)` (`GuidanceModels.swift:245-258`).
    pub fn underline_mark(below: Rect, accent_hex: Option<&str>, caption: Option<&str>, duration: f64) -> Self {
        let r = rect::standardized(below);
        Self::scribble(
            &[Point::new(r.min_x(), r.max_y() + 4.0), Point::new(r.max_x(), r.max_y() + 4.0)],
            accent_hex,
            4.0,
            caption,
            duration,
        )
    }

    /// `ringMark(around:padding:)` (`GuidanceModels.swift:260-273`).
    pub fn ring_mark(
        around: Rect,
        padding: f64,
        accent_hex: Option<&str>,
        caption: Option<&str>,
        duration: f64,
    ) -> Self {
        Self::ellipse(rect::inset(around, -padding, -padding), accent_hex, 4.0, 0.05, caption, duration)
    }
}
