mod common;

use common::{begin_turn, thread_with, turn};
use perry_brain::error::BrainError;
use perry_brain::model_types::{ModelContentPart, ModelMessage};
use perry_brain::thread_store::{PerryThread, ThreadStore, ThreadStoreError, TurnOutcome, WaitingInput};
use perry_core::Date;
use uuid::Uuid;

struct Fixture {
    _temporary: tempfile::TempDir,
    directory: std::path::PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let directory = temporary.path().join(Uuid::new_v4().to_string());
        Self { _temporary: temporary, directory }
    }

    fn store(&self) -> ThreadStore {
        ThreadStore::new(&self.directory)
    }

    fn file(&self, id: Uuid) -> std::path::PathBuf {
        self.directory.join(format!("{}.json", perry_core::uuid_string(id)))
    }

    fn block(&self) {
        if self.directory.exists() {
            std::fs::remove_dir_all(&self.directory).unwrap();
        }
        std::fs::write(&self.directory, b"blocked").unwrap();
    }
}

/// `JSONEncoder` with the `.iso8601` date strategy: the thread record without a version wrapper.
fn legacy_bytes(thread: &PerryThread) -> Vec<u8> {
    perry_core::json::encode(thread, perry_core::json::Format::COMPACT).unwrap()
}

fn waiting(text: &str) -> WaitingInput {
    WaitingInput::new(Uuid::new_v4(), text, Date::now())
}

fn append(store: &ThreadStore, id: Uuid, question: &str, answer: &str) -> Result<PerryThread, BrainError> {
    store.append_turn(id, question, answer, Vec::new(), Date::now())
}

fn schema_version(path: &std::path::Path) -> Option<i64> {
    serde_json::from_slice::<serde_json::Value>(&std::fs::read(path).unwrap()).unwrap()["schemaVersion"].as_i64()
}

#[test]
fn test_version_one_is_backed_up_before_waiting_input_migration() {
    let f = Fixture::new();
    let store = f.store();
    let mut thread = thread_with(vec![turn("Earlier", "Saved")]);
    thread.draft = "Existing draft".into();
    let payload: serde_json::Value = serde_json::from_slice(&legacy_bytes(&thread)).unwrap();
    let original = serde_json::to_vec(&serde_json::json!({"schemaVersion": 1, "conversation": payload})).unwrap();
    std::fs::create_dir_all(&f.directory).unwrap();
    let file = f.file(thread.id);
    std::fs::write(&file, &original).unwrap();
    let input = waiting("Guide me");
    store.stage_input(input.clone(), thread.id).unwrap();
    let backup = f.directory.join(format!("migration-backups/{}-v1.json", perry_core::uuid_string(thread.id)));
    assert_eq!(std::fs::read(&backup).unwrap(), original);
    let saved = f.store().thread(thread.id).unwrap();
    assert_eq!(saved.draft, thread.draft);
    assert_eq!(saved.turns.first().map(|turn| turn.answer.as_str()), Some("Saved"));
    assert_eq!(saved.waiting_inputs.as_ref().and_then(|inputs| inputs.first()).map(|input| input.id), Some(input.id));
    assert!(saved.pending_turn.is_none());
    assert_eq!(schema_version(&file), Some(2));
    store.delete(thread.id).unwrap();
    assert!(!file.exists());
    assert!(!backup.exists());
}

