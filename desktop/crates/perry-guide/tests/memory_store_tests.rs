use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use perry_core::{Date, PersistenceError};
use perry_guide::codable::{Keyed, compact, parse};
use perry_guide::memory_store::{Category, MemoryConfiguration, MemoryRecord, MemoryStore};
use serde_json::{Value, json};
use uuid::Uuid;

fn directory() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("perry-memory-tests-").tempdir().unwrap()
}

fn enabled_store(directory: &Path) -> MemoryStore {
    MemoryStore::new(Some(directory), MemoryConfiguration::enabled())
}

fn reloaded(directory: &Path) -> MemoryStore {
    MemoryStore::new(Some(directory), MemoryConfiguration::default())
}

fn envelope(path: &Path) -> (i64, Vec<MemoryRecord>) {
    let value = parse(&std::fs::read(path).unwrap()).unwrap();
    let keyed = Keyed::new(&value).unwrap();
    let _: MemoryConfiguration = keyed.decode("configuration").unwrap();
    (keyed.decode("version").unwrap(), keyed.decode("records").unwrap())
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn summaries(records: &[MemoryRecord]) -> Vec<&str> {
    records.iter().map(|record| record.summary.as_str()).collect()
}

#[test]
fn test_off_by_default_requires_explicit_opt_in() {
    let directory = directory();
    let store = reloaded(directory.path());
    assert!(!store.current_configuration().enabled);

    let accepted = store.remember(MemoryRecord::new(Category::Preference, "sorts by name"));
    let records = store.snapshot();

    assert!(!accepted);
    assert!(records.is_empty());
}

#[test]
fn test_opt_in_persists_across_instances() {
    let directory = directory();
    let store = enabled_store(directory.path());

    store.remember(MemoryRecord::new(Category::Preference, "sorts by name").with_app("com.apple.finder"));
    let recalled = reloaded(directory.path()).recall(Some(Category::Preference), Some("com.apple.finder"));
    assert_eq!(summaries(&recalled), ["sorts by name"]);
}

#[test]
fn test_forgetting_one_record_keeps_the_rest_across_instances() {
    let directory = directory();
    let store = enabled_store(directory.path());
    let keep = MemoryRecord::new(Category::Preference, "sorts by name");
    let drop = MemoryRecord::new(Category::AppWorkflow, "exports as PDF");
    store.remember(keep.clone());
    store.remember(drop.clone());
    assert!(store.forget(drop.id));
    let records = reloaded(directory.path()).snapshot();
    let ids: Vec<Uuid> = records.iter().map(|record| record.id).collect();
    assert_eq!(ids, [keep.id]);
}

#[test]
fn test_persists_versioned_envelope() {
    let directory = directory();
    let record = MemoryRecord::new(Category::Preference, "sorts by name")
        .with_id(Uuid::parse_str("B8E9DD5C-4F72-4EA5-B2A4-EA2B2B50F9BF").unwrap())
        .with_created_at(Date::from_unix(1_700_000_000.0));
    let store = enabled_store(directory.path());
    assert!(store.remember(record.clone()));

    let (version, records) = envelope(&directory.path().join("memory.json"));
    assert_eq!(version, 1);
    assert_eq!(records, [record]);
}

fn encoded(value: Value) -> Vec<u8> {
    compact(&value)
}

#[test]
fn test_unsupported_version_is_quarantined_and_reported() {
    let directory = directory();
    let file = directory.path().join("memory.json");
    let unsupported = encoded(json!({
        "version": 2,
        "configuration": MemoryConfiguration::enabled().to_json(),
        "records": [],
    }));
    std::fs::write(&file, &unsupported).unwrap();

    let store = enabled_store(directory.path());
    assert!(store.snapshot().is_empty());

    let issue = store.last_persistence_error();
    let Some(PersistenceError::RecoveredCorruptFile { path, quarantine_path, reason }) = issue else {
        panic!("expected unsupported memory version recovery, got {issue:?}");
    };
    assert_eq!(path, path_string(&file));
    assert!(reason.contains("unsupported memory persistence version 2"));
    assert!(!file.exists());
    assert_eq!(std::fs::read(&quarantine_path).unwrap(), unsupported);

    assert!(store.remember(MemoryRecord::new(Category::Preference, "after recovery")));
    assert_eq!(envelope(&file).0, 1);
}

#[test]
fn test_legacy_raw_file_loads_and_migrates_on_next_write() {
    let directory = directory();
    let file = directory.path().join("memory.json");
    let legacy = MemoryRecord::new(Category::PastSession, "renamed the notes")
        .with_id(Uuid::parse_str("10D7F3B8-43C6-46A8-AD8A-11B4D1C57D4C").unwrap())
        .with_created_at(Date::from_unix(1_700_000_001.0));
    std::fs::write(
        &file,
        encoded(json!({
            "configuration": MemoryConfiguration::enabled().to_json(),
            "records": [legacy.to_json()],
        })),
    )
    .unwrap();

    let store = enabled_store(directory.path());
    assert_eq!(store.snapshot(), std::slice::from_ref(&legacy));

    assert!(store.remember(MemoryRecord::new(Category::Preference, "prefers concise replies")));
    let (version, records) = envelope(&file);
    assert_eq!(version, 1);
    assert_eq!(summaries(&records), [legacy.summary.as_str(), "prefers concise replies"]);
}

#[test]
fn test_corrupt_file_is_quarantined_and_reported() {
    let directory = directory();
    let file = directory.path().join("memory.json");
    let corrupt = b"{ not valid json".to_vec();
    std::fs::write(&file, &corrupt).unwrap();

    let store = enabled_store(directory.path());
    assert!(store.snapshot().is_empty());
    let issue = store.last_persistence_error();
    let Some(PersistenceError::RecoveredCorruptFile { path, quarantine_path, .. }) = issue else {
        panic!("expected corrupt memory recovery, got {issue:?}");
    };
    assert_eq!(path, path_string(&file));
    assert!(!file.exists());
    assert_eq!(std::fs::read(&quarantine_path).unwrap(), corrupt);

    assert!(store.remember(MemoryRecord::new(Category::Preference, "recovered memory")));
    assert_eq!(summaries(&reloaded(directory.path()).snapshot()), ["recovered memory"]);
}

#[test]
fn test_corrupt_primary_restores_the_last_valid_memory_backup() {
    let directory = directory();
    let first =
        MemoryRecord::new(Category::Preference, "first memory").with_created_at(Date::from_unix(1_700_000_000.0));
    let second =
        MemoryRecord::new(Category::PastSession, "second memory").with_created_at(Date::from_unix(1_700_000_001.0));
    let store = enabled_store(directory.path());
    assert!(store.remember(first.clone()));
    assert!(store.remember(second));
    let file = directory.path().join("memory.json");
    let backup: PathBuf = directory.path().join("memory.json.backup");
    let backup_data = std::fs::read(&backup).unwrap();
    let corrupt = b"truncated-memory".to_vec();
    std::fs::write(&file, &corrupt).unwrap();

    let recovered = reloaded(directory.path());

    assert_eq!(recovered.snapshot(), [first]);
    assert_eq!(std::fs::read(&file).unwrap(), backup_data);
    let Some(PersistenceError::RecoveredCorruptFile { quarantine_path, .. }) = recovered.last_persistence_error()
    else {
        panic!("expected primary corruption to remain visible");
    };
    assert_eq!(std::fs::read(&quarantine_path).unwrap(), corrupt);
}

#[test]
fn test_write_failure_is_reported_and_does_not_commit_record() {
    let directory = directory();
    let blocked = directory.path().join("blocked");
    std::fs::write(&blocked, "not a directory").unwrap();

    let store = enabled_store(&blocked);
    assert!(!store.remember(MemoryRecord::new(Category::Preference, "not persisted")));
    assert!(store.snapshot().is_empty());
    let issue = store.last_persistence_error();
    let Some(PersistenceError::CreateDirectoryFailed { path, .. }) = issue else {
        panic!("expected memory write failure, got {issue:?}");
    };
    assert_eq!(path, path_string(&blocked));
}

#[test]
fn test_first_write_creates_storage_directory_before_persisting() {
    let root = directory();
    let fresh = root.path().join(format!("perry-memory-fresh-{}", Uuid::new_v4()));

    let store = enabled_store(&fresh);
    store.remember(MemoryRecord::new(Category::Preference, "prefers concise replies"));

    let recalled = reloaded(&fresh).recall(Some(Category::Preference), None);
    assert_eq!(summaries(&recalled), ["prefers concise replies"]);
}

#[test]
fn test_category_toggle_blocks_write_and_recall() {
    let toggles = BTreeMap::from([(Category::AppWorkflow, false)]);
    let store = MemoryStore::new(None, MemoryConfiguration::new(true, toggles));

    assert!(!store.remember(MemoryRecord::new(Category::AppWorkflow, "export preset flow")));
    assert!(store.recall(Some(Category::AppWorkflow), None).is_empty());

    store.remember(MemoryRecord::new(Category::PastSession, "renamed files yesterday"));
    assert_eq!(store.snapshot().len(), 1);
}

#[test]
fn test_disabling_category_stops_existing_records_from_being_recalled() {
    let store = MemoryStore::new(None, MemoryConfiguration::enabled());
    store.remember(MemoryRecord::new(Category::Preference, "prefers compact windows"));

    let mut configuration = store.current_configuration();
    configuration.category_toggles.insert(Category::Preference, false);
    store.set_configuration(configuration);

    assert!(store.recall(Some(Category::Preference), None).is_empty());
    assert_eq!(store.prompt_context(None, None, 12), None);
}

#[test]
fn test_disabled_memory_recalls_nothing() {
    let store = MemoryStore::new(None, MemoryConfiguration::default());
    store.remember(MemoryRecord::new(Category::PastSession, "anything"));
    assert!(store.snapshot().is_empty());
    assert!(store.recall(None, None).is_empty());
}

#[test]
fn test_prompt_context_is_local_and_ordered() {
    let store = MemoryStore::new(None, MemoryConfiguration::enabled());
    store.remember(MemoryRecord::new(Category::Preference, "sort by name").with_app("com.apple.finder"));
    store.remember(MemoryRecord::new(Category::PastSession, "renamed the notes"));

    let context = store.prompt_context(Some("com.apple.finder"), None, 12);

    assert_eq!(
        context.as_deref(),
        Some("- [preference · com.apple.finder] sort by name\n- [pastSession] renamed the notes")
    );
}

#[test]
fn test_wipe_clears_everything_including_disk() {
    let directory = directory();
    let store = enabled_store(directory.path());
    store.remember(MemoryRecord::new(Category::Preference, "dark mode always"));
    store.wipe();

    assert!(reloaded(directory.path()).snapshot().is_empty());
    assert!(!directory.path().join("PROFILE.md").exists());
    assert!(!directory.path().join("VOLATILE.md").exists());
}

#[test]
fn test_memory_writes_inspectable_profile_and_volatile_markdown() {
    let directory = directory();
    let store = enabled_store(directory.path());
    store.remember(MemoryRecord::new(Category::Preference, "prefers compact replies"));
    store.remember(
        MemoryRecord::new(Category::AppWorkflow, "uses the Finder tags toolbar").with_app("com.apple.finder"),
    );

    let profile = std::fs::read_to_string(directory.path().join("PROFILE.md")).unwrap();
    let volatile = std::fs::read_to_string(directory.path().join("VOLATILE.md")).unwrap();
    assert!(profile.contains("prefers compact replies"));
    assert!(volatile.contains("uses the Finder tags toolbar"));
}

#[test]
fn a_memory_expires_at_its_expiry_instant() {
    let expiry = Date::from_reference(1_000.0);
    let record = MemoryRecord::new(Category::Preference, "x").with_expires_at(expiry);
    assert!(record.is_live(Date::from_reference(999.999)));
    assert!(!record.is_live(expiry));
    assert!(!record.is_live(Date::from_reference(1_000.001)));
}
