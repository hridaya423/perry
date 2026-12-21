use perry_overlay::companion_follower::OverlayPointer;
use perry_platform::geometry::{Point, Rect};

#[test]
fn test_publishes_only_for_this_screen_and_real_movement() {
    let mut pointer = OverlayPointer::new(Rect::new(10_000.0, 10_000.0, 800.0, 600.0), Point::new(0.0, 0.0));
    let start = pointer.changes;
    pointer.follow(Point::new(-500.0, 20.0));
    pointer.follow(Point::new(-400.0, 30.0));
    assert_eq!(pointer.changes, start, "a pointer on another screen must not re-render this one");

    pointer.follow(Point::new(10_100.0, 10_100.0));
    assert!(pointer.on_screen);
    let arrived = pointer.changes;
    pointer.follow(Point::new(10_100.2, 10_100.2));
    assert_eq!(pointer.changes, arrived, "sub-half-point moves are dropped");
    pointer.follow(Point::new(10_110.0, 10_100.0));
    assert_eq!(pointer.changes, arrived + 1);
}