#[test]
fn test_waiting_input_survives_restart_without_replacing_draft_or_starting_work() {
    let f = Fixture::new();
    let store = f.store();
    let mut draft = PerryThread::new(Uuid::new_v4());
    draft.draft = "Separate draft".into();
    let thread = store.upsert(draft).unwrap();
    let input = waiting("show me how to save");
    store.stage_input(input.clone(), thread.id).unwrap();
    let restarted = f.store();
    let saved = restarted.thread(thread.id).unwrap();
    assert_eq!(saved.draft, "Separate draft");
    assert_eq!(
        saved.waiting_inputs.as_ref().map(|inputs| inputs.iter().map(|input| input.id).collect::<Vec<_>>()),
        Some(vec![input.id])
    );
    assert_eq!(
        saved.waiting_inputs.as_ref().map(|inputs| inputs.iter().map(|input| input.text.clone()).collect::<Vec<_>>()),
        Some(vec![input.text.clone()])
    );
    assert!(saved.pending_turn.is_none());
    assert!(saved.turns.is_empty());
    match restarted.restore_waiting_input(input.id, thread.id) {
        Err(BrainError::ThreadStore(ThreadStoreError::DraftOccupied)) => {}
        other => panic!("Restoration overwrote another draft: {other:?}"),
    }
    restarted.set_draft("", thread.id).unwrap();
    restarted.restore_waiting_input(input.id, thread.id).unwrap();
    let restored = f.store().thread(thread.id).unwrap();
    assert_eq!(restored.draft, input.text);
    assert!(restored.waiting_inputs.as_ref().is_some_and(Vec::is_empty));
    assert!(restored.pending_turn.is_none());
}

#[test]
fn test_waiting_input_promotes_atomically_only_for_its_exact_run_and_text() {
    let f = Fixture::new();
    let store = f.store();
    let id = Uuid::new_v4();
    let input = waiting("Guide me");
    store.stage_input(input.clone(), id).unwrap();
    match store.begin_turn(id, "Different task", None, input.id, Some(input.id)) {
        Err(BrainError::ThreadStore(ThreadStoreError::RunMismatch)) => {}
        other => panic!("Changed input reused a saved identity: {other:?}"),
    }
    store.begin_turn(id, &input.text, None, input.id, Some(input.id)).unwrap();
    let saved = f.store().thread(id).unwrap();
    assert_eq!(saved.pending_turn.as_ref().map(|pending| pending.id), Some(input.id));
    assert!(saved.waiting_inputs.as_ref().is_some_and(Vec::is_empty));
    assert!(saved.turns.is_empty());
}

#[test]
fn test_discarded_waiting_input_cannot_start_from_stale_callback() {
    let f = Fixture::new();
    let store = f.store();
    let id = Uuid::new_v4();
    let input = waiting("Guide me");
    store.stage_input(input.clone(), id).unwrap();
    store.remove_waiting_input(input.id, id).unwrap();
    match store.begin_turn(id, &input.text, None, input.id, Some(input.id)) {
        Err(BrainError::ThreadStore(ThreadStoreError::RunMismatch)) => {}
        other => panic!("Discarded request started: {other:?}"),
    }
    let saved = store.thread(id);
    assert!(saved.as_ref().and_then(|saved| saved.pending_turn.clone()).is_none());
    assert!(saved.is_some_and(|saved| saved.turns.is_empty()));
}

#[test]
fn test_legacy_conversation_is_backed_up_before_first_versioned_write() {
    let f = Fixture::new();
    let mut original = thread_with(vec![turn("Remember Cedar", "Cedar")]);
    original.title = "Existing conversation".into();
    let legacy = legacy_bytes(&original);
    std::fs::create_dir_all(&f.directory).unwrap();
    let file = f.file(original.id);
    std::fs::write(&file, &legacy).unwrap();
    let store = f.store();
    assert_eq!(
        store.thread(original.id).and_then(|loaded| loaded.turns.first().map(|turn| turn.question.clone())).as_deref(),
        Some("Remember Cedar")
    );
    store.set_draft("A follow-up", original.id).unwrap();
    let backup = f.directory.join(format!("migration-backups/{}-legacy.json", perry_core::uuid_string(original.id)));
    assert_eq!(std::fs::read(&backup).unwrap(), legacy);
    assert_eq!(schema_version(&file), Some(2));
    let restored = f.store().thread(original.id).unwrap();
    assert_eq!(restored.draft, "A follow-up");
    assert_eq!(restored.turns.len(), 1);
    store.delete(original.id).unwrap();
    assert!(!backup.exists());
    assert!(f.store().thread(original.id).is_none());
}

