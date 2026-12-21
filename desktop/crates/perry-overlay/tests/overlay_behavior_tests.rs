//! Behavior the Swift tests leave unchecked: reduced motion on the eyes,
//! pausing, the fixed selection label, the glow pulse ending, and the
//! bubble expiry guards one at a time.

mod support;

use perry_overlay::eyes::NotchEyes;
use perry_overlay::ink_layer;
use perry_overlay::theme::paint::Canvas;
use perry_platform::geometry::{Rect, Size};

#[test]
fn hover_with_reduced_motion_swells_without_looking_or_animating() {
    let mut eyes = NotchEyes::new(Some(Size::new(185.0, 32.0)), 1);
    eyes.set_reduce_motion(true, 0.0);
    eyes.hover(true, 0.0);
    assert!(eyes.snapshot().swollen);
    assert_eq!(eyes.snapshot().look, Size::default());
    assert_eq!(eyes.next_wake(0.0), None, "no animation and no timers");
}

#[test]
fn hover_looks_towards_the_pointer() {
    let mut eyes = NotchEyes::new(Some(Size::new(185.0, 32.0)), 1);
    eyes.hover(true, 0.0);
    assert_eq!(eyes.snapshot().look, Size::new(-2.0, 1.0));
    eyes.hover(false, 1.0);
    assert_eq!(eyes.snapshot().look, Size::default());
    assert!(!eyes.snapshot().swollen);
}

#[test]
fn low_power_and_sleeping_screens_stop_blinking() {
    for pause in [0, 1, 2] {
        let mut eyes = NotchEyes::new(Some(Size::new(185.0, 32.0)), 1);
        eyes.start(0.0);
        assert!(eyes.next_wake(0.0).is_some());
        match pause {
            0 => eyes.set_low_power(true, 0.0),
            1 => eyes.set_screens_asleep(true, 0.0),
            _ => eyes.set_locked(true, 0.0),
        }
        assert_eq!(eyes.next_wake(0.0), None, "pause {pause}");
    }
}

#[test]
fn stop_cancels_every_timer() {
    let mut eyes = NotchEyes::new(Some(Size::new(185.0, 32.0)), 1);
    eyes.start(0.0);
    eyes.stop();
    assert_eq!(eyes.next_wake(0.0), None);
}

#[test]
fn the_selection_label_sits_centred_above_its_rect() {
    let local = Rect::new(300.0, 200.0, 100.0, 50.0);
    let mut canvas = Canvas::new();
    ink_layer::draw_snapped_highlight(&mut canvas, local, Some("Chart"), &support::measure);
    let pixmap = support::render(&canvas.into_list(), 800.0, 600.0, 1.0, None);
    let chip = support::pixel_bounds(&pixmap, 1.0, |c| c[3] > 0.6 && c[0] < 0.1 && c[1] < 0.1 && c[2] < 0.1)
        .expect("a label chip");
    assert!((chip.mid_x() - local.mid_x()).abs() <= 1.0, "{chip:?}");
    assert!((chip.mid_y() - (local.min_y() - 14.0)).abs() <= 1.0, "{chip:?}");
}

#[test]
fn the_glow_pulses_four_times_then_holds() {
    let (_, running) = ink_layer::glow_pulse(0.82 * 3.9, false);
    assert!(running);
    assert_eq!(ink_layer::glow_pulse(0.82 * 4.0, false), (1.0, false));
    assert_eq!(ink_layer::glow_pulse(0.0, true), (1.0, false));
}

#[test]
fn resetting_the_same_bubble_text_cancels_its_expiry() {
    let mut state = perry_overlay::state::OverlayState::default();
    state.set_task_bubble_text(Some("Answer ready".into()));
    state.expire_task_bubble(0.05, 100.0);
    state.set_task_bubble_text(Some("Answer ready".into()));
    assert!(!state.expire(100.2));
    assert_eq!(state.task_bubble_text.as_deref(), Some("Answer ready"));
}

#[test]
fn an_expiry_spares_text_written_straight_to_the_field() {
    let mut state = perry_overlay::state::OverlayState::default();
    state.set_task_bubble_text(Some("First sentence.".into()));
    state.expire_task_bubble(0.05, 100.0);
    state.task_bubble_text = Some("Second sentence.".into());
    assert!(!state.expire(100.2));
    assert_eq!(state.task_bubble_text.as_deref(), Some("Second sentence."));
}
