//! `NotchLayoutTests`. `NotchLayout.mode` reads the presentation and the
//! expansion through `ModeInputs`, which the engine fills from its
//! `NotchPresentation` and `NotchExpansion`; a fresh presentation shows
//! interaction and has no current entry.

use perry_overlay::notch_layout::{self, Mode, ModeInputs};
use perry_overlay::theme::rect;
use perry_platform::geometry::{Rect, Size};

const SCREENS: [Size; 5] = [
    Size::new(1728.0, 1117.0),
    Size::new(1512.0, 982.0),
    Size::new(1280.0, 720.0),
    Size::new(1024.0, 640.0),
    Size::new(3840.0, 2160.0),
];

fn fresh() -> ModeInputs {
    ModeInputs { shows_interaction: true, current: None, onboarding_height: None, peek_height: None }
}

#[test]
fn test_focused_height_is_content_plus_chrome() {
    assert_eq!(notch_layout::size(Mode::Focused { content: Some(100.0) }, 32.0, SCREENS[0]), Size::new(440.0, 178.0));
}

#[test]
fn test_hover_only_shrinks_the_notch_when_the_peek_is_showing() {
    let mut inputs = fresh();
    assert_eq!(notch_layout::mode(&inputs, true), Mode::Peek { content: None });
    assert_eq!(notch_layout::mode(&inputs, false), Mode::Workspace);
    inputs.onboarding_height = Some(200.0);
    assert_eq!(notch_layout::mode(&inputs, false), Mode::Onboarding { content: Some(200.0) });
}

#[test]
fn test_onboarding_hugs_its_content() {
    assert_eq!(
        notch_layout::size(Mode::Onboarding { content: Some(200.0) }, 32.0, SCREENS[0]),
        Size::new(560.0, 248.0)
    );
    assert_eq!(notch_layout::size(Mode::Onboarding { content: Some(2000.0) }, 32.0, SCREENS[0]).height, 540.0);
}

/// Top-left coordinates: the visible notch's top is the screen's top, where
/// AppKit asserts `visible.maxY == screen.height`.
#[test]
fn test_every_mode_stays_inside_its_bounds() {
    for screen in SCREENS {
        let cap = notch_layout::cap(screen);
        assert!(cap.width <= 800f64.min(screen.width - 64.0));
        assert!(cap.height <= 540f64.min(screen.height * 0.62));
        let window = notch_layout::window_frame(Rect::new(0.0, 0.0, screen.width, screen.height), screen.width / 2.0);
        let mut modes: Vec<(Mode, f64, (f64, f64))> =
            [None, Some(0.0), Some(40.0), Some(120.0), Some(600.0), Some(10_000.0)]
                .into_iter()
                .map(|c| (Mode::Focused { content: c }, 440.0, (120.0, 340.0)))
                .collect();
        modes.push((Mode::Workspace, 780.0, (220.0, 520.0)));
        for (mode, width, (low, high)) in modes {
            let size = notch_layout::size(mode, 32.0, screen);
            assert_eq!(size.width, width.min(cap.width), "{mode:?} on {screen:?}");
            assert!(size.height >= low.min(cap.height), "{mode:?} on {screen:?}");
            assert!(size.height <= high.min(cap.height), "{mode:?} on {screen:?}");
            let visible = notch_layout::visible_frame(size, window);
            assert!(rect::contains_rect(window, visible), "{mode:?} on {screen:?}");
            assert_eq!(visible.min_y(), 0.0);
        }
    }
}
