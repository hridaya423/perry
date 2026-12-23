use perry_engine::preferences::TYPE_GESTURE;
use perry_engine::shortcuts::gesture::{Gesture, ModifierSet};
use perry_platform::defaults::Defaults;
use perry_platform::defaults::MemoryDefaults;
use serde_json::Value;

#[test]
fn test_gesture_preferences_keep_raw_values_and_fall_back_on_unknown_ones() {
    let defaults = MemoryDefaults::default();
    let key = TYPE_GESTURE.key;

    TYPE_GESTURE.set(&defaults, Gesture::DoubleTap(ModifierSet::OPTION));
    assert_eq!(defaults.object(key), Some(Value::from("doubleTap:option")));
    assert_eq!(TYPE_GESTURE.get(&defaults), Gesture::DoubleTap(ModifierSet::OPTION));

    defaults.set_object(key, Value::from("gone"));
    assert_eq!(TYPE_GESTURE.get(&defaults), Gesture::DoubleTap(ModifierSet::CONTROL));
}

#[test]
fn test_the_work_folder_is_the_chosen_one_else_perry_demo_in_home() {
    use perry_engine::preferences::{WORKSPACE_ROOT, workspace_scope_root};
    let defaults = MemoryDefaults::default();
    let home = std::path::Path::new("home");

    assert_eq!(workspace_scope_root(&defaults, home), home.join("PerryDemo"));
    WORKSPACE_ROOT.set(&defaults, Some("chosen".into()));
    assert_eq!(workspace_scope_root(&defaults, home), std::path::PathBuf::from("chosen"));
    WORKSPACE_ROOT.set(&defaults, Some(String::new()));
    assert_eq!(workspace_scope_root(&defaults, home), home.join("PerryDemo"));
}
