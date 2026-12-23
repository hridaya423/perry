mod shortcuts_support;

use std::sync::Arc;

use perry_engine::preferences::{
    LEGACY_PTT_SHORTCUT, LEGACY_WAKE_SHORTCUT, STORED_DICTATE_GESTURE, STORED_WAKE_GESTURE, TYPE_GESTURE,
    dictate_gesture, set_dictate_gesture, set_wake_gesture, wake_gesture,
};
use perry_engine::shortcuts::gesture::{Gesture, KeyboardSystem, ModifierSet as M};
use perry_engine::shortcuts::hotkey::{
    CMD_KEY, CONTROL_KEY, OPTION_KEY, SHIFT_KEY, carbon_hotkey, update_wake_shortcut,
};
use perry_engine::shortcuts::recorder::{CaptureState, ShortcutCapture};
use perry_engine::shortcuts::role::ShortcutRole;
use perry_platform::SymbolicHotkey;
use perry_platform::defaults::{Defaults, MemoryDefaults};
use perry_platform::testing::global_hotkeys::MemoryGlobalHotkeys;
use shortcuts_support::run;

fn chord(members: &[M], key: u16) -> Gesture {
    Gesture::Chord(M::of(members), key)
}

fn captures(gestures: &[(ShortcutRole, Gesture)], hotkeys: &[SymbolicHotkey]) -> Vec<(ShortcutRole, ShortcutCapture)> {
    ShortcutRole::ALL
        .into_iter()
        .map(|role| (role, role.capture(gestures, hotkeys.to_vec(), KeyboardSystem::Mac)))
        .collect()
}

fn capture_for(
    role: ShortcutRole,
    gestures: &[(ShortcutRole, Gesture)],
    hotkeys: &[SymbolicHotkey],
) -> ShortcutCapture {
    captures(gestures, hotkeys).into_iter().find(|(candidate, _)| *candidate == role).unwrap().1
}

#[test]
fn test_dictate_migrates_each_legacy_value_on_first_read() {
    let defaults = MemoryDefaults::default();
    let table = [
        ("functionHold", Gesture::Hold(M::FUNCTION)),
        ("optionCommandSpace", chord(&[M::OPTION, M::COMMAND], 49)),
        ("capsLockDoubleTap", Gesture::DoubleTap(M::CAPS_LOCK)),
        ("controlOptionCommandHold", Gesture::Hold(M::of(&[M::CONTROL, M::OPTION, M::COMMAND]))),
    ];
    for (legacy, expected) in table {
        defaults.remove(STORED_DICTATE_GESTURE.key);
        LEGACY_PTT_SHORTCUT.set(&defaults, Some(legacy.into()));
        assert_eq!(dictate_gesture(&defaults), expected, "{legacy}");
        assert_eq!(STORED_DICTATE_GESTURE.get(&defaults), Some(expected.raw_value()), "{legacy}");
        assert_eq!(LEGACY_PTT_SHORTCUT.get(&defaults), None, "{legacy}");
        assert_eq!(dictate_gesture(&defaults), expected, "{legacy}");
    }
}

#[test]
fn test_wake_migrates_each_legacy_value_on_first_read() {
    let defaults = MemoryDefaults::default();
    let table = [
        ("optionCommandP", chord(&[M::OPTION, M::COMMAND], 35)),
        ("optionCommandO", chord(&[M::OPTION, M::COMMAND], 31)),
        ("controlCommandP", chord(&[M::CONTROL, M::COMMAND], 35)),
        ("controlCommandO", chord(&[M::CONTROL, M::COMMAND], 31)),
    ];
    for (legacy, expected) in table {
        defaults.remove(STORED_WAKE_GESTURE.key);
        LEGACY_WAKE_SHORTCUT.set(&defaults, Some(legacy.into()));
        assert_eq!(wake_gesture(&defaults), expected, "{legacy}");
        assert_eq!(STORED_WAKE_GESTURE.get(&defaults), Some(expected.raw_value()), "{legacy}");
        assert_eq!(LEGACY_WAKE_SHORTCUT.get(&defaults), None, "{legacy}");
    }
}

