//! The one logical desktop every rectangle crossing a platform trait lives in.
//!
//! Systems report monitors, windows and pointers in physical pixels of one
//! virtual desktop, each monitor with its own scale. Perry works in logical
//! points with a top-left origin, as AppKit's global screen space does. On a
//! layout with mixed scales those two spaces are not one division apart, so
//! this module places each monitor's logical rectangle the way AppKit does:
//!
//! - the primary monitor's logical origin is its physical origin divided by
//!   its own scale (on Windows the primary sits at 0,0);
//! - every other monitor keeps the edge it shares with an already placed
//!   neighbour, and its offset along that edge in the neighbour's points;
//! - a monitor that touches no placed one keeps its physical origin divided by
//!   its own scale, and moves away from the primary until it overlaps nothing.
//!
//! Inside one monitor a point maps linearly: logical = origin + offset / scale.
//! A rectangle maps through the monitor it overlaps most. Window input
//! monitors, overlay surfaces and everything else in perry-platform that turns
//! system pixels into points must go through [`DesktopLayout`].

use crate::geometry::{Point, Rect};

use super::Display;

/// A monitor as the system reports it, in physical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub id: String,
    pub frame: Rect,
    pub work_area: Rect,
    pub scale: f64,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Placed {
    monitor: Monitor,
    logical: Rect,
}

/// Monitors with their logical rectangles. Primary first, then in the order given.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DesktopLayout {
    placed: Vec<Placed>,
}

const EPSILON: f64 = 1e-6;

fn overlap_length(a_min: f64, a_max: f64, b_min: f64, b_max: f64) -> f64 {
    a_max.min(b_max) - a_min.max(b_min)
}

fn interiors_overlap(a: &Rect, b: &Rect) -> bool {
    overlap_length(a.min_x(), a.max_x(), b.min_x(), b.max_x()) > EPSILON
        && overlap_length(a.min_y(), a.max_y(), b.min_y(), b.max_y()) > EPSILON
}

fn intersection_area(a: &Rect, b: &Rect) -> f64 {
    overlap_length(a.min_x(), a.max_x(), b.min_x(), b.max_x()).max(0.0)
        * overlap_length(a.min_y(), a.max_y(), b.min_y(), b.max_y()).max(0.0)
}

fn distance_squared(rect: &Rect, point: Point) -> f64 {
    let dx = (rect.min_x() - point.x).max(point.x - rect.max_x()).max(0.0);
    let dy = (rect.min_y() - point.y).max(point.y - rect.max_y()).max(0.0);
    dx * dx + dy * dy
}

fn logical_size(monitor: &Monitor) -> (f64, f64) {
    (monitor.frame.width / monitor.scale, monitor.frame.height / monitor.scale)
}

/// The logical rectangle of `monitor` attached to the placed `parent`, if they share an edge.
fn attach(monitor: &Monitor, parent: &Placed) -> Option<(Rect, Point)> {
    let (width, height) = logical_size(monitor);
    let p = &parent.monitor.frame;
    let m = &monitor.frame;
    let l = &parent.logical;
    let s = parent.monitor.scale;
    let shares_vertical = overlap_length(m.min_y(), m.max_y(), p.min_y(), p.max_y()) > EPSILON;
    let shares_horizontal = overlap_length(m.min_x(), m.max_x(), p.min_x(), p.max_x()) > EPSILON;
    let y_along = l.min_y() + (m.min_y() - p.min_y()) / s;
    let x_along = l.min_x() + (m.min_x() - p.min_x()) / s;
    if shares_vertical && (m.min_x() - p.max_x()).abs() < EPSILON {
        return Some((Rect::new(l.max_x(), y_along, width, height), Point::new(1.0, 0.0)));
    }
    if shares_vertical && (m.max_x() - p.min_x()).abs() < EPSILON {
        return Some((Rect::new(l.min_x() - width, y_along, width, height), Point::new(-1.0, 0.0)));
    }
    if shares_horizontal && (m.min_y() - p.max_y()).abs() < EPSILON {
        return Some((Rect::new(x_along, l.max_y(), width, height), Point::new(0.0, 1.0)));
    }
    if shares_horizontal && (m.max_y() - p.min_y()).abs() < EPSILON {
        return Some((Rect::new(x_along, l.min_y() - height, width, height), Point::new(0.0, -1.0)));
    }
    None
}

/// Moves `rect` along `direction` until it overlaps none of `placed`.
fn push_clear(mut rect: Rect, direction: Point, placed: &[Placed]) -> Rect {
    while let Some(blocker) = placed.iter().find(|other| interiors_overlap(&rect, &other.logical)) {
        let b = blocker.logical;
        if direction.x > 0.0 {
            rect.x = b.max_x();
        } else if direction.x < 0.0 {
            rect.x = b.min_x() - rect.width;
        } else if direction.y > 0.0 {
            rect.y = b.max_y();
        } else {
            rect.y = b.min_y() - rect.height;
        }
    }
    rect
}

