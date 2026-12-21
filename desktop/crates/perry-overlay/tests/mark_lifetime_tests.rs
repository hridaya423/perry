use perry_overlay::state::{GuidanceOverlay, OverlayState};
use perry_platform::geometry::{Point, Rect};

#[test]
fn test_clicking_a_mark_removes_it_and_leaves_the_others() {
    let settings = GuidanceOverlay::ring_mark(Rect::new(100.0, 100.0, 40.0, 20.0), 8.0, None, None, 6.0);
    let other = GuidanceOverlay::ring_mark(Rect::new(600.0, 600.0, 40.0, 20.0), 8.0, None, None, 6.0);
    let mut state = OverlayState { guidance_overlays: vec![settings, other.clone()], ..OverlayState::default() };
    state.dismiss_marks(Point::new(120.0, 110.0));
    assert_eq!(state.guidance_overlays.iter().map(|o| o.id).collect::<Vec<_>>(), vec![other.id]);
    state.dismiss_marks(Point::new(300.0, 300.0));
    assert_eq!(state.guidance_overlays.iter().map(|o| o.id).collect::<Vec<_>>(), vec![other.id]);
}

#[test]
fn test_a_mark_goes_away_after_its_duration() {
    let mark = GuidanceOverlay::ring_mark(Rect::new(0.0, 0.0, 20.0, 20.0), 8.0, None, None, 0.3);
    let created = mark.created_at;
    let mut state = OverlayState { guidance_overlays: vec![mark], ..OverlayState::default() };
    assert_eq!(state.next_expiry(), Some(created + 0.3));
    assert!(!state.expire(created + 0.1));
    assert_eq!(state.guidance_overlays.len(), 1);
    assert!(state.expire(created + 0.6));
    assert!(state.guidance_overlays.is_empty());
}