#[test]
fn test_defaults_match_the_shortcuts_perry_shipped_with() {
    let defaults = MemoryDefaults::default();
    let wake = chord(&[M::OPTION, M::COMMAND], if cfg!(windows) { 31 } else { 35 });
    assert_eq!(dictate_gesture(&defaults), Gesture::Hold(M::FUNCTION));
    assert_eq!(wake_gesture(&defaults), wake);
    assert_eq!(TYPE_GESTURE.get(&defaults), Gesture::DoubleTap(M::CONTROL));
    defaults.set_object(LEGACY_PTT_SHORTCUT.key, "gone".into());
    defaults.set_object(LEGACY_WAKE_SHORTCUT.key, "gone".into());
    assert_eq!(dictate_gesture(&defaults), Gesture::Hold(M::FUNCTION));
    assert_eq!(wake_gesture(&defaults), wake);
}

#[test]
fn test_a_saved_gesture_beats_a_stale_legacy_value_and_survives_a_round_trip() {
    let defaults = MemoryDefaults::default();
    LEGACY_PTT_SHORTCUT.set(&defaults, Some("functionHold".into()));
    set_dictate_gesture(&defaults, chord(&[M::CONTROL, M::OPTION], 2));
    assert_eq!(dictate_gesture(&defaults), chord(&[M::CONTROL, M::OPTION], 2));
    set_wake_gesture(&defaults, chord(&[M::CONTROL, M::SHIFT, M::COMMAND], 40));
    assert_eq!(wake_gesture(&defaults), chord(&[M::CONTROL, M::SHIFT, M::COMMAND], 40));
    set_dictate_gesture(&defaults, Gesture::DoubleTap(M::CAPS_LOCK));
    assert_eq!(dictate_gesture(&defaults), Gesture::DoubleTap(M::CAPS_LOCK));
    assert_eq!(Gesture::DoubleTap(M::CAPS_LOCK).spoken(), "Double-tap Caps Lock");
}

#[test]
fn test_every_role_conflicts_with_the_other_three_but_not_with_itself() {
    let gestures = [
        (ShortcutRole::Talk, Gesture::Hold(M::of(&[M::CONTROL, M::OPTION]))),
        (ShortcutRole::Type, Gesture::DoubleTap(M::CONTROL)),
        (ShortcutRole::Dictate, Gesture::Hold(M::FUNCTION)),
        (ShortcutRole::Wake, chord(&[M::OPTION, M::COMMAND], 35)),
    ];
    let names = [
        (ShortcutRole::Talk, "Talk to Perry"),
        (ShortcutRole::Type, "Type to Perry"),
        (ShortcutRole::Dictate, "Dictate anywhere"),
        (ShortcutRole::Wake, "Open Perry"),
    ];
    for (role, _) in gestures {
        for ((other, gesture), (_, name)) in gestures.iter().zip(names) {
            let mut capture = capture_for(role, &gestures, &[]);
            capture.choose(*gesture);
            if *other == role {
                assert_eq!(capture.state(), &CaptureState::Captured(*gesture), "{role:?} re-picking its own gesture");
            } else {
                assert_eq!(
                    capture.state(),
                    &CaptureState::Conflict(*gesture, name.into()),
                    "{role:?} picking {other:?}’s gesture"
                );
            }
        }
    }
}

#[test]
fn test_each_recorder_only_captures_the_gestures_its_runtime_can_detect() {
    let mut talk = capture_for(ShortcutRole::Talk, &[], &[]);
    talk.begin();
    talk.key_down(2, M::of(&[M::OPTION, M::COMMAND]));
    assert_eq!(talk.state(), &CaptureState::Recording);
    talk.flags_changed(M::SHIFT);
    talk.flags_changed(M::default());
    assert_eq!(talk.state(), &CaptureState::Captured(Gesture::Hold(M::SHIFT)));

    let mut type_capture = capture_for(ShortcutRole::Type, &[], &[]);
    type_capture.begin();
    type_capture.key_down(2, M::of(&[M::OPTION, M::COMMAND]));
    assert_eq!(type_capture.state(), &CaptureState::Recording);
    type_capture.flags_changed(M::OPTION);
    type_capture.flags_changed(M::default());
    assert_eq!(type_capture.state(), &CaptureState::Captured(Gesture::DoubleTap(M::OPTION)));

    let mut dictate = capture_for(ShortcutRole::Dictate, &[], &[]);
    dictate.begin();
    dictate.flags_changed(M::of(&[M::CONTROL, M::SHIFT]));
    dictate.flags_changed(M::default());
    assert_eq!(dictate.state(), &CaptureState::Captured(Gesture::Hold(M::of(&[M::CONTROL, M::SHIFT]))));
    dictate.begin();
    dictate.key_down(2, M::of(&[M::CONTROL, M::SHIFT]));
    assert_eq!(dictate.state(), &CaptureState::Captured(chord(&[M::CONTROL, M::SHIFT], 2)));

    let mut wake = capture_for(ShortcutRole::Wake, &[], &[]);
    wake.begin();
    wake.flags_changed(M::OPTION);
    wake.flags_changed(M::default());
    assert_eq!(wake.state(), &CaptureState::Recording);
    wake.key_down(2, M::of(&[M::OPTION, M::RIGHT_OPTION, M::COMMAND]));
    assert_eq!(wake.state(), &CaptureState::Captured(chord(&[M::OPTION, M::COMMAND], 2)));
}

