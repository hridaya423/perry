mod common;

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use common::*;
use perry_core::Date;
use perry_core::PersistenceError;
use perry_core::transcript_store::{TranscriptEntry, TranscriptExportFormat, TranscriptOutcome, TranscriptStore};

fn at(seconds: f64) -> Date {
    Date::from_unix(seconds)
}

fn simple(request: &str, summary: &str, started: f64, finished: f64) -> TranscriptEntry {
    transcript(request, summary, TranscriptOutcome::Completed, at(started), at(finished), &[], None)
}

fn markdown_files(directory: &Path) -> Vec<String> {
    std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".md"))
        .collect()
}

fn ids(entries: &[&TranscriptEntry]) -> HashSet<uuid::Uuid> {
    entries.iter().map(|entry| entry.id).collect()
}

#[test]
fn test_append_survives_reload_and_search() {
    let directory = tempfile::tempdir().unwrap();
    let started = at(1_724_700_000.0);
    let mut entry = transcript(
        "rename a file",
        "Renamed one file and verified it.",
        TranscriptOutcome::Completed,
        started,
        started.adding(8.0),
        &["rename notes.txt"],
        Some(true),
    );
    entry.session_id = uuid::Uuid::parse_str("AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE").unwrap();
    entry.app_bundle_id = Some("com.apple.finder".into());

    let mut store = TranscriptStore::new(Some(directory.path()));
    store.append(entry.clone());

    let reloaded = TranscriptStore::new(Some(directory.path()));
    let matches = reloaded.search("finder");

    assert_eq!(matches, vec![entry]);
    let transcripts = directory.path().join("Transcripts");
    let files = markdown_files(&transcripts);
    assert_eq!(files.len(), 1);
    let markdown = String::from_utf8(read(&transcripts.join(&files[0]))).unwrap();
    assert!(markdown.contains("rename a file"));
    assert!(markdown.contains("verified"));
}

#[test]
fn test_append_writes_versioned_index_envelope() {
    let directory = tempfile::tempdir().unwrap();
    let entry = simple("persist the envelope", "Persisted.", 1_724_700_000.0, 1_724_700_001.0);
    let mut store = TranscriptStore::new(Some(directory.path()));
    let appended = store.append(entry);
    assert!(appended);

    let object = json_object(&directory.path().join("Transcripts").join("index.json"));
    assert_eq!(object["version"].as_i64(), Some(1));
    assert_eq!(object["entries"].as_array().map(Vec::len), Some(1));
}

#[test]
fn test_corrupt_index_is_quarantined_and_reported() {
    let directory = tempfile::tempdir().unwrap();
    let transcripts_directory = directory.path().join("Transcripts");
    std::fs::create_dir_all(&transcripts_directory).unwrap();
    let index_path = transcripts_directory.join("index.json");
    let corrupt_data = b"{ not valid json".to_vec();
    write(&index_path, &corrupt_data);

    let mut store = TranscriptStore::new(Some(directory.path()));
    assert!(store.snapshot().is_empty());
    let Some(PersistenceError::RecoveredCorruptFile { path, quarantine_path, .. }) =
        store.last_persistence_error().cloned()
    else {
        panic!("expected corrupt transcript index recovery, got {:?}", store.last_persistence_error());
    };
    assert_eq!(path, index_path.to_string_lossy());
    assert!(!exists(&index_path));
    assert_eq!(read(Path::new(&quarantine_path)), corrupt_data);

    let entry = simple("recovered transcript", "Recovered.", 1_724_700_000.0, 1_724_700_001.0);
    let appended = store.append(entry.clone());
    assert!(appended);
    let reloaded = TranscriptStore::new(Some(directory.path()));
    assert_eq!(reloaded.snapshot(), vec![entry]);
}

