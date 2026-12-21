use perry_engine::shortcuts::gesture::{Gesture, KeyboardSystem, ModifierSet as M};
use perry_engine::shortcuts::recorder::{CaptureState, Owner, ShortcutCapture};
use perry_platform::SymbolicHotkey;

fn recording(allows_chords: bool) -> ShortcutCapture {
    let mut capture = ShortcutCapture::new(Gesture::DEFAULT_TALK, Gesture::DEFAULT_TALK, KeyboardSystem::Mac);
    capture.allows_chords = allows_chords;
    capture.perry_owners = vec![Owner { gesture: Gesture::Hold(M::FUNCTION), name: "Dictate anywhere" }];
    capture.system_hotkeys = vec![SymbolicHotkey { key_code: 49, modifiers: 0x40000 }];
    capture.begin();
    capture
}

fn conflict(gesture: Gesture, owner: &str) -> CaptureState {
    CaptureState::Conflict(gesture, owner.into())
}

#[test]
fn test_modifiers_held_and_released_become_a_hold_of_every_key_that_was_down() {
    let mut capture = recording(true);
    capture.flags_changed(M::CONTROL);
    capture.flags_changed(M::of(&[M::CONTROL, M::SHIFT]));
    capture.flags_changed(M::SHIFT);
    capture.flags_changed(M::default());
    assert_eq!(capture.state(), &CaptureState::Captured(Gesture::Hold(M::of(&[M::CONTROL, M::SHIFT]))));
    assert_eq!(capture.saved(), Gesture::Hold(M::of(&[M::CONTROL, M::SHIFT])));
}

#[test]
fn test_a_modifier_and_a_key_become_a_chord() {
    let mut capture = recording(true);
    capture.flags_changed(M::of(&[M::OPTION, M::COMMAND]));
    capture.key_down(2, M::of(&[M::OPTION, M::COMMAND]));
    assert_eq!(capture.state(), &CaptureState::Captured(Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), 2)));
}

#[test]
fn test_a_bare_key_is_ignored_and_holds_need_one_to_three_modifiers() {
    let mut capture = recording(true);
    capture.key_down(2, M::default());
    assert_eq!(capture.state(), &CaptureState::Recording);
    capture.flags_changed(M::of(&[M::CONTROL, M::OPTION, M::COMMAND, M::SHIFT]));
    capture.flags_changed(M::default());
    assert_eq!(capture.state(), &CaptureState::Recording);
    capture.flags_changed(M::of(&[M::OPTION, M::RIGHT_OPTION]));
    capture.flags_changed(M::default());
    assert_eq!(capture.state(), &CaptureState::Captured(Gesture::Hold(M::of(&[M::OPTION, M::RIGHT_OPTION]))));
}

#[test]
fn test_escape_cancels_and_delete_resets_to_the_default() {
    let mut capture = recording(true);
    capture.key_down(53, M::default());
    assert_eq!(capture.state(), &CaptureState::Idle);
    assert_eq!(capture.saved(), Gesture::DEFAULT_TALK);
    let mut reset = ShortcutCapture::new(Gesture::Hold(M::FUNCTION), Gesture::DEFAULT_TALK, KeyboardSystem::Mac);
    reset.begin();
    reset.key_down(51, M::default());
    assert_eq!(reset.saved(), Gesture::DEFAULT_TALK);
}

#[test]
fn test_spotlight_and_full_screen_are_refused_by_name() {
    let mut capture = recording(true);
    capture.key_down(49, M::COMMAND);
    assert_eq!(capture.state(), &CaptureState::Rejected(Gesture::Chord(M::COMMAND, 49), "Spotlight".into()));
    capture.begin();
    capture.key_down(3, M::of(&[M::COMMAND, M::CONTROL]));
    assert_eq!(
        capture.state(),
        &CaptureState::Rejected(Gesture::Chord(M::of(&[M::COMMAND, M::CONTROL]), 3), "macOS full screen".into())
    );
    assert_eq!(capture.saved(), Gesture::DEFAULT_TALK);
}

#[test]
fn test_command_letter_chords_are_refused_because_the_front_app_still_receive_them() {
    let mut capture = recording(true);
    capture.key_down(12, M::COMMAND);
    assert_eq!(
        capture.state(),
        &CaptureState::Refused(
            Gesture::Chord(M::COMMAND, 12),
            "⌘Q is already a shortcut in most apps and in macOS. Pick one with Control or Option.".into()
        )
    );
    capture.begin();
    capture.key_down(13, M::of(&[M::COMMAND, M::SHIFT]));
    assert_eq!(
        capture.state(),
        &CaptureState::Refused(
            Gesture::Chord(M::of(&[M::COMMAND, M::SHIFT]), 13),
            "⇧⌘W is already a shortcut in most apps and in macOS. Pick one with Control or Option.".into()
        )
    );
    capture.begin();
    capture.key_down(18, M::COMMAND);
    assert!(matches!(capture.state(), CaptureState::Refused(..)), "Command and a digit was accepted");
    assert_eq!(capture.saved(), Gesture::DEFAULT_TALK);
}

#[test]
fn test_command_chords_with_control_or_option_stay_allowed() {
    let mut capture = recording(true);
    capture.key_down(12, M::of(&[M::OPTION, M::COMMAND]));
    assert_eq!(capture.state(), &CaptureState::Captured(Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), 12)));
}

#[test]
fn test_conflicts_check_perry_then_mac_os_then_known_apps_and_can_be_overridden() {
    let mut capture = recording(true);
    capture.flags_changed(M::FUNCTION);
    capture.flags_changed(M::default());
    assert_eq!(capture.state(), &conflict(Gesture::Hold(M::FUNCTION), "Dictate anywhere"));
    assert_eq!(capture.saved(), Gesture::DEFAULT_TALK);
    capture.use_anyway();
    assert_eq!(capture.saved(), Gesture::Hold(M::FUNCTION));

    capture.begin();
    capture.key_down(49, M::CONTROL);
    assert_eq!(capture.state(), &conflict(Gesture::Chord(M::CONTROL, 49), "a macOS keyboard shortcut"));
    capture.pick_another();
    capture.key_down(49, M::OPTION);
    assert_eq!(capture.state(), &conflict(Gesture::Chord(M::OPTION, 49), "Raycast and Alfred"));
}

#[test]
fn test_the_talk_recorder_only_takes_holds() {
    let mut capture = recording(false);
    capture.key_down(2, M::of(&[M::OPTION, M::COMMAND]));
    assert_eq!(capture.state(), &CaptureState::Recording);
}

#[test]
fn a_wake_shortcut_another_program_holds_says_so_until_another_is_chosen() {
    let held = Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), 35);
    let mut capture = ShortcutCapture::new(held, held, KeyboardSystem::Windows);
    capture.taken("another app");
    assert_eq!(
        capture.notice().as_deref(),
        Some(format!("{} is taken by another app. Pick another.", held.keys()).as_str())
    );
    assert_eq!(capture.pill_text(), held.keys());
    let other = Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), 31);
    capture.choose(other);
    assert_eq!(capture.state(), &CaptureState::Captured(other));
    assert_eq!(capture.notice(), None);
}
