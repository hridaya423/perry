use perry_brain::talk::pronunciation::{Pronunciation, PronunciationSource, PronunciationStore};

#[test]
fn test_respelling_replaces_whole_words_only() {
    let entries = [
        Pronunciation::new("Hridya", "Hrid-yah", PronunciationSource::User),
        Pronunciation::new("Siobhan", "Shi-vawn", PronunciationSource::User),
    ];
    assert_eq!(
        PronunciationStore::respell("Hi Hridya, Siobhan's notes are ready. Hridyas?", &entries),
        "Hi Hrid-yah, Shi-vawn's notes are ready. Hridyas?"
    );
}

#[test]
fn test_store_replaces_entries_case_insensitively() {
    let directory = tempfile::tempdir().unwrap();
    let store = PronunciationStore::new(Some(&directory.path().join(uuid::Uuid::new_v4().to_string())));
    store.set(Pronunciation::new("Hridya", "Hrid-ya", PronunciationSource::User)).unwrap();
    store.set(Pronunciation::new("hridya", "Hrid-yah", PronunciationSource::Learned)).unwrap();
    assert_eq!(store.entries().iter().map(|entry| entry.spoken.as_str()).collect::<Vec<_>>(), ["Hrid-yah"]);
    store.remove("HRIDYA").unwrap();
    assert!(store.entries().is_empty());
}