#[test]
fn test_unsupported_index_version_is_quarantined_and_can_be_replaced() {
    let directory = tempfile::tempdir().unwrap();
    let transcripts_directory = directory.path().join("Transcripts");
    std::fs::create_dir_all(&transcripts_directory).unwrap();
    let index_path = transcripts_directory.join("index.json");
    let unsupported_data = br#"{"version":99,"entries":[]}"#.to_vec();
    write(&index_path, &unsupported_data);

    let mut store = TranscriptStore::new(Some(directory.path()));
    assert!(store.snapshot().is_empty());

    let Some(PersistenceError::RecoveredCorruptFile { path, quarantine_path, reason }) =
        store.last_persistence_error().cloned()
    else {
        panic!("expected unsupported transcript version recovery, got {:?}", store.last_persistence_error());
    };
    assert_eq!(path, index_path.to_string_lossy());
    assert!(reason.contains("unsupported transcript persistence version 99"));
    assert!(!exists(&index_path));
    assert_eq!(read(Path::new(&quarantine_path)), unsupported_data);

    let entry = simple("replace unsupported data", "Replaced.", 1_724_700_000.0, 1_724_700_001.0);
    let appended = store.append(entry.clone());
    assert!(appended);
    assert_eq!(store.snapshot(), vec![entry]);
    assert_eq!(read(Path::new(&quarantine_path)), unsupported_data);
}

#[test]
fn test_interrupted_index_is_quarantined_without_overwriting_recovery() {
    let directory = tempfile::tempdir().unwrap();
    let original_entry = simple("original transcript", "Original.", 1_724_700_000.0, 1_724_700_001.0);
    let mut store = TranscriptStore::new(Some(directory.path()));
    let appended = store.append(original_entry);
    assert!(appended);

    let index_path = directory.path().join("Transcripts").join("index.json");
    let interrupted_data = prefix_half(&read(&index_path));
    write(&index_path, &interrupted_data);

    let mut reloaded = TranscriptStore::new(Some(directory.path()));
    assert!(reloaded.snapshot().is_empty());
    let Some(PersistenceError::RecoveredCorruptFile { path, quarantine_path, .. }) =
        reloaded.last_persistence_error().cloned()
    else {
        panic!("expected interrupted transcript recovery, got {:?}", reloaded.last_persistence_error());
    };
    assert_eq!(path, index_path.to_string_lossy());
    assert!(!exists(&index_path));
    assert_eq!(read(Path::new(&quarantine_path)), interrupted_data);

    let recovered_entry = simple("recovered transcript", "Recovered.", 1_724_700_002.0, 1_724_700_003.0);
    let recovered = reloaded.append(recovered_entry.clone());
    assert!(recovered);
    assert_eq!(reloaded.snapshot(), vec![recovered_entry]);
    assert_eq!(read(Path::new(&quarantine_path)), interrupted_data);
}

#[test]
fn test_corrupt_primary_restores_the_last_valid_transcript_backup() {
    let directory = tempfile::tempdir().unwrap();
    let first = simple("first transcript", "First.", 1_724_700_000.0, 1_724_700_001.0);
    let second = simple("second transcript", "Second.", 1_724_700_002.0, 1_724_700_003.0);
    let mut store = TranscriptStore::new(Some(directory.path()));
    let appended_first = store.append(first.clone());
    let appended_second = store.append(second);
    assert!(appended_first);
    assert!(appended_second);
    let index_path = directory.path().join("Transcripts").join("index.json");
    let backup_path = directory.path().join("Transcripts").join("index.json.backup");
    let backup_data = read(&backup_path);
    let corrupt_data = b"truncated-transcript".to_vec();
    write(&index_path, &corrupt_data);

    let recovered = TranscriptStore::new(Some(directory.path()));

    assert_eq!(recovered.snapshot(), vec![first]);
    assert_eq!(read(&index_path), backup_data);
    let Some(PersistenceError::RecoveredCorruptFile { quarantine_path, .. }) = recovered.last_persistence_error()
    else {
        panic!("expected primary corruption to remain visible");
    };
    assert_eq!(read(Path::new(quarantine_path)), corrupt_data);
}

