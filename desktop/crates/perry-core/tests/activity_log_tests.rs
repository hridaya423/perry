mod common;

use std::path::Path;
use std::sync::Arc;

use common::*;
use perry_core::activity_log::{ActivityEntry, ActivityLog, ActivityOutcome};
use perry_core::json;
use perry_core::{PersistenceError, TrustTier};

fn green(summary: &str) -> ActivityEntry {
    ActivityEntry::new(summary, None, TrustTier::Green, ActivityOutcome::Allowed, true)
}

fn summaries(entries: &[ActivityEntry]) -> Vec<String> {
    entries.iter().map(|entry| entry.action_summary.clone()).collect()
}

#[test]
fn test_record_persists_across_instances() {
    let temp_directory = tempfile::tempdir().unwrap();
    let mut log = ActivityLog::new(Some(temp_directory.path()));
    log.record(ActivityEntry::new(
        "renamed 3 files in Finder",
        Some("com.apple.finder"),
        TrustTier::Yellow,
        ActivityOutcome::Allowed,
        true,
    ));
    let persisted = json_object(&temp_directory.path().join("activity-log.json"));
    assert_eq!(persisted["version"].as_i64(), Some(1));
    assert_eq!(persisted["entries"].as_array().map(Vec::len), Some(1));

    let reloaded = ActivityLog::new(Some(temp_directory.path()));
    let snapshot = reloaded.snapshot();
    assert_eq!(snapshot.len(), 1);
    assert_eq!(snapshot.first().map(|entry| entry.action_summary.as_str()), Some("renamed 3 files in Finder"));
    assert_eq!(snapshot.first().map(|entry| entry.tier), Some(TrustTier::Yellow));
}

#[test]
fn test_corrupt_file_is_quarantined_and_reported() {
    let temp_directory = tempfile::tempdir().unwrap();
    let file_path = temp_directory.path().join("activity-log.json");
    let corrupt_data = b"{ not valid json".to_vec();
    write(&file_path, &corrupt_data);

    let mut log = ActivityLog::new(Some(temp_directory.path()));
    assert!(log.snapshot().is_empty());
    let Some(PersistenceError::RecoveredCorruptFile { path, quarantine_path, .. }) =
        log.last_persistence_error().cloned()
    else {
        panic!("expected corrupt activity log recovery, got {:?}", log.last_persistence_error());
    };
    assert_eq!(path, file_path.to_string_lossy());
    assert!(!exists(&file_path));
    assert_eq!(read(Path::new(&quarantine_path)), corrupt_data);

    let recorded = log.record(green("recovered record"));
    assert!(recorded);
    let reloaded = ActivityLog::new(Some(temp_directory.path()));
    assert_eq!(summaries(&reloaded.snapshot()), vec!["recovered record"]);
}

#[test]
fn test_unsupported_version_is_quarantined_and_can_be_replaced() {
    let temp_directory = tempfile::tempdir().unwrap();
    let file_path = temp_directory.path().join("activity-log.json");
    let unsupported_data = br#"{"version":99,"entries":[]}"#.to_vec();
    write(&file_path, &unsupported_data);

    let mut log = ActivityLog::new(Some(temp_directory.path()));
    assert!(log.snapshot().is_empty());
    let Some(PersistenceError::RecoveredCorruptFile { path, quarantine_path, reason }) =
        log.last_persistence_error().cloned()
    else {
        panic!("expected unsupported activity log recovery, got {:?}", log.last_persistence_error());
    };
    assert_eq!(path, file_path.to_string_lossy());
    assert!(reason.contains("unsupported activity log persistence version 99"));
    assert!(!exists(&file_path));
    assert_eq!(read(Path::new(&quarantine_path)), unsupported_data);

    let recorded = log.record(green("replaced unsupported state"));
    assert!(recorded);
    let replacement = json_object(&file_path);
    assert_eq!(replacement["version"].as_i64(), Some(1));

    let reloaded = ActivityLog::new(Some(temp_directory.path()));
    assert_eq!(summaries(&reloaded.snapshot()), vec!["replaced unsupported state"]);
}

#[test]
fn test_legacy_array_loads_and_migrates_on_next_write() {
    let temp_directory = tempfile::tempdir().unwrap();
    let file_path = temp_directory.path().join("activity-log.json");
    let legacy_entry = green("legacy entry");
    write(&file_path, &json::encode(&vec![legacy_entry.clone()], json::Format::COMPACT).unwrap());

    let mut log = ActivityLog::new(Some(temp_directory.path()));
    let loaded = log.snapshot();
    assert_eq!(summaries(&loaded), vec![legacy_entry.action_summary.clone()]);
    assert_eq!(loaded.iter().map(|entry| entry.tier).collect::<Vec<_>>(), vec![legacy_entry.tier]);
    let recorded = log.record(green("new entry"));
    assert!(recorded);

    let object = json_object(&file_path);
    assert_eq!(object["version"].as_i64(), Some(1));
    assert_eq!(object["entries"].as_array().map(Vec::len), Some(2));
}

#[test]
fn test_interrupted_envelope_is_quarantined_without_overwriting_recovery() {
    let temp_directory = tempfile::tempdir().unwrap();
    let mut log = ActivityLog::new(Some(temp_directory.path()));
    let recorded_original = log.record(green("original activity"));
    assert!(recorded_original);

    let file_path = temp_directory.path().join("activity-log.json");
    let interrupted_data = prefix_half(&read(&file_path));
    write(&file_path, &interrupted_data);

    let mut reloaded = ActivityLog::new(Some(temp_directory.path()));
    assert!(reloaded.snapshot().is_empty());
    let Some(PersistenceError::RecoveredCorruptFile { path, quarantine_path, .. }) =
        reloaded.last_persistence_error().cloned()
    else {
        panic!("expected interrupted activity recovery, got {:?}", reloaded.last_persistence_error());
    };
    assert_eq!(path, file_path.to_string_lossy());
    assert!(!exists(&file_path));
    assert_eq!(read(Path::new(&quarantine_path)), interrupted_data);

    let recorded_recovery = reloaded.record(green("recovered activity"));
    assert!(recorded_recovery);
    assert_eq!(read(Path::new(&quarantine_path)), interrupted_data);
}

