//! Nothing animates at rest except what the Mac animates at rest: an idle
//! scene reports no change and asks to be woken only for the next blink.

mod support;

use perry_overlay::character::{self, Mood, Motion};
use perry_overlay::companion_follower::OverlayScene;
use perry_overlay::eyes::NotchEyes;
use perry_overlay::state::{EyeMood, GuidanceOverlay, OverlayState};
use perry_platform::geometry::{Point, Rect, Size};

const FRAME: Rect = Rect::new(0.0, 0.0, 1440.0, 900.0);

fn scene() -> OverlayScene {
    OverlayScene::new(support::display(FRAME), Point::new(700.0, 400.0))
}

#[test]
fn a_hidden_overlay_with_nothing_on_it_draws_once_and_never_wakes() {
    let mut scene = scene();
    let state = OverlayState::default();
    let first = scene.frame(&state, 0.0, &support::measure);
    assert!(first.list.is_some());
    assert_eq!(first.next_wake, None);
    for t in [0.5, 10.0, 600.0] {
        let frame = scene.frame(&state, t, &support::measure);
        assert_eq!(frame.list, None, "no new frame at {t}");
        assert_eq!(frame.next_wake, None);
    }
}

#[test]
fn a_finished_mark_stops_producing_frames() {
    let mut scene = scene();
    let state = OverlayState {
        guidance_overlays: vec![GuidanceOverlay::ring_mark(Rect::new(500.0, 300.0, 80.0, 30.0), 8.0, None, None, 6.0)],
        ..OverlayState::default()
    };
    let mut now = 0.0;
    let mut frames = 0;
    while let Some(next) = scene.frame(&state, now, &support::measure).next_wake {
        frames += 1;
        assert!(next - now <= 1.0 / 60.0 + 1e-9, "draw-on runs at the display rate");
        now = next;
        assert!(now < 2.0, "draw-on ends");
    }
    assert!(frames > 30, "the draw-on animates: {frames} frames");
    let still = scene.frame(&state, now + 1.0, &support::measure);
    assert_eq!(still.list, None);
    assert_eq!(still.next_wake, None);
}

#[test]
fn a_still_resting_companion_wakes_only_for_its_blink() {
    let mut scene = scene();
    let state = OverlayState { overlay_visible: true, ..OverlayState::default() };
    let mut now = 0.0;
    let mut wakes = Vec::new();
    for _ in 0..400 {
        let frame = scene.frame(&state, now, &support::measure);
        let next = frame.next_wake.expect("a resting companion still blinks");
        wakes.push(next - now);
        now = next;
        if now > 40.0 {
            break;
        }
    }
    let long_sleeps = wakes.iter().filter(|gap| **gap > 1.0).count();
    assert!(long_sleeps >= 5, "it sleeps between blinks: {wakes:?}");
    assert!(wakes.len() < 120, "about one wake per frame of each blink, not 15 a second: {}", wakes.len());
}

#[test]
fn the_still_resting_rig_waits_for_the_next_blink() {
    let mut motion = Motion::new();
    let rig = motion.rig(10.0, Point::new(5.0, 5.0), Mood::Resting, 0.0, false);
    let rig = motion.rig(10.5, Point::new(5.0, 5.0), Mood::Resting, 0.0, false).still_until().map(|t| (t, rig));
    let (until, _) = rig.expect("still");
    assert!(until > 10.5 && until <= character::next_blink_start(10.5) + 1e-9);
}

#[test]
fn resting_eyes_wake_only_for_their_timers() {
    let mut eyes = NotchEyes::new(Some(Size::new(185.0, 32.0)), 3);
    eyes.start(0.0);
    assert!(eyes.frame(340.0, 32.0, 0.0).is_some());
    let next = eyes.next_wake(0.0).expect("a blink is scheduled");
    assert!(next >= 3.2, "nothing runs before the first blink: {next}");
    for t in [0.5, 1.0, 2.0, 3.0] {
        assert!(eyes.frame(340.0, 32.0, t).is_none(), "no new frame at {t}");
    }
}

#[test]
fn asleep_or_paused_eyes_never_wake() {
    let mut asleep = NotchEyes::new(Some(Size::new(185.0, 32.0)), 3);
    asleep.start(0.0);
    asleep.set_mood(EyeMood::Asleep, 0.0);
    asleep.frame(340.0, 32.0, 1.0);
    assert_eq!(asleep.next_wake(1.0), None);
    assert!(asleep.frame(340.0, 32.0, 100.0).is_none());

    let mut locked = NotchEyes::new(Some(Size::new(185.0, 32.0)), 3);
    locked.start(0.0);
    locked.set_locked(true, 0.0);
    assert_eq!(locked.next_wake(0.0), None);
}

#[test]
fn eyes_blink_on_schedule_and_return_to_rest() {
    let mut eyes = NotchEyes::new(Some(Size::new(185.0, 32.0)), 9);
    eyes.start(0.0);
    eyes.frame(340.0, 32.0, 0.0);
    let mut now = 0.0;
    let mut produced = 0;
    while now < 12.0 {
        let Some(next) = eyes.next_wake(now) else { break };
        now = next;
        if eyes.frame(340.0, 32.0, now).is_some() {
            produced += 1;
        }
    }
    assert!(produced > 0, "blinks and glances draw frames");
    assert!(produced < 12.0 as usize * 60 / 4, "but only while they move: {produced}");
    assert_eq!(eyes.mood(), EyeMood::Resting);
}

/// As on the Mac: each blink's `reschedule()` restarts the 45-second sleep
/// timer (`App/Notch/NotchEyes.swift:118-139`, `:153-160`), and blinks come
/// every 3.2 to 7.5 seconds, so resting eyes that blink never fall asleep.
#[test]
fn blinking_eyes_stay_awake_as_on_the_mac() {
    let mut eyes = NotchEyes::new(Some(Size::new(185.0, 32.0)), 5);
    eyes.start(0.0);
    let mut now = 0.0;
    while let Some(next) = eyes.next_wake(now).filter(|next| *next < 300.0) {
        now = next;
        eyes.advance(now);
    }
    assert_eq!(eyes.mood(), EyeMood::Resting);
}
