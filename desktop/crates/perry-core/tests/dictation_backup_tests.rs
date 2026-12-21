mod common;

use chrono::{TimeZone, Utc};
use common::*;
use perry_core::Date;
use perry_core::dictation_backup::DictationBackupStore;

fn date(day: u32) -> Date {
    Date::from_unix(Utc.with_ymd_and_hms(2026, 9, day, 0, 0, 0).unwrap().timestamp() as f64)
}

fn texts(store: &DictationBackupStore<Utc>) -> Vec<String> {
    store.entries().into_iter().map(|entry| entry.text).collect()
}

#[test]
fn test_record_and_read_back() {
    let temp = tempfile::tempdir().unwrap();
    let store = DictationBackupStore::new(temp.path().join("backup"), Utc);
    store.record("first", None, date(20)).unwrap();
    store.record("second", Some("en"), date(20).adding(60.0)).unwrap();
    let entries = store.entries();
    assert_eq!(entries.iter().map(|entry| entry.text.as_str()).collect::<Vec<_>>(), vec!["first", "second"]);
    assert_eq!(entries.last().and_then(|entry| entry.language.as_deref()), Some("en"));
}

#[test]
fn test_empty_text_not_recorded() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("backup");
    let store = DictationBackupStore::new(&dir, Utc);
    store.record("   \n ", None, date(20)).unwrap();
    assert!(store.entries().is_empty());
    assert!(!exists(&dir));
}

#[test]
fn test_prune_keeps_seven_days() {
    let temp = tempfile::tempdir().unwrap();
    let store = DictationBackupStore::new(temp.path().join("backup"), Utc);
    store.record("old", None, date(10)).unwrap();
    store.record("edge", None, date(19)).unwrap();
    store.record("new", None, date(26)).unwrap();
    assert_eq!(texts(&store), vec!["edge", "new"]);
}

#[test]
fn test_corrupt_line_skipped() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("backup");
    let store = DictationBackupStore::new(&dir, Utc);
    store.record("good", None, date(20)).unwrap();
    let file = dir.join("2026-09-20.jsonl");
    std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .and_then(|mut handle| std::io::Write::write_all(&mut handle, b"not json\n"))
        .unwrap();
    assert_eq!(texts(&store), vec!["good"]);
}

#[test]
fn test_dates_outside_the_calendar_fail_without_panicking() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("backup");
    let store = DictationBackupStore::new(&dir, Utc);
    store.record("kept", None, date(20)).unwrap();
    for far in [1e20, -1e20] {
        assert!(store.record("lost", None, Date::from_unix(far)).is_err());
    }
    store.prune(Date::from_unix(-1e20)).unwrap();
    assert_eq!(texts(&store), vec!["kept"]);
    store.prune(Date::from_unix(1e20)).unwrap();
    assert!(texts(&store).is_empty());
}

#[test]
fn test_lines_ending_in_crlf_are_read() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("backup");
    std::fs::create_dir_all(&dir).unwrap();
    write(&dir.join("2026-09-20.jsonl"), b"{\"at\":1,\"text\":\"a\"}\r\n{\"at\":2,\"text\":\"b\"}\r\n");
    let store = DictationBackupStore::new(&dir, Utc);
    assert_eq!(texts(&store), vec!["a", "b"]);
}

#[test]
fn test_prune_reads_impossible_dates_as_the_calendar_does() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("backup");
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["2026-08-32", "2026-09-00", "2025-21-01", "2026-09-13", "2026-09-12", "2026-08-44"] {
        write(&dir.join(format!("{name}.jsonl")), b"");
    }
    DictationBackupStore::new(&dir, Utc).prune(date(20)).unwrap();
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, vec!["2026-08-44.jsonl", "2026-09-13.jsonl"]);
}