#[test]
fn test_failed_quarantine_blocks_overwrite_of_corrupt_index() {
    let directory = tempfile::tempdir().unwrap();
    let transcripts_directory = directory.path().join("Transcripts");
    std::fs::create_dir_all(&transcripts_directory).unwrap();
    let index_path = transcripts_directory.join("index.json");
    let corrupt_data = b"{ not valid json".to_vec();
    write(&index_path, &corrupt_data);

    let mut store =
        TranscriptStore::with_file_system(Some(directory.path()), Arc::new(RejectingMoveFileSystem), chrono::Local);
    assert!(store.snapshot().is_empty());
    let Some(PersistenceError::QuarantineFailed { path, .. }) = store.last_persistence_error().cloned() else {
        panic!("expected quarantine failure");
    };
    assert_eq!(path, index_path.to_string_lossy());

    let entry = simple("must not overwrite", "Blocked.", 1_724_700_000.0, 1_724_700_001.0);
    let appended = store.append(entry);
    assert!(!appended);
    assert!(store.snapshot().is_empty());
    assert_eq!(read(&index_path), corrupt_data);
}

#[test]
fn test_write_failure_is_reported_and_does_not_commit_entry() {
    let directory = tempfile::tempdir().unwrap();
    let transcripts_path = directory.path().join("Transcripts");
    write(&transcripts_path, b"not a directory");

    let mut store = TranscriptStore::new(Some(directory.path()));
    let entry = simple("not persisted", "Not persisted.", 1_724_700_000.0, 1_724_700_001.0);

    let appended = store.append(entry);
    assert!(!appended);
    assert!(store.snapshot().is_empty());
    let Some(PersistenceError::CreateDirectoryFailed { path, .. }) = store.last_persistence_error().cloned() else {
        panic!("expected transcript write failure, got {:?}", store.last_persistence_error());
    };
    assert_eq!(path, transcripts_path.to_string_lossy());
}

#[test]
fn test_delete_removes_entry_from_index_and_day_file() {
    let directory = tempfile::tempdir().unwrap();
    let day = at(1_724_700_000.0);
    let doomed = transcript(
        "delete this transcript",
        "Doomed.",
        TranscriptOutcome::Failed,
        day,
        day.adding(1.0),
        &["secret step"],
        None,
    );
    let survivor = transcript(
        "keep this transcript",
        "Survives.",
        TranscriptOutcome::Completed,
        day,
        day.adding(2.0),
        &[],
        Some(true),
    );
    let mut store = TranscriptStore::new(Some(directory.path()));
    store.append(doomed.clone());
    store.append(survivor.clone());

    let deleted = store.delete(&ids(&[&doomed]));
    assert!(deleted);
    assert_eq!(store.snapshot(), vec![survivor.clone()]);

    let transcripts_directory = directory.path().join("Transcripts");
    let files = markdown_files(&transcripts_directory);
    assert_eq!(files.len(), 1);
    let markdown = String::from_utf8(read(&transcripts_directory.join(&files[0]))).unwrap();
    assert!(!markdown.contains("delete this transcript"));
    assert!(!markdown.contains("secret step"));
    assert!(!markdown.contains(&perry_core::uuid_string(doomed.id)));
    assert!(markdown.contains("keep this transcript"));

    let reloaded = TranscriptStore::new(Some(directory.path()));
    assert_eq!(reloaded.snapshot(), vec![survivor]);
}

#[test]
fn test_delete_removes_day_file_when_no_entries_remain() {
    let directory = tempfile::tempdir().unwrap();
    let entry = simple("only transcript", "Alone.", 1_724_700_000.0, 1_724_700_001.0);
    let mut store = TranscriptStore::new(Some(directory.path()));
    store.append(entry.clone());

    let deleted = store.delete(&ids(&[&entry]));
    assert!(deleted);
    assert!(store.snapshot().is_empty());

    assert!(markdown_files(&directory.path().join("Transcripts")).is_empty());
}

