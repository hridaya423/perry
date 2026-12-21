mod support;

use perry_overlay::ink_layer;
use perry_overlay::theme::colors;
use perry_overlay::theme::paint::Canvas;
use perry_platform::geometry::Rect;

#[test]
fn the_settled_guide_glow_decays_smoothly_like_the_mac_reference() {
    let frame = Rect::new(20.0, 20.0, 160.0, 140.0);
    let mut canvas = Canvas::new();
    ink_layer::draw_control_glow(&mut canvas, frame, colors::ACCENT, 1.0, false);
    let pixmap = support::render(&canvas.into_list(), 200.0, 180.0, 2.0, None);
    let alpha = |depth: f64| support::pixel(&pixmap, ((frame.x + depth) * 2.0) as u32, (frame.mid_y() * 2.0) as u32)[3];
    assert!(alpha(0.5) > 0.75, "border {}", alpha(0.5));
    for (depth, low, high) in [(4.0, 0.5, 0.7), (8.0, 0.35, 0.5), (11.0, 0.25, 0.38), (14.0, 0.2, 0.32), (20.0, 0.03, 0.15)] {
        assert!((low..=high).contains(&alpha(depth)), "depth {depth}: {}", alpha(depth));
    }
    let inner: Vec<f64> = (3..=32).map(|d| alpha(f64::from(d))).collect();
    for pair in inner.windows(2) {
        assert!(pair[1] <= pair[0] + 0.02, "the glow brightens inward: {inner:?}");
        assert!(pair[0] - pair[1] < 0.06, "a hard inner edge: {inner:?}");
    }
    assert!(inner.last().is_some_and(|a| *a < 0.02), "{inner:?}");
}
