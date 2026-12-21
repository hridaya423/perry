mod brain_support;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use perry_brain::thread_store::ThreadStore;
use perry_core::Date;
use perry_engine::brain::learner::ConversationLearner;
use perry_guide::memory_store::{MemoryConfiguration, MemoryRecord, MemoryStore};
use uuid::Uuid;

#[test]
fn test_title_cleaning() {
    assert_eq!(ConversationLearner::clean_title("\"Figma starter plan.\"").as_deref(), Some("Figma starter plan"));
    assert_eq!(
        ConversationLearner::clean_title("Title: Quarterly sales report\nextra").as_deref(),
        Some("Quarterly sales report")
    );
    assert_eq!(
        ConversationLearner::clean_title("This is far too long to be a sensible sidebar title for anyone"),
        None
    );
    assert_eq!(ConversationLearner::clean_title(""), None);
}

#[tokio::test]
async fn test_first_turn_gets_a_title_and_new_facts_are_remembered() {
    let directory = brain_support::temp_dir();
    let threads = Arc::new(ThreadStore::new(directory.path().join("Threads")));
    let memory = Arc::new(MemoryStore::new(Some(directory.path()), MemoryConfiguration::new(true, BTreeMap::new())));
    let question = "I want to learn figma. My manager Sam wants a mockup by Friday.";
    let thread = threads.append_turn(Uuid::new_v4(), question, "Start with frames.", Vec::new(), Date::now()).unwrap();
    let remembered: Arc<Mutex<Vec<MemoryRecord>>> = Arc::default();
    let titled = Arc::new(AtomicUsize::new(0));
    let learner = ConversationLearner::new(
        Arc::new(|prompt| {
            Box::pin(async move {
                Ok(if prompt.contains("title") && !prompt.contains("facts") {
                    "Learning Figma".to_owned()
                } else {
                    r#"{"facts": [{"text": "Manager is Sam", "kind": "person", "subject": "manager"}, {"text": "Mockup due Friday", "kind": "event", "subject": "mockup", "days": 5}]}"#.to_owned()
                })
            })
        }),
        threads.clone(),
        memory,
        {
            let remembered = remembered.clone();
            Arc::new(move |_, records| *remembered.lock().unwrap() = records)
        },
        {
            let titled = titled.clone();
            Arc::new(move || {
                titled.fetch_add(1, Ordering::SeqCst);
            })
        },
    );
    tokio::time::timeout(
        Duration::from_secs(5),
        learner.turn_completed(thread.id, question.into(), "Start with frames.".into()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(titled.load(Ordering::SeqCst), 1);
    assert_eq!(threads.thread(thread.id).map(|thread| thread.title).as_deref(), Some("Learning Figma"));
    let remembered = remembered.lock().unwrap();
    assert_eq!(
        remembered.iter().map(|record| record.summary.as_str()).collect::<Vec<_>>(),
        ["Manager is Sam", "Mockup due Friday"]
    );
    assert!(remembered[0].expires_at.is_none());
    assert!(remembered[1].expires_at.is_some());
}

#[tokio::test]
async fn test_paused_memory_learns_nothing() {
    let directory = brain_support::temp_dir();
    let threads = Arc::new(ThreadStore::new(directory.path().join("Threads")));
    let memory = Arc::new(MemoryStore::new(Some(directory.path()), MemoryConfiguration::new(false, BTreeMap::new())));
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = asked.clone();
    let learner = ConversationLearner::new(
        Arc::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {
                Ok(r#"{"facts": [{"text": "Likes tea", "kind": "preference", "subject": "drink"}]}"#.to_owned())
            })
        }),
        threads,
        memory,
        Arc::new(|_, _| panic!("memory is paused")),
        Arc::new(|| {}),
    );
    learner.turn_completed(Uuid::new_v4(), "hi".into(), "hello".into()).await.unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}
