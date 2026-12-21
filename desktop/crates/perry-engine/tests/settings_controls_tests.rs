use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use perry_core::date::Date;
use perry_engine::preferences::{NOTCH_STATUS_ENABLED, SPEECH_RATE};
use perry_engine::settings::SettingsActions;
use perry_guide::memory_store::{Category, MemoryConfiguration, MemoryRecord, MemoryStore};
use perry_platform::defaults::MemoryDefaults;
use perry_voice::mic::meter::MicrophoneLevelMeter;

struct Harness {
    _directory: tempfile::TempDir,
    actions: SettingsActions,
    eyes: Rc<RefCell<Vec<bool>>>,
}

fn harness() -> Harness {
    let directory = tempfile::tempdir().unwrap();
    let eyes = Rc::new(RefCell::new(Vec::new()));
    let seen = eyes.clone();
    let actions = SettingsActions {
        defaults: Arc::new(MemoryDefaults::default()),
        memory: Arc::new(MemoryStore::new(Some(directory.path()), MemoryConfiguration::default())),
        storage_directory: Some(directory.path().to_owned()),
        erasure_in_progress: Box::new(|| false),
        notch_eyes_changed: Box::new(move |enabled| seen.borrow_mut().push(enabled)),
    };
    Harness { _directory: directory, actions, eyes }
}

fn record(category: Category, summary: &str, created: f64) -> MemoryRecord {
    let mut record = MemoryRecord::new(category, summary);
    record.created_at = Date::from_unix(created);
    record
}

#[test]
fn test_forgetting_one_note_leaves_the_others_newest_first() {
    let harness = harness();
    let actions = &harness.actions;
    actions.set_memory_enabled(true);
    let older = record(Category::Preference, "sorts by name", 1.0);
    let newer = record(Category::AppWorkflow, "exports as PDF", 2.0);
    let gone = record(Category::PastSession, "planned the trip", 3.0);
    for record in [&older, &newer, &gone] {
        actions.memory.remember(record.clone());
    }
    assert!(actions.forget_memory(gone.id));
    let remaining: Vec<_> = actions.memories().iter().map(|record| record.id).collect();
    assert_eq!(remaining, [newer.id, older.id]);
}

#[test]
fn test_erasing_what_perry_knows_removes_notes_and_profile_only() {
    let harness = harness();
    let actions = &harness.actions;
    actions.set_memory_enabled(true);
    actions.memory.remember(MemoryRecord::new(Category::Preference, "sorts by name"));
    let memory = actions.storage_directory.as_ref().unwrap().join("memory");
    std::fs::create_dir_all(&memory).unwrap();
    std::fs::write(memory.join("PROFILE.md"), "Name: Sam").unwrap();
    std::fs::write(memory.join("CONTEXT.md"), "Project: trip").unwrap();
    SPEECH_RATE.set(actions.defaults.as_ref(), 1.3);

    let erased = actions.erase_memory();

    assert!(erased);
    assert!(actions.memories().is_empty());
    assert!(!memory.join("PROFILE.md").exists());
    assert!(!memory.join("CONTEXT.md").exists());
    assert_eq!(SPEECH_RATE.get(actions.defaults.as_ref()), 1.3);
}

#[test]
fn test_the_notch_eyes_switch_saves_the_choice() {
    let harness = harness();
    let actions = &harness.actions;
    actions.set_notch_eyes(false);
    assert!(!NOTCH_STATUS_ENABLED.get(actions.defaults.as_ref()));
    actions.set_notch_eyes(true);
    assert!(NOTCH_STATUS_ENABLED.get(actions.defaults.as_ref()));
    assert_eq!(*harness.eyes.borrow(), [false, true]);
}

#[test]
fn test_the_meter_maps_quiet_and_loud_to_the_ends() {
    assert_eq!(MicrophoneLevelMeter::normalized(0.0), 0.0);
    assert!((MicrophoneLevelMeter::normalized(1.0) - 1.0).abs() < 0.0001);
    assert!((MicrophoneLevelMeter::normalized(0.01) - 0.4).abs() < 0.0001);
}

#[test]
fn memory_changes_wait_for_an_erasure_to_finish() {
    let mut harness = harness();
    harness.actions.set_memory_enabled(true);
    let kept = record(Category::Preference, "sorts by name", 1.0);
    harness.actions.memory.remember(kept.clone());
    harness.actions.erasure_in_progress = Box::new(|| true);
    let actions = &harness.actions;
    assert!(!actions.forget_memory(kept.id));
    assert!(!actions.erase_memory());
    actions.set_memory_enabled(false);
    actions.set_memory_category_enabled(Category::Preference, false);
    assert_eq!(actions.memories().len(), 1);
    assert!(actions.memory.current_configuration().enabled);
    assert!(actions.memory.current_configuration().allows(Category::Preference));
}
