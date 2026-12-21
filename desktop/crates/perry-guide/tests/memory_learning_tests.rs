use std::collections::BTreeSet;

use perry_core::Date;
use perry_guide::memory_store::{Category, MemoryConfiguration, MemoryRecord, MemoryStore};
use perry_platform::embedding::TextEmbedder;

fn store(directory: &tempfile::TempDir) -> MemoryStore {
    MemoryStore::new(Some(&directory.path().join(uuid::Uuid::new_v4().to_string())), MemoryConfiguration::enabled())
}

struct SharedWordsEmbedder;

impl SharedWordsEmbedder {
    fn words(text: &str) -> BTreeSet<String> {
        text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 3).map(str::to_lowercase).collect()
    }
}

impl TextEmbedder for SharedWordsEmbedder {
    fn distance(&self, a: &str, b: &str) -> Option<f64> {
        let (a, b) = (Self::words(a), Self::words(b));
        let union = a.union(&b).count().max(1) as f64;
        Some(1.0 - a.intersection(&b).count() as f64 / union)
    }
}

#[test]
fn test_newer_fact_replaces_the_same_subject() {
    let directory = tempfile::tempdir().unwrap();
    let memory = store(&directory);
    memory.remember(MemoryRecord::new(Category::AboutYou, "Manager is Sam").with_subject("manager"));
    memory.remember(MemoryRecord::new(Category::AboutYou, "Manager is Priya").with_subject("manager"));
    memory.remember(MemoryRecord::new(Category::AboutYou, "Works at Acme").with_subject("employer"));
    let summaries: Vec<String> = memory.snapshot().into_iter().map(|r| r.summary).collect();
    assert_eq!(summaries, ["Manager is Priya", "Works at Acme"]);
}

#[test]
fn test_expired_facts_leave_the_prompt() {
    let directory = tempfile::tempdir().unwrap();
    let memory = store(&directory);
    memory.remember(
        MemoryRecord::new(Category::AboutYou, "Launch was last week").with_expires_at(Date::now().adding(-60.0)),
    );
    memory.remember(MemoryRecord::new(Category::AboutYou, "Prefers short answers"));
    assert_eq!(memory.prompt_context(None, None, 12).as_deref(), Some("- [aboutYou] Prefers short answers"));
}

#[test]
fn test_relevant_facts_come_first() {
    let records = vec![
        MemoryRecord::new(Category::PastSession, "Booked a dentist appointment").with_created_at(Date::now()),
        MemoryRecord::new(Category::PastSession, "Wrote the quarterly sales report in Numbers")
            .with_created_at(Date::now().adding(-100.0)),
    ];
    let ranked = MemoryStore::ranked(records, Some("update the sales spreadsheet"), &SharedWordsEmbedder);
    assert_eq!(ranked.first().map(|r| r.summary.as_str()), Some("Wrote the quarterly sales report in Numbers"));
}
