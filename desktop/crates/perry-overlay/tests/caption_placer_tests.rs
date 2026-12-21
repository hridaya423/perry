use perry_overlay::caption_placer::{self, DEFAULT_GAP, DEFAULT_MARGIN};
use perry_overlay::theme::rect;
use perry_platform::geometry::{Rect, Size};

const SCREEN: Rect = Rect::new(0.0, 0.0, 1440.0, 900.0);
const SIZE: Size = Size::new(120.0, 32.0);

fn place(size: Size, anchor: Rect, avoiding: &[Rect], preferably: &[Rect], screen: Rect) -> Rect {
    caption_placer::place(size, anchor, avoiding, preferably, screen, DEFAULT_MARGIN, DEFAULT_GAP)
}

#[test]
fn test_prefers_below_when_clear() {
    let anchor = Rect::new(600.0, 300.0, 80.0, 40.0);
    let placed = place(SIZE, anchor, &[], &[], SCREEN);
    assert!((placed.min_y() - (anchor.max_y() + DEFAULT_GAP)).abs() <= 0.5);
    assert!(!rect::intersects(placed, anchor));
}

#[test]
fn test_prefers_below_for_fractional_caption_sizes() {
    let anchor = Rect::new(150.0, 140.0, 100.0, 60.0);
    let placed = place(Size::new(123.6, 25.0), anchor, &[], &[], Rect::new(0.0, 0.0, 400.0, 300.0));
    assert!((placed.min_y() - (anchor.max_y() + DEFAULT_GAP)).abs() <= 0.5);
}

#[test]
fn test_a_caption_moves_to_the_side_without_a_control_under_it() {
    let seven = Rect::new(100.0, 100.0, 36.0, 36.0);
    let four = Rect::new(100.0, 144.0, 36.0, 36.0);
    let eight = Rect::new(144.0, 100.0, 36.0, 36.0);
    let nine = Rect::new(188.0, 100.0, 36.0, 36.0);
    let placed = place(
        Size::new(20.0, 20.0),
        seven,
        &[],
        &[four, eight, nine, Rect::new(100.0, 56.0, 36.0, 36.0)],
        Rect::new(0.0, 0.0, 600.0, 400.0),
    );
    assert!(placed.max_x() < seven.min_x());
}

#[test]
fn test_controls_never_push_a_caption_into_a_screen_corner() {
    let target = Rect::new(280.0, 180.0, 40.0, 40.0);
    let around = [
        Rect::new(240.0, 228.0, 120.0, 60.0),
        Rect::new(240.0, 112.0, 120.0, 60.0),
        Rect::new(328.0, 150.0, 120.0, 100.0),
        Rect::new(152.0, 150.0, 120.0, 100.0),
    ];
    let placed = place(Size::new(60.0, 20.0), target, &[], &around, Rect::new(0.0, 0.0, 600.0, 400.0));
    assert!((placed.mid_x() - target.mid_x()).hypot(placed.mid_y() - target.mid_y()) < 80.0);
}

#[test]
fn test_flips_above_when_bottom_is_crowded() {
    let anchor = Rect::new(600.0, 860.0, 80.0, 40.0);
    let placed = place(SIZE, anchor, &[], &[], SCREEN);
    assert!(placed.max_y() < anchor.min_y());
    assert!(rect::contains_rect(SCREEN, placed));
}

#[test]
fn test_avoids_obstacle_rect() {
    let anchor = Rect::new(600.0, 300.0, 80.0, 40.0);
    let obstacle = Rect::new(540.0, 340.0, 320.0, 60.0);
    let placed = place(SIZE, anchor, &[obstacle], &[], SCREEN);
    assert!(placed.max_y() < anchor.min_y());
    assert!(!rect::intersects(placed, obstacle));
}

#[test]
fn test_never_leaves_screen() {
    let anchor = Rect::new(1390.0, 860.0, 40.0, 30.0);
    let placed = place(SIZE, anchor, &[], &[], SCREEN);
    assert!(rect::contains_rect(SCREEN, placed), "placed {placed:?} must fit {SCREEN:?}");
}

#[test]
fn test_negative_origin_multi_display() {
    let left_screen = Rect::new(-1440.0, 0.0, 1440.0, 900.0);
    let anchor = Rect::new(-1400.0, 300.0, 80.0, 40.0);
    let placed = place(SIZE, anchor, &[], &[], left_screen);
    assert!(rect::contains_rect(left_screen, placed));
    assert!(!rect::intersects(placed, anchor));
}

#[test]
fn test_oversized_caption_centers_on_screen() {
    let placed = place(Size::new(2000.0, 1200.0), Rect::new(600.0, 300.0, 80.0, 40.0), &[], &[], SCREEN);
    assert!((placed.mid_x() - SCREEN.mid_x()).abs() <= 1.0);
    assert!((placed.mid_y() - SCREEN.mid_y()).abs() <= 1.0);
}
