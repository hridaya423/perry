use std::collections::HashSet;

use perry_overlay::character::{
    self, BLEND_LENGTH, CELEBRATION_LENGTH, Face, MAX_LEAN, Mood, Rig, SLEEP_AFTER, blink_openness,
};
use perry_overlay::state::{BuddyState, VoicePhase};
use perry_platform::geometry::Point;

fn rig(mood: Mood, mood_age: f64, time: f64) -> Rig {
    Rig::new(mood, mood_age, time)
}

#[test]
fn test_only_a_resting_character_falls_asleep() {
    let still = SLEEP_AFTER + 1.0;
    assert_eq!(Rig { still_for: still, ..rig(Mood::Resting, 0.0, 0.0) }.pose().face, Face::Asleep);
    assert_ne!(Rig { still_for: still, ..rig(Mood::NeedsYou, 0.0, 0.0) }.pose().face, Face::Asleep);
    assert_ne!(Rig { still_for: still - 2.0, ..rig(Mood::Resting, 0.0, 0.0) }.pose().face, Face::Asleep);
}

#[test]
fn test_reduced_motion_removes_travel_bounce_and_stretch() {
    for mood in Mood::ALL {
        let pose = Rig {
            previous_mood: Some(Mood::Resting),
            velocity: Point::new(3000.0, -900.0),
            acceleration: Point::new(-40_000.0, 0.0),
            mic_level: 0.8,
            reduce_motion: true,
            ..rig(mood, 0.1, 7.3)
        }
        .pose();
        assert_eq!(pose.lean, 0.0, "{mood:?}");
        assert_eq!(pose.hop, 0.0, "{mood:?}");
        assert_eq!(pose.stretch, 1.0, "{mood:?}");
        assert_eq!(pose.trail, Point::default(), "{mood:?}");
        assert_eq!(pose.status_scale, 1.0, "{mood:?}");
    }
}

#[test]
fn test_lean_and_stretch_stay_bounded_at_any_speed() {
    let pose = Rig {
        velocity: Point::new(90_000.0, 0.0),
        acceleration: Point::new(-900_000.0, 0.0),
        ..rig(Mood::Resting, 0.0, 0.0)
    }
    .pose();
    assert!(pose.lean.abs() <= MAX_LEAN);
    assert!(pose.stretch < 1.2);
}

#[test]
fn test_celebration_hop_lands_when_it_ends() {
    let mid = rig(Mood::Celebrating, CELEBRATION_LENGTH / 2.0, 1.0).pose();
    let done = rig(Mood::Celebrating, CELEBRATION_LENGTH * 3.0, 9.0).pose();
    assert!(mid.hop > 0.5);
    assert!(done.hop.abs() <= 0.0001);
}

#[test]
fn test_eyes_are_open_almost_all_the_time() {
    let samples: Vec<f64> = (0..120 * 60).map(|i| blink_openness(f64::from(i) / 60.0)).collect();
    let closed_share = samples.iter().filter(|o| **o < 0.5).count() as f64 / samples.len() as f64;
    assert!(closed_share > 0.0);
    assert!(closed_share < 0.05);
}

#[test]
fn test_voice_state_outranks_task_state() {
    assert_eq!(Mood::new(VoicePhase::Listening, BuddyState::Acting), Mood::Listening);
    assert_eq!(Mood::new(VoicePhase::Responding, BuddyState::Success), Mood::Speaking);
    assert_eq!(Mood::new(VoicePhase::Idle, BuddyState::AwaitingApproval), Mood::NeedsYou);
    assert_eq!(Mood::new(VoicePhase::Idle, BuddyState::Blocked), Mood::NeedsYou);
}

#[test]
fn test_mood_changes_blend_instead_of_cutting() {
    let eye = |age: f64| Rig { previous_mood: Some(Mood::Resting), ..rig(Mood::Celebrating, age, 1.0) }.pose().eye;
    assert_eq!(eye(0.0), Face::Open.eye());
    assert_eq!(eye(BLEND_LENGTH), Face::Happy.eye());
    let halfway = eye(BLEND_LENGTH / 2.0);
    assert_ne!(halfway, Face::Open.eye());
    assert_ne!(halfway, Face::Happy.eye());
}

#[test]
fn test_every_mood_has_its_own_still_signature() {
    let signatures: Vec<String> = Mood::ALL
        .iter()
        .map(|mood| {
            let pose = Rig {
                still_for: if *mood == Mood::Sleeping { 60.0 } else { 0.0 },
                reduce_motion: true,
                ..rig(*mood, 5.0, 5.0)
            }
            .pose();
            format!("{:?} {} {}", pose.eye, pose.mouth.width > 0.0, pose.status.kind())
        })
        .collect();
    assert_eq!(signatures.iter().collect::<HashSet<_>>().len(), Mood::ALL.len(), "{}", signatures.join("\n"));
}

#[test]
fn test_idle_resting_is_still() {
    let times: Vec<f64> =
        (0..).map(|i| f64::from(i) * 0.37).take_while(|t| *t < 30.0).filter(|t| blink_openness(*t) == 1.0).collect();
    let poses: Vec<character::Pose> =
        times.iter().map(|t| Rig { still_for: 10.0, ..rig(Mood::Resting, 10.0, *t) }.pose()).collect();
    assert!(poses.len() > 40);
    assert!(poses.iter().all(|p| *p == poses[0]));
}