impl DesktopLayout {
    pub fn new(monitors: Vec<Monitor>) -> Self {
        let mut pending: Vec<Monitor> =
            monitors.into_iter().filter(|monitor| monitor.scale > 0.0 && monitor.frame.width > 0.0).collect();
        let primary_index = pending.iter().position(|monitor| monitor.primary).unwrap_or(0);
        if pending.is_empty() {
            return Self::default();
        }
        let primary = pending.remove(primary_index);
        let (width, height) = logical_size(&primary);
        let origin = Point::new(primary.frame.x / primary.scale, primary.frame.y / primary.scale);
        let mut placed = vec![Placed { logical: Rect::new(origin.x, origin.y, width, height), monitor: primary }];
        while !pending.is_empty() {
            let attached = pending.iter().enumerate().find_map(|(index, monitor)| {
                placed.iter().find_map(|parent| attach(monitor, parent)).map(|a| (index, a))
            });
            let (index, rect, direction) = match attached {
                Some((index, (rect, direction))) => (index, rect, direction),
                None => {
                    let monitor = &pending[0];
                    let (width, height) = logical_size(monitor);
                    let rect =
                        Rect::new(monitor.frame.x / monitor.scale, monitor.frame.y / monitor.scale, width, height);
                    let primary = placed[0].monitor.frame;
                    let dx = monitor.frame.mid_x() - primary.mid_x();
                    let dy = monitor.frame.mid_y() - primary.mid_y();
                    let direction =
                        if dx.abs() >= dy.abs() { Point::new(dx.signum(), 0.0) } else { Point::new(0.0, dy.signum()) };
                    (0, rect, direction)
                }
            };
            let monitor = pending.remove(index);
            let logical = push_clear(rect, direction, &placed);
            placed.push(Placed { monitor, logical });
        }
        Self { placed }
    }

    pub fn monitors(&self) -> impl Iterator<Item = (&Monitor, Rect)> {
        self.placed.iter().map(|placed| (&placed.monitor, placed.logical))
    }

    /// The displays in logical points, primary first.
    pub fn displays(&self) -> Vec<Display> {
        self.placed
            .iter()
            .map(|placed| Display {
                id: placed.monitor.id.clone(),
                frame: placed.logical,
                visible_frame: Self::rect_through(placed, placed.monitor.work_area),
                scale: placed.monitor.scale,
                has_notch: false,
            })
            .collect()
    }

    fn rect_through(placed: &Placed, rect: Rect) -> Rect {
        let scale = placed.monitor.scale;
        Rect::new(
            placed.logical.x + (rect.x - placed.monitor.frame.x) / scale,
            placed.logical.y + (rect.y - placed.monitor.frame.y) / scale,
            rect.width / scale,
            rect.height / scale,
        )
    }

    fn nearest(&self, point: Point, space: impl Fn(&Placed) -> Rect) -> Option<&Placed> {
        self.placed.iter().find(|placed| space(placed).contains(point)).or_else(|| {
            self.placed
                .iter()
                .min_by(|a, b| distance_squared(&space(a), point).total_cmp(&distance_squared(&space(b), point)))
        })
    }

    /// The monitor whose physical frame holds `point`, else the nearest one.
    pub fn monitor_at_physical(&self, point: Point) -> Option<&Monitor> {
        self.nearest(point, |placed| placed.monitor.frame).map(|placed| &placed.monitor)
    }

    pub fn to_logical_point(&self, point: Point) -> Point {
        match self.nearest(point, |placed| placed.monitor.frame) {
            Some(placed) => Point::new(
                placed.logical.x + (point.x - placed.monitor.frame.x) / placed.monitor.scale,
                placed.logical.y + (point.y - placed.monitor.frame.y) / placed.monitor.scale,
            ),
            None => point,
        }
    }

    pub fn to_physical_point(&self, point: Point) -> Point {
        match self.nearest(point, |placed| placed.logical) {
            Some(placed) => Point::new(
                placed.monitor.frame.x + (point.x - placed.logical.x) * placed.monitor.scale,
                placed.monitor.frame.y + (point.y - placed.logical.y) * placed.monitor.scale,
            ),
            None => point,
        }
    }

    fn best_for(&self, rect: Rect, space: impl Fn(&Placed) -> Rect + Copy) -> Option<&Placed> {
        let best = self
            .placed
            .iter()
            .map(|placed| (placed, intersection_area(&space(placed), &rect)))
            .filter(|(_, area)| *area > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(placed, _)| placed);
        best.or_else(|| self.nearest(Point::new(rect.mid_x(), rect.mid_y()), space))
    }

    /// A physical rectangle in logical points, through the monitor it overlaps most.
    pub fn to_logical_rect(&self, rect: Rect) -> Rect {
        match self.best_for(rect, |placed| placed.monitor.frame) {
            Some(placed) => Self::rect_through(placed, rect),
            None => rect,
        }
    }

    /// A logical rectangle in physical pixels, through the monitor it overlaps most.
    pub fn to_physical_rect(&self, rect: Rect) -> Rect {
        match self.best_for(rect, |placed| placed.logical) {
            Some(placed) => {
                let scale = placed.monitor.scale;
                Rect::new(
                    placed.monitor.frame.x + (rect.x - placed.logical.x) * scale,
                    placed.monitor.frame.y + (rect.y - placed.logical.y) * scale,
                    rect.width * scale,
                    rect.height * scale,
                )
            }
            None => rect,
        }
    }

    /// The display whose logical frame holds `point`.
    pub fn display_at(&self, point: Point) -> Option<Display> {
        let index = self.placed.iter().position(|placed| placed.logical.contains(point))?;
        self.displays().into_iter().nth(index)
    }
}

/// The scale X11 toolkits draw at: `Xft.dpi` from the root window's `RESOURCE_MANAGER`
/// divided by 96, else the integer `GDK_SCALE`, else 1. X11 has one scale for every monitor.
pub fn x11_scale(resources: Option<&str>, gdk_scale: Option<&str>) -> f64 {
    let xft = resources.and_then(|resources| {
        resources.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == "Xft.dpi").then(|| value.trim().parse::<f64>().ok()).flatten()
        })
    });
    match xft.filter(|dpi| *dpi > 0.0) {
        Some(dpi) => dpi / 96.0,
        None => gdk_scale
            .and_then(|scale| scale.trim().parse::<u32>().ok())
            .filter(|scale| *scale > 0)
            .map_or(1.0, f64::from),
    }
}