#[test]
fn test_migration_backup_failure_preserves_legacy_file_and_cache() {
    let f = Fixture::new();
    let mut original = PerryThread::new(Uuid::new_v4());
    original.title = "Legacy".into();
    let legacy = legacy_bytes(&original);
    std::fs::create_dir_all(&f.directory).unwrap();
    let file = f.file(original.id);
    std::fs::write(&file, &legacy).unwrap();
    std::fs::write(f.directory.join("migration-backups"), b"blocked").unwrap();
    let store = f.store();
    assert!(store.set_draft("Should not be acknowledged", original.id).is_err(), "Expected backup failure");
    assert_eq!(std::fs::read(&file).unwrap(), legacy);
    assert_eq!(store.thread(original.id).map(|retained| retained.draft), Some(String::new()));
}

#[test]
fn test_future_record_is_preserved_and_cannot_be_overwritten() {
    let f = Fixture::new();
    let id = Uuid::new_v4();
    std::fs::create_dir_all(&f.directory).unwrap();
    let file = f.file(id);
    let original = br#"{"schemaVersion":99,"conversation":{}}"#.to_vec();
    std::fs::write(&file, &original).unwrap();
    let store = f.store();
    assert_eq!(store.read_issues().len(), 1);
    assert!(store.upsert(PerryThread::new(id)).is_err(), "Expected unsupported record rejection");
    assert_eq!(std::fs::read(&file).unwrap(), original);
}

#[test]
fn test_welcome_draft_survives_restart_and_does_not_create_a_conversation() {
    let f = Fixture::new();
    let store = f.store();
    store.set_welcome_draft("An unfinished first question").unwrap();
    assert_eq!(f.store().welcome_draft().unwrap(), "An unfinished first question");
    assert!(f.store().list().is_empty());
    store.set_welcome_draft("").unwrap();
    assert_eq!(f.store().welcome_draft().unwrap(), "");
}

#[test]
fn test_unreadable_welcome_draft_is_not_overwritten() {
    let f = Fixture::new();
    std::fs::create_dir_all(&f.directory).unwrap();
    let file = f.directory.join("welcome.draft");
    let original = vec![0xff, 0xfe, 0xfd];
    std::fs::write(&file, &original).unwrap();
    assert!(f.store().set_welcome_draft("Replacement").is_err(), "The unreadable original must be preserved");
    assert_eq!(std::fs::read(&file).unwrap(), original);
}

#[test]
fn test_welcome_draft_write_failure_is_reported() {
    let f = Fixture::new();
    std::fs::write(&f.directory, b"blocked").unwrap();
    assert!(f.store().set_welcome_draft("Keep this input").is_err(), "The failed save must be visible to the caller");
}

#[test]
fn test_append_turn_creates_and_persists() {
    let f = Fixture::new();
    let store = f.store();
    let id = Uuid::new_v4();
    let thread = append(&store, id, "what's this button?", "The save button.").unwrap();
    assert_eq!(thread.turns.len(), 1);
    assert_eq!(thread.title, "what's this button?");
    let reloaded = f.store();
    assert_eq!(
        reloaded.thread(id).and_then(|thread| thread.turns.first().map(|turn| turn.answer.clone())).as_deref(),
        Some("The save button.")
    );
}

#[test]
fn test_list_is_newest_first() {
    let f = Fixture::new();
    let store = f.store();
    let older = store.append_turn(Uuid::new_v4(), "old", "a", Vec::new(), Date::from_unix(100.0)).unwrap();
    let newer = store.append_turn(Uuid::new_v4(), "new", "b", Vec::new(), Date::from_unix(200.0)).unwrap();
    assert_eq!(store.list().iter().map(|thread| thread.id).collect::<Vec<_>>(), [newer.id, older.id]);
}

#[test]
fn test_title_only_from_first_turn() {
    let f = Fixture::new();
    let store = f.store();
    let id = Uuid::new_v4();
    append(&store, id, "first q", "a").unwrap();
    append(&store, id, "second q", "b").unwrap();
    assert_eq!(store.thread(id).map(|thread| thread.title).as_deref(), Some("first q"));
}

