//! `MarkGeometryTests`, in top-left coordinates: where Swift asserts a mark
//! sits below an element with `y < minY` (AppKit, y up), this asserts `y > maxY`.

use std::collections::HashSet;

use perry_overlay::ink_stroke;
use perry_overlay::state::{GuidanceKind, GuidanceOverlay};
use perry_overlay::theme::rect;
use perry_platform::geometry::{Point, Rect};

const ELEMENT: Rect = Rect::new(400.0, 300.0, 90.0, 30.0);

#[test]
fn test_point_mark_produces_a_non_degenerate_dot_and_leader() {
    let overlay = GuidanceOverlay::point_mark(Point::new(445.0, 315.0), None, None, 6.0);
    let cg = &overlay.points;
    assert_eq!(overlay.kind, GuidanceKind::Scribble);
    let distinct: HashSet<(u64, u64)> = cg.iter().map(|p| (p.x.to_bits(), p.y.to_bits())).collect();
    assert!(distinct.len() > 2);
    for p in &cg[1..] {
        let d = (p.x - 445.0).hypot(p.y - 315.0);
        assert!((10.0..=16.0).contains(&d), "{d}");
    }
    assert!((cg[0].x - 445.0).hypot(cg[0].y - 315.0) > 50.0);
    assert!(cg[0].x < 445.0 && cg[0].y > 315.0);
}

#[test]
fn test_arrow_mark_ends_in_a_head_short_of_the_element() {
    let overlay = GuidanceOverlay::arrow_mark(ELEMENT, None, None, 6.0);
    let cg = &overlay.points;
    assert_eq!(cg.len(), 5);
    assert_eq!(cg[1], cg[3]);
    for p in cg {
        assert!(p.y > ELEMENT.max_y());
    }
    assert!(cg[1].y < cg[2].y && cg[1].y < cg[4].y);
}

#[test]
fn test_underline_mark_sits_below_the_element() {
    let overlay = GuidanceOverlay::underline_mark(ELEMENT, None, None, 6.0);
    for p in &overlay.points {
        assert!(p.y > ELEMENT.max_y());
        assert!(p.x >= ELEMENT.min_x() && p.x <= ELEMENT.max_x());
    }
}

#[test]
fn test_ring_mark_is_a_padded_ellipse() {
    let overlay = GuidanceOverlay::ring_mark(ELEMENT, 8.0, None, None, 6.0);
    assert_eq!(overlay.kind, GuidanceKind::Ellipse);
    let r = overlay.rect.unwrap();
    assert!(r.min_x() == ELEMENT.min_x() - 8.0 && r.min_y() == ELEMENT.min_y() - 8.0);
    assert!(r.width == ELEMENT.width + 16.0 && r.height == ELEMENT.height + 16.0);
}

#[test]
fn test_ellipse_ink_is_a_closed_deterministic_loop_inside_the_rect() {
    let r = Rect::new(0.0, 0.0, 100.0, 50.0);
    let a = ink_stroke::ellipse(r, 14, 1);
    let b = ink_stroke::ellipse(r, 14, 1);
    assert_eq!(a, b);
    assert!(a.len() > 14);
    for p in &a {
        assert!(rect::inset(r, -2.0, -2.0).contains(*p));
    }
    let (first, last) = (a.first().unwrap(), a.last().unwrap());
    assert!((last.x - first.x).hypot(last.y - first.y) < 3.0);
}