#[test]
fn test_mac_os_symbolic_hotkeys_are_checked_for_every_chord_role() {
    let hotkeys = [SymbolicHotkey { key_code: 49, modifiers: 0x40000 }];
    for role in [ShortcutRole::Dictate, ShortcutRole::Wake] {
        let mut capture = capture_for(role, &[], &hotkeys);
        capture.begin();
        capture.key_down(49, M::CONTROL);
        assert_eq!(
            capture.state(),
            &CaptureState::Conflict(Gesture::Chord(M::CONTROL, 49), "a macOS keyboard shortcut".into()),
            "{role:?}"
        );
    }
}

#[test]
fn test_caps_lock_preset_is_accepted_as_a_dictation_choice() {
    let mut capture = capture_for(ShortcutRole::Dictate, &[], &[]);
    capture.choose(Gesture::DoubleTap(M::CAPS_LOCK));
    assert_eq!(capture.state(), &CaptureState::Captured(Gesture::DoubleTap(M::CAPS_LOCK)));
    assert!(ShortcutRole::Dictate.presets(KeyboardSystem::Mac).contains(&Gesture::DoubleTap(M::CAPS_LOCK)));
}

#[test]
fn test_wake_registration_uses_the_saved_chords_key_code_and_carbon_modifiers() {
    run(async {
        let defaults = MemoryDefaults::default();
        let hotkeys = Arc::new(MemoryGlobalHotkeys::default());
        let mut hotkey = None;

        let first = chord(&[M::CONTROL, M::OPTION, M::SHIFT, M::COMMAND], 105);
        update_wake_shortcut(&mut hotkey, hotkeys.clone(), &defaults, first, || {}).unwrap();
        assert_eq!(hotkey.as_ref().unwrap().key_code(), 105);
        assert_eq!(hotkey.as_ref().unwrap().modifiers(), CONTROL_KEY | OPTION_KEY | SHIFT_KEY | CMD_KEY);
        assert_eq!(wake_gesture(&defaults), first);

        let second = chord(&[M::CONTROL, M::OPTION, M::COMMAND], 107);
        update_wake_shortcut(&mut hotkey, hotkeys.clone(), &defaults, second, || {}).unwrap();
        assert_eq!(hotkey.as_ref().unwrap().key_code(), 107);
        assert_eq!(hotkey.as_ref().unwrap().modifiers(), CONTROL_KEY | OPTION_KEY | CMD_KEY);
        assert_eq!(wake_gesture(&defaults), second);

        assert!(
            update_wake_shortcut(&mut hotkey, hotkeys.clone(), &defaults, Gesture::Hold(M::FUNCTION), || {}).is_err()
        );
        assert!(
            update_wake_shortcut(&mut hotkey, hotkeys.clone(), &defaults, chord(&[M::FUNCTION], 96), || {}).is_err()
        );
        assert_eq!(hotkey.as_ref().unwrap().key_code(), 107);
        assert_eq!(wake_gesture(&defaults), second);
    });
}

#[test]
fn test_carbon_mapping_keeps_only_the_modifiers_carbon_knows() {
    assert_eq!(
        carbon_hotkey(chord(&[M::OPTION, M::COMMAND], 35)).map(|(_, modifiers)| modifiers),
        Some(OPTION_KEY | CMD_KEY)
    );
    assert_eq!(
        carbon_hotkey(chord(&[M::OPTION, M::RIGHT_OPTION, M::COMMAND, M::FUNCTION], 123))
            .map(|(_, modifiers)| modifiers),
        Some(OPTION_KEY | CMD_KEY)
    );
    assert_eq!(carbon_hotkey(chord(&[M::CONTROL, M::SHIFT], 40)).map(|(key, _)| key), Some(40));
    assert_eq!(carbon_hotkey(chord(&[M::FUNCTION], 96)), None);
    assert_eq!(carbon_hotkey(Gesture::Hold(M::CONTROL)), None);
    assert_eq!(carbon_hotkey(Gesture::DoubleTap(M::CONTROL)), None);
}
