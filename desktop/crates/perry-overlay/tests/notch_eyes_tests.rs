mod support;

use perry_overlay::character::Mood;
use perry_overlay::eyes::{self, EyeScheduler, NotchEyes};
use perry_overlay::ink_stroke::SplitMix64;
use perry_overlay::state::{BuddyState, EyeMood, VoicePhase};
use perry_overlay::theme::{paint::Canvas, srgb};
use perry_platform::geometry::Size;

fn within(range: (f64, f64), value: f64) -> bool {
    (range.0..=range.1).contains(&value)
}

#[test]
fn test_schedule_stays_in_range_and_never_runs_while_paused() {
    let mut rng = SplitMix64::from_state(7);
    let mut scheduler = EyeScheduler::default();
    let mut doubles = 0;
    for _ in 0..2000 {
        let blink = scheduler.next_blink(EyeMood::Resting, &mut rng).unwrap();
        assert!(within(eyes::BLINK_RANGE, blink.delay));
        if blink.double {
            doubles += 1;
        }
        assert!(within(eyes::GLANCE_RANGE, scheduler.next_glance(EyeMood::Resting, &mut rng).unwrap()));
        assert!(within(eyes::WORKING_GLANCE_RANGE, scheduler.next_glance(EyeMood::Working, &mut rng).unwrap()));
    }
    assert!((f64::from(doubles) / 2000.0 - eyes::DOUBLE_BLINK_CHANCE).abs() <= 0.03);
    for mood in [EyeMood::NeedsYou, EyeMood::Asleep] {
        assert!(scheduler.next_blink(mood, &mut rng).is_none());
        assert!(scheduler.next_glance(mood, &mut rng).is_none());
    }
    scheduler.paused = true;
    for mood in EyeMood::ALL {
        assert!(scheduler.next_blink(mood, &mut rng).is_none());
        assert!(scheduler.next_glance(mood, &mut rng).is_none());
    }
}

#[test]
fn test_moods_map_from_voice_and_task_state() {
    assert_eq!(EyeMood::from_mood(Mood::new(VoicePhase::Listening, BuddyState::Idle)), EyeMood::Listening);
    assert_eq!(EyeMood::from_mood(Mood::new(VoicePhase::Idle, BuddyState::Acting)), EyeMood::Working);
    assert_eq!(EyeMood::from_mood(Mood::new(VoicePhase::Processing, BuddyState::Idle)), EyeMood::Working);
    assert_eq!(EyeMood::from_mood(Mood::new(VoicePhase::Idle, BuddyState::AwaitingApproval)), EyeMood::NeedsYou);
    assert_eq!(EyeMood::from_mood(Mood::new(VoicePhase::Idle, BuddyState::Idle)), EyeMood::Resting);
}

/// Each state in a 340 by 48 frame over the Swift test's backdrop, settled.
/// On a notchless screen the plate shows only while the mood is active.
#[test]
fn test_render_each_state() {
    let states = [
        ("resting", EyeMood::Resting, false),
        ("hover", EyeMood::Resting, true),
        ("listening", EyeMood::Listening, false),
        ("working", EyeMood::Working, false),
        ("needs-you", EyeMood::NeedsYou, false),
        ("asleep", EyeMood::Asleep, false),
    ];
    let backdrop = srgb(0.80, 0.83, 0.88);
    for (name, mood, hover) in states {
        for notch in [Some(Size::new(185.0, 32.0)), None] {
            let mut model = NotchEyes::new(notch, 1);
            model.set_mood(mood, 0.0);
            if hover {
                model.hover(true, 0.0);
            }
            let height = notch.map_or(24.0, |n| n.height);
            let mut canvas = Canvas::new();
            model.draw(&mut canvas, 340.0, height, 2.0);
            let list = canvas.into_list();
            let expect_plate = notch.is_some() || mood.is_active();
            assert_eq!(!list.items.is_empty(), expect_plate, "{name} {notch:?}");
            for scale in [1.0, 2.0, 3.0] {
                let pixmap = support::render(&list, 340.0, 48.0, scale, Some(backdrop));
                let plate = support::count_pixels(&pixmap, 1, |c| c[0] < 0.05 && c[1] < 0.05 && c[2] < 0.05);
                assert_eq!(plate > 0, expect_plate, "{name} {notch:?}");
                let kind = if notch.is_some() { "notch" } else { "pill" };
                pixmap.save_png(support::evidence(&format!("eyes-{kind}-{name}@{scale}x.png"))).unwrap();
            }
        }
    }
}
