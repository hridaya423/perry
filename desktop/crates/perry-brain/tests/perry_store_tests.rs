use perry_brain::perrys::perry_store::{PerryNameGenerator, PerryStore};

fn store() -> (tempfile::TempDir, std::path::PathBuf, PerryStore) {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join(uuid::Uuid::new_v4().to_string());
    let store = PerryStore::new(&directory);
    (root, directory, store)
}

#[test]
fn test_create_list_update_remove() {
    let (_root, _directory, store) = store();
    let perry = store.create("clean my desktop every morning", None, None, None).unwrap();
    assert_eq!(perry.name, "Tidy Desk");
    let fetched = store.list();
    assert_eq!(fetched.iter().map(|perry| perry.id).collect::<Vec<_>>(), [perry.id]);

    let mut updated = perry.clone();
    updated.job = "different job".into();
    store.update(&updated).unwrap();
    assert_eq!(store.list().first().map(|perry| perry.job.as_str()), Some("different job"));

    store.remove(perry.id).unwrap();
    assert_eq!(store.list().len(), 0);
}

#[test]
fn test_perry_memory_file() {
    let (_root, directory, store) = store();
    let perry = store.create("watch the build", None, None, None).unwrap();
    assert_eq!(store.memory(perry.id), "");
    store.set_memory("prefers short pings", perry.id).unwrap();
    assert_eq!(store.memory(perry.id), "prefers short pings");
    let other = store.create("sort downloads", None, None, None).unwrap();
    assert_eq!(store.memory(other.id), "");
    store.remove(perry.id).unwrap();
    assert_eq!(store.memory(perry.id), "");
    assert!(!directory.join(format!("{}.memory.md", perry_core::uuid_string(perry.id))).exists());
}

#[test]
fn test_corrupt_file_skipped() {
    let (_root, directory, store) = store();
    store.create("read the news every morning", None, None, None).unwrap();
    std::fs::write(directory.join("broken.json"), "not json").unwrap();
    let list = store.list();
    assert_eq!(list.len(), 1);
    assert_eq!(list.first().map(|perry| perry.name.as_str()), Some("Morning Scout"));
}

#[test]
fn test_name_generator_deterministic() {
    assert_eq!(PerryNameGenerator::two_word_name("clean my desktop"), "Tidy Desk");
    assert_eq!(PerryNameGenerator::two_word_name("clean my desktop"), "Tidy Desk");
    assert_eq!(PerryNameGenerator::two_word_name("read my inbox"), "Inbox Keeper");
    assert!(!PerryNameGenerator::two_word_name("xyzzy").is_empty());
    assert_eq!(PerryNameGenerator::two_word_name("xyzzy"), PerryNameGenerator::two_word_name("xyzzy"));
}
