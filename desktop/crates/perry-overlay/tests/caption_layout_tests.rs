mod support;

use perry_overlay::caption_layer::{caption_layout, local_mark_rects};
use perry_overlay::state::{GuidanceOverlay, OverlayState};
use perry_overlay::theme::rect;
use perry_platform::geometry::Rect;

#[test]
fn test_captions_of_neighbouring_marks_neither_overlap_nor_cover_a_mark() {
    let screen = Rect::new(0.0, 0.0, 800.0, 600.0);
    let left = Rect::new(300.0, 300.0, 60.0, 40.0);
    let state = OverlayState {
        guidance_overlays: vec![
            GuidanceOverlay::ring_mark(left, 8.0, None, Some("Seven"), 6.0),
            GuidanceOverlay::ring_mark(rect::offset(left, 64.0, 0.0), 8.0, None, Some("Eight"), 6.0),
        ],
        control_glow_rect: Some(rect::offset(left, 0.0, -60.0)),
        control_glow_label: Some("Click Four".into()),
        ..OverlayState::default()
    };

    let layout = caption_layout(&state, &support::display(screen));
    let captions: Vec<Rect> =
        layout.step_label.into_iter().chain(layout.mark_captions.values().flatten().copied()).collect();
    assert_eq!(captions.len(), 3);
    for (i, a) in captions.iter().enumerate() {
        for b in &captions[i + 1..] {
            assert!(!rect::intersects(*a, *b), "{a:?} overlaps {b:?}");
        }
        for mark in local_mark_rects(&state, screen) {
            assert!(!rect::intersects(*a, mark), "{a:?} covers {mark:?}");
        }
    }
    assert_eq!(layout.obstacles.len(), 6);
}