#[test]
fn test_conversation_retains_source_turns() {
    let f = Fixture::new();
    let store = f.store();
    let id = Uuid::new_v4();
    for i in 1..=4 {
        append(&store, id, &format!("q{i}"), &format!("a{i}")).unwrap();
    }
    let questions: Vec<String> = store.thread(id).unwrap().turns.into_iter().map(|turn| turn.question).collect();
    assert_eq!(questions, ["q1", "q2", "q3", "q4"]);
}

#[test]
fn test_draft_persists_per_thread() {
    let f = Fixture::new();
    let store = f.store();
    let id = Uuid::new_v4();
    append(&store, id, "q", "a").unwrap();
    store.set_draft("half-typed reply", id).unwrap();
    assert_eq!(store.thread(id).map(|thread| thread.draft).as_deref(), Some("half-typed reply"));
}

#[test]
fn test_delete_removes_file_and_cache_entry() {
    let f = Fixture::new();
    let store = f.store();
    let id = Uuid::new_v4();
    append(&store, id, "q", "a").unwrap();
    store.delete(id).unwrap();
    assert!(store.thread(id).is_none());
    assert!(!f.file(id).exists());
}

#[test]
fn test_corrupt_record_is_reported_and_cannot_be_overwritten() {
    let f = Fixture::new();
    std::fs::create_dir_all(&f.directory).unwrap();
    let id = Uuid::new_v4();
    let file = f.file(id);
    std::fs::write(&file, b"not json").unwrap();
    let store = f.store();
    let valid = append(&store, Uuid::new_v4(), "Still available", "Yes").unwrap();
    assert_eq!(store.list().iter().map(|thread| thread.id).collect::<Vec<_>>(), [valid.id]);
    let issues: Vec<String> = store
        .read_issues()
        .iter()
        .map(|issue| issue.file.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(issues, [file.file_name().unwrap().to_string_lossy().into_owned()]);
    assert!(begin_turn(&store, id, "Do not replace the original").is_err(), "Unreadable records must be preserved");
    assert_eq!(std::fs::read(&file).unwrap(), b"not json");
}

#[test]
fn test_derived_title_truncates_and_strips_newlines() {
    assert_eq!(ThreadStore::derived_title("  what does this do?\nsecond line  "), "what does this do?");
    assert_eq!(ThreadStore::derived_title(&"x".repeat(100)), format!("{}…", "x".repeat(60)));
    assert_eq!(
        ThreadStore::derived_title("Give me three short tips for naming files, as a list, and one line of shell"),
        "Give me three short tips for naming files, as a list, and…"
    );
}

#[test]
fn test_failed_write_does_not_publish_an_unsaved_turn() {
    let f = Fixture::new();
    let store = f.store();
    let id = Uuid::new_v4();
    let saved = append(&store, id, "Keep this", "Saved").unwrap();
    f.block();
    assert!(append(&store, id, "Unsaved", "Must not appear saved").is_err(), "An unwritable store must report failure");
    assert_eq!(store.thread(id), Some(saved));
}

#[test]
fn test_failed_delete_keeps_the_conversation_available() {
    let f = Fixture::new();
    let store = f.store();
    let id = Uuid::new_v4();
    let saved = append(&store, id, "Keep this", "Saved").unwrap();
    f.block();
    assert!(store.delete(id).is_err(), "A failed deletion must be reported");
    assert_eq!(store.thread(id), Some(saved));
}

#[test]
fn test_pending_turn_survives_restart_and_prevents_another_run() {
    let f = Fixture::new();
    let id = Uuid::new_v4();
    let thread = begin_turn(&f.store(), id, "Rename the selected files").unwrap();
    let reloaded = f.store();
    let pending = reloaded.thread(id).and_then(|thread| thread.pending_turn);
    assert_eq!(pending.as_ref().map(|pending| pending.id), thread.pending_turn.as_ref().map(|pending| pending.id));
    assert_eq!(
        pending.as_ref().map(|pending| &pending.question),
        thread.pending_turn.as_ref().map(|pending| &pending.question)
    );
    match begin_turn(&reloaded, id, "Do it again") {
        Err(BrainError::ThreadStore(ThreadStoreError::UnfinishedTurn)) => {}
        other => panic!("An unreconciled task must not run again: {other:?}"),
    }
}

#[test]
fn test_finishing_turn_persists_outcome_once_and_preserves_new_draft() {
    let f = Fixture::new();
    let store = f.store();
    let id = Uuid::new_v4();
    let thread = begin_turn(&store, id, "Summarize this").unwrap();
    let run_id = thread.pending_turn.as_ref().unwrap().id;
    store.set_draft("Now make it shorter", id).unwrap();
    store.finish_turn(id, run_id, "Summary", TurnOutcome::Completed, Vec::new(), None).unwrap();
    let saved = f.store().thread(id).unwrap();
    assert!(saved.pending_turn.is_none());
    assert_eq!(saved.turns.len(), 1);
    assert_eq!(saved.turns.first().and_then(|turn| turn.outcome), Some(TurnOutcome::Completed));
    assert_eq!(saved.draft, "Now make it shorter");
    match store.finish_turn(id, run_id, "Duplicate", TurnOutcome::Completed, Vec::new(), None) {
        Err(BrainError::ThreadStore(ThreadStoreError::RunMismatch)) => {}
        other => panic!("A finished run must not append a second result: {other:?}"),
    }
}

#[test]
fn test_unsuccessful_outcomes_preserve_request_after_restart() {
    let f = Fixture::new();
    let store = f.store();
    for outcome in [TurnOutcome::Interrupted, TurnOutcome::Failed, TurnOutcome::Limited] {
        for initial_draft in ["", "Keep my request", "A newer follow-up"] {
            let id = Uuid::new_v4();
            let mut thread = PerryThread::new(id);
            thread.draft = initial_draft.into();
            store.upsert(thread).unwrap();
            let started = begin_turn(&store, id, "Keep my request").unwrap();
            store
                .finish_turn(id, started.pending_turn.as_ref().unwrap().id, "Partial", outcome, Vec::new(), None)
                .unwrap();
            let restored = f.store().thread(id).unwrap();
            assert_eq!(restored.draft, if initial_draft.is_empty() { "Keep my request" } else { initial_draft });
            assert_eq!(restored.turns.first().map(|turn| turn.answer.as_str()), Some("Partial"));
            assert_eq!(restored.turns.first().and_then(|turn| turn.outcome), Some(outcome));
            assert!(restored.pending_turn.is_none());
        }
    }
}

#[test]
fn test_successful_outcome_clears_only_its_own_draft() {
    let f = Fixture::new();
    let store = f.store();
    for initial_draft in ["Original request", "A newer follow-up"] {
        let id = Uuid::new_v4();
        let mut thread = PerryThread::new(id);
        thread.draft = initial_draft.into();
        store.upsert(thread).unwrap();
        let started = begin_turn(&store, id, "Original request").unwrap();
        store
            .finish_turn(
                id,
                started.pending_turn.as_ref().unwrap().id,
                "Done",
                TurnOutcome::Completed,
                Vec::new(),
                None,
            )
            .unwrap();
        let restored = f.store().thread(id).unwrap();
        assert_eq!(restored.draft, if initial_draft == "Original request" { "" } else { initial_draft });
    }
}

#[test]
fn test_context_retains_recent_pairs_and_current_request_within_budget() {
    let thread = thread_with(vec![turn("old question", "old answer"), turn("name?", "Perry")]);
    assert_eq!(
        thread.messages("spell it", 10),
        vec![
            ModelMessage::User(vec![ModelContentPart::text("name?")]),
            ModelMessage::assistant("Perry", Vec::new()),
            ModelMessage::User(vec![ModelContentPart::text("spell it")]),
        ]
    );
    assert_eq!(thread.turns.len(), 2);
}
