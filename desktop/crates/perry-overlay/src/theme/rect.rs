//! The `CGRect` operations the overlay's Swift code relies on. `None` stands
//! for `CGRect.null`.

use perry_platform::geometry::{Point, Rect, Size};

pub fn standardized(rect: Rect) -> Rect {
    Rect::new(rect.min_x(), rect.min_y(), rect.width.abs(), rect.height.abs())
}

pub fn inset(rect: Rect, dx: f64, dy: f64) -> Rect {
    let r = standardized(rect);
    Rect::new(r.x + dx, r.y + dy, r.width - 2.0 * dx, r.height - 2.0 * dy)
}

pub fn offset(rect: Rect, dx: f64, dy: f64) -> Rect {
    Rect::new(rect.x + dx, rect.y + dy, rect.width, rect.height)
}

/// `CGRectIntersection`: `None` (`CGRect.null`) when one rectangle ends
/// where the other starts or before, on either axis. A zero-area rectangle
/// strictly inside the other still intersects it.
pub fn intersection(a: Rect, b: Rect) -> Option<Rect> {
    let (a, b) = (standardized(a), standardized(b));
    if a.max_x() <= b.min_x() || b.max_x() <= a.min_x() || a.max_y() <= b.min_y() || b.max_y() <= a.min_y() {
        return None;
    }
    let x0 = a.min_x().max(b.min_x());
    let y0 = a.min_y().max(b.min_y());
    Rect::new(x0, y0, a.max_x().min(b.max_x()) - x0, a.max_y().min(b.max_y()) - y0).into()
}

pub fn intersects(a: Rect, b: Rect) -> bool {
    intersection(a, b).is_some()
}

pub fn union(a: Rect, b: Rect) -> Rect {
    let (a, b) = (standardized(a), standardized(b));
    let x0 = a.min_x().min(b.min_x());
    let y0 = a.min_y().min(b.min_y());
    Rect::new(x0, y0, a.max_x().max(b.max_x()) - x0, a.max_y().max(b.max_y()) - y0)
}

/// `CGRect.contains(CGRect)`: every point of `inner` lies in `outer`, edges included.
pub fn contains_rect(outer: Rect, inner: Rect) -> bool {
    let (o, i) = (standardized(outer), standardized(inner));
    i.min_x() >= o.min_x() && i.max_x() <= o.max_x() && i.min_y() >= o.min_y() && i.max_y() <= o.max_y()
}

pub fn center(rect: Rect) -> Point {
    Point::new(rect.mid_x(), rect.mid_y())
}

pub fn from_center(center: Point, size: Size) -> Rect {
    Rect::new(center.x - size.width / 2.0, center.y - size.height / 2.0, size.width, size.height)
}