#[test]
fn test_delete_keeps_entries_and_day_files_from_other_days() {
    let directory = tempfile::tempdir().unwrap();
    let first_day = at(1_724_700_000.0);
    let second_day = at(1_724_800_000.0);
    let doomed = transcript(
        "first day transcript",
        "Day one.",
        TranscriptOutcome::Stopped,
        first_day,
        first_day.adding(1.0),
        &[],
        None,
    );
    let survivor = transcript(
        "second day transcript",
        "Day two.",
        TranscriptOutcome::Completed,
        second_day,
        second_day.adding(1.0),
        &[],
        None,
    );
    let mut store = TranscriptStore::new(Some(directory.path()));
    store.append(doomed.clone());
    store.append(survivor.clone());

    let deleted = store.delete(&ids(&[&doomed]));
    assert!(deleted);
    assert_eq!(store.snapshot(), vec![survivor]);

    let transcripts_directory = directory.path().join("Transcripts");
    let markdown: Vec<String> = markdown_files(&transcripts_directory)
        .iter()
        .map(|name| String::from_utf8(read(&transcripts_directory.join(name))).unwrap())
        .collect();
    assert_eq!(markdown.len(), 1);
    assert!(markdown[0].contains("second day transcript"));
}

#[test]
fn test_delete_unknown_ids_is_a_no_op() {
    let directory = tempfile::tempdir().unwrap();
    let entry = simple("still here", "Untouched.", 1_724_700_000.0, 1_724_700_001.0);
    let mut store = TranscriptStore::new(Some(directory.path()));
    store.append(entry.clone());

    let deleted = store.delete(&HashSet::from([uuid::Uuid::new_v4()]));
    assert!(deleted);
    assert_eq!(store.snapshot(), vec![entry]);
}

#[cfg(unix)]
struct ReadOnlyDirectory(std::path::PathBuf);

#[cfg(unix)]
impl ReadOnlyDirectory {
    fn new(directory: &Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o555)).unwrap();
        Self(directory.to_path_buf())
    }
}

#[cfg(unix)]
impl Drop for ReadOnlyDirectory {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[cfg(windows)]
struct ReadOnlyDirectory(Vec<std::path::PathBuf>);

#[cfg(windows)]
impl ReadOnlyDirectory {
    fn icacls(path: &Path, arguments: &[&str]) {
        let status = std::process::Command::new("icacls")
            .arg(path)
            .args(arguments)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "icacls {} {arguments:?} failed", path.display());
    }

    fn new(directory: &Path) -> Self {
        let mut denied = vec![directory.to_path_buf()];
        Self::icacls(directory, &["/deny", "*S-1-1-0:(WD,AD,DC)"]);
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            Self::icacls(&path, &["/deny", "*S-1-1-0:(D)"]);
            denied.push(path);
        }
        Self(denied)
    }
}

#[cfg(windows)]
impl Drop for ReadOnlyDirectory {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::process::Command::new("icacls")
                .arg(path)
                .args(["/remove:d", "*S-1-1-0"])
                .stdout(std::process::Stdio::null())
                .status();
        }
    }
}

#[test]
fn test_delete_failure_keeps_entries_visible_for_retry() {
    let directory = tempfile::tempdir().unwrap();
    let entry = simple("cannot delete yet", "Persisted.", 1_724_700_000.0, 1_724_700_001.0);
    let mut store = TranscriptStore::new(Some(directory.path()));
    store.append(entry.clone());

    let transcripts_directory = directory.path().join("Transcripts");
    let read_only = ReadOnlyDirectory::new(&transcripts_directory);

    let deleted = store.delete(&ids(&[&entry]));
    assert!(!deleted);
    assert_eq!(store.snapshot(), vec![entry.clone()]);
    assert!(store.last_persistence_error().is_some());

    drop(read_only);
    let retried = store.delete(&ids(&[&entry]));
    assert!(retried);
    assert!(store.snapshot().is_empty());
}

#[test]
fn test_export_produces_markdown_and_csv() {
    let directory = tempfile::tempdir().unwrap();
    let entry = simple("do the thing", "Finished.", 1_724_700_000.0, 1_724_700_001.0);
    let mut store = TranscriptStore::new(Some(directory.path()));
    store.append(entry.clone());

    let markdown = String::from_utf8(store.export(&ids(&[&entry]), TranscriptExportFormat::Markdown)).unwrap();
    let csv = String::from_utf8(store.export(&ids(&[&entry]), TranscriptExportFormat::Csv)).unwrap();

    assert!(markdown.contains("do the thing"));
    assert!(csv.contains("session_id,request"));
    assert!(csv.contains("do the thing"));
}