#[test]
fn test_corrupt_primary_restores_the_last_valid_activity_backup() {
    let temp_directory = tempfile::tempdir().unwrap();
    let first = green("first activity");
    let second = green("second activity");
    let mut log = ActivityLog::new(Some(temp_directory.path()));
    let recorded_first = log.record(first.clone());
    let recorded_second = log.record(second);
    assert!(recorded_first);
    assert!(recorded_second);
    let file_path = temp_directory.path().join("activity-log.json");
    let backup_data = read(&temp_directory.path().join("activity-log.json.backup"));
    let corrupt_data = b"truncated-activity".to_vec();
    write(&file_path, &corrupt_data);

    let recovered = ActivityLog::new(Some(temp_directory.path()));

    assert_eq!(summaries(&recovered.snapshot()), vec![first.action_summary]);
    assert_eq!(read(&file_path), backup_data);
    let Some(PersistenceError::RecoveredCorruptFile { quarantine_path, .. }) = recovered.last_persistence_error()
    else {
        panic!("expected primary corruption to remain visible");
    };
    assert_eq!(read(Path::new(quarantine_path)), corrupt_data);
}

#[test]
fn test_corrupt_primary_restores_legacy_activity_backup() {
    let temp_directory = tempfile::tempdir().unwrap();
    let entry = green("legacy backup");
    let legacy_data = json::encode(&vec![entry], json::Format::COMPACT).unwrap();
    let file_path = temp_directory.path().join("activity-log.json");
    write(&file_path, b"corrupt primary");
    write(&temp_directory.path().join("activity-log.json.backup"), &legacy_data);

    let recovered = ActivityLog::new(Some(temp_directory.path()));

    assert_eq!(summaries(&recovered.snapshot()), vec!["legacy backup"]);
    assert_eq!(read(&file_path), legacy_data);
}

#[test]
fn test_failed_quarantine_blocks_overwrite_of_corrupt_file() {
    let temp_directory = tempfile::tempdir().unwrap();
    let file_path = temp_directory.path().join("activity-log.json");
    let corrupt_data = b"not valid activity log".to_vec();
    write(&file_path, &corrupt_data);

    let mut log = ActivityLog::with_file_system(Some(temp_directory.path()), Arc::new(RejectingMoveFileSystem));
    assert!(log.snapshot().is_empty());
    let Some(PersistenceError::QuarantineFailed { path, .. }) = log.last_persistence_error().cloned() else {
        panic!("expected activity log quarantine failure");
    };
    assert_eq!(path, file_path.to_string_lossy());

    let recorded = log.record(green("must not overwrite"));
    assert!(!recorded);
    assert!(log.snapshot().is_empty());
    assert_eq!(read(&file_path), corrupt_data);
}

#[test]
fn test_write_failure_is_reported_and_does_not_commit_record() {
    let temp_directory = tempfile::tempdir().unwrap();
    let blocked_directory = temp_directory.path().join("blocked");
    write(&blocked_directory, b"not a directory");

    let mut log = ActivityLog::new(Some(&blocked_directory));
    let recorded = log.record(green("not persisted"));
    assert!(!recorded);
    assert!(log.snapshot().is_empty());
    let Some(PersistenceError::CreateDirectoryFailed { path, .. }) = log.last_persistence_error().cloned() else {
        panic!("expected activity log write failure, got {:?}", log.last_persistence_error());
    };
    assert_eq!(path, blocked_directory.to_string_lossy());
}

#[test]
fn test_first_record_creates_storage_directory_before_persisting() {
    let temp_directory = tempfile::tempdir().unwrap();
    let directory = temp_directory.path().join(format!("perry-activity-fresh-{}", uuid::Uuid::new_v4()));

    let mut log = ActivityLog::new(Some(&directory));
    log.record(green("first record"));

    let reloaded = ActivityLog::new(Some(&directory));
    assert_eq!(summaries(&reloaded.snapshot()), vec!["first record"]);
}

#[test]
fn test_export_produces_readable_json() {
    let temp_directory = tempfile::tempdir().unwrap();
    let mut log = ActivityLog::new(Some(temp_directory.path()));
    log.record(ActivityEntry::new(
        "moved files to Trash",
        Some("com.apple.finder"),
        TrustTier::Orange,
        ActivityOutcome::Confirmed,
        false,
    ));
    let data = log.export_data().unwrap();
    let json: Vec<serde_json::Map<String, serde_json::Value>> = serde_json::from_slice(&data).unwrap();
    assert_eq!(json.len(), 1);
    assert_eq!(json[0]["actionSummary"].as_str(), Some("moved files to Trash"));
    assert_eq!(json[0]["outcome"].as_str(), Some("confirmed"));
}

#[test]
fn test_wipe_clears_entries_and_file() {
    let temp_directory = tempfile::tempdir().unwrap();
    let mut log = ActivityLog::new(Some(temp_directory.path()));
    log.record(ActivityEntry::new(
        "typed text",
        Some("com.apple.TextEdit"),
        TrustTier::Yellow,
        ActivityOutcome::Allowed,
        true,
    ));
    log.wipe();
    assert!(log.snapshot().is_empty());

    let reloaded = ActivityLog::new(Some(temp_directory.path()));
    assert!(reloaded.snapshot().is_empty());
}
