use perry_engine::shortcuts::gesture::{Gesture, KeyboardSystem, ModifierSet as M};
use perry_platform::url_opener::Desktop;

fn alt_super(key: u16) -> Gesture {
    Gesture::Chord(M::of(&[M::OPTION, M::COMMAND]), key)
}

#[test]
fn test_kde_wakes_on_alt_super_space_and_dictates_on_alt_super_d() {
    for system in [KeyboardSystem::X11, KeyboardSystem::Wayland] {
        let kde = system.defaults_on(Desktop::Kde);
        assert_eq!(kde.wake, alt_super(49));
        assert_eq!(kde.dictate, alt_super(2));
        assert_eq!(kde.talk, system.defaults().talk);
        assert_eq!(kde.type_gesture, system.defaults().type_gesture);
    }
}

#[test]
fn test_other_desktops_and_systems_keep_alt_super_p() {
    for desktop in [Desktop::Gnome, Desktop::Other] {
        for system in [KeyboardSystem::X11, KeyboardSystem::Wayland] {
            assert_eq!(system.defaults_on(desktop), system.defaults());
            assert_eq!(system.defaults_on(desktop).wake, alt_super(35));
        }
    }
    for system in [KeyboardSystem::Mac, KeyboardSystem::Windows] {
        assert_eq!(system.defaults_on(Desktop::Kde), system.defaults());
    }
}
