use perry_brain::perrys::memory_files::MemoryFiles;

fn files() -> (tempfile::TempDir, std::path::PathBuf, MemoryFiles) {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join(uuid::Uuid::new_v4().to_string());
    let files = MemoryFiles::new(&directory);
    (root, directory, files)
}

#[test]
fn test_round_trip() {
    let (_root, _directory, files) = files();
    assert_eq!(files.profile(), "");
    files.write_profile("prefers terse answers").unwrap();
    files.write_context("working on Perry").unwrap();
    assert_eq!(files.profile(), "prefers terse answers");
    assert_eq!(files.context(), "working on Perry");
}

#[test]
fn test_prompt_block_omits_empty() {
    let (_root, _directory, files) = files();
    assert_eq!(files.prompt_block(), "");
    files.write_context("ctx only").unwrap();
    assert_eq!(files.prompt_block(), "Current context:\nctx only");
    files.write_profile("prof").unwrap();
    assert!(files.prompt_block().contains("Profile:\nprof"));
    assert!(files.prompt_block().contains("Current context:\nctx only"));
}

#[test]
fn test_profile_fields_upsert_one_line_each() {
    let (_root, _directory, files) = files();
    assert!(files.profile_field("Name").is_none());
    files.write_profile("prefers terse answers").unwrap();
    files.set_profile_field("Name", "Ada").unwrap();
    assert_eq!(files.profile(), "prefers terse answers\n- Name: Ada\n");
    files.set_profile_field("Name", "  Ada Lovelace ").unwrap();
    files.set_profile_field("Work", "Designer").unwrap();
    assert_eq!(files.profile(), "prefers terse answers\n- Name: Ada Lovelace\n- Work: Designer\n");
    assert_eq!(files.profile_field("name").as_deref(), Some("Ada Lovelace"));
    files.set_profile_field("Name", "").unwrap();
    assert!(files.profile_field("Name").is_none());
    assert_eq!(files.profile(), "prefers terse answers\n- Work: Designer\n");
}

#[test]
fn test_atomic_write_leaves_no_tmp() {
    let (_root, directory, files) = files();
    files.write_profile("x").unwrap();
    let leftovers: Vec<String> = std::fs::read_dir(&directory)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.') || name.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}
