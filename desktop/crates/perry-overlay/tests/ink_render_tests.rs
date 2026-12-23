//! `InkRenderTests`: the real overlay scene, rasterized in software at 2x.
//! Coordinates are top-left, so a target the Swift test moves up by 120
//! points (AppKit) moves by -120 here.

mod support;

use perry_overlay::companion_follower::{OverlayScene, space};
use perry_overlay::state::{GuidanceOverlay, OverlayState};
use perry_overlay::theme::rect;
use perry_platform::geometry::{Point, Rect};
use perry_platform::overlay::DisplayList;
use tiny_skia::Pixmap;

const FRAME: Rect = Rect::new(0.0, 0.0, 400.0, 300.0);
const TARGET: Rect = Rect::new(150.0, 100.0, 100.0, 60.0);
const SCALE: f64 = 2.0;

struct Overlay {
    scene: OverlayScene,
    state: OverlayState,
    list: DisplayList,
}

impl Overlay {
    fn show() -> Self {
        let state = OverlayState { overlay_visible: true, ..OverlayState::default() };
        let mut overlay = Self {
            scene: OverlayScene::new(support::display(FRAME), Point::new(5_000.0, 5_000.0)),
            state,
            list: DisplayList::default(),
        };
        overlay.run_until(0.3);
        overlay
    }

    fn run_until(&mut self, until: f64) {
        let mut now = 0.0;
        loop {
            let frame = self.scene.frame(&self.state, now, &support::measure);
            if let Some(list) = frame.list {
                self.list = list;
            }
            match frame.next_wake {
                Some(next) if next <= until => now = next,
                _ => break,
            }
        }
        if let Some(list) = self.scene.frame(&self.state, until, &support::measure).list {
            self.list = list;
        }
    }

    fn pixmap(&self) -> Pixmap {
        support::render(&self.list, FRAME.width, FRAME.height, SCALE, None)
    }
}

#[test]
fn test_marks_added_while_the_overlay_is_showing_get_drawn() {
    let mut overlay = Overlay::show();
    assert_eq!(support::count_pixels(&overlay.pixmap(), 2, support::is_ink), 0);
    overlay.state.guidance_overlays = vec![
        GuidanceOverlay::ring_mark(TARGET, 8.0, Some("#9CCBB6"), None, 6.0),
        GuidanceOverlay::arrow_mark(rect::offset(TARGET, 0.0, -120.0), Some("#9CCBB6"), None, 6.0),
    ];
    overlay.run_until(1.8);
    let pixmap = overlay.pixmap();
    pixmap.save_png(support::evidence("ink-render-marks@2x.png")).unwrap();
    assert!(support::count_pixels(&pixmap, 2, support::is_ink) > 60);
}

#[test]
fn test_a_mark_caption_sits_beside_its_mark_without_covering_it() {
    let mut overlay = Overlay::show();
    overlay.state.guidance_overlays =
        vec![GuidanceOverlay::ring_mark(TARGET, 8.0, Some("#9CCBB6"), Some("Per cent"), 6.0)];
    overlay.run_until(1.3);
    let ring = space::local_rect(rect::inset(TARGET, -8.0, -8.0), FRAME);
    let caption = support::pixel_bounds(&overlay.pixmap(), SCALE, support::is_caption).expect("a caption is drawn");
    assert!(!rect::intersects(caption, ring), "{caption:?} covers {ring:?}");
    assert!((caption.mid_x() - ring.mid_x()).abs() <= 6.0);
    assert!(caption.min_y() - ring.max_y() < 24.0);
}

#[test]
fn test_a_guide_step_label_sits_beside_its_control_without_covering_it() {
    let mut overlay = Overlay::show();
    overlay.state.control_glow_label = Some("Click Appearance".into());
    overlay.state.control_glow_rect = Some(TARGET);
    overlay.run_until(1.3);
    let control = space::local_rect(TARGET, FRAME);
    let caption = support::pixel_bounds(&overlay.pixmap(), SCALE, support::is_caption).expect("a label is drawn");
    assert!(!rect::intersects(caption, control), "{caption:?} covers {control:?}");
    assert!((caption.mid_x() - control.mid_x()).abs() <= 6.0);
}

#[test]
fn test_a_point_mark_is_big_enough_to_see() {
    let mut overlay = Overlay::show();
    overlay.state.guidance_overlays =
        vec![GuidanceOverlay::point_mark(Point::new(TARGET.mid_x(), TARGET.mid_y()), Some("#9CCBB6"), None, 6.0)];
    overlay.run_until(1.8);
    let ink = support::pixel_bounds(&overlay.pixmap(), SCALE, support::is_ink).expect("ink is drawn");
    assert!(ink.width > 40.0);
    assert!(ink.height > 55.0);
}
