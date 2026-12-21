mod common;

use std::sync::Arc;

use common::{ScriptedProvider, begin_turn, first_text, thread_with, turn};
use perry_brain::cancel;
use perry_brain::conversation_context::{ConversationContext, ConversationContextError, PrepareOptions};
use perry_brain::error::BrainError;
use perry_brain::model_types::{
    ModelCapabilities, ModelContentPart, ModelEvent, ModelMessage, ModelRequest, ModelStopReason,
};
use perry_brain::thread_store::{PerryThread, ThreadStore, ThreadStoreError, Turn, TurnOutcome};

fn fixture() -> (tempfile::TempDir, std::path::PathBuf, Arc<ThreadStore>) {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join(uuid::Uuid::new_v4().to_string());
    let store = Arc::new(ThreadStore::new(&root));
    (temporary, root, store)
}

fn long_thread() -> PerryThread {
    thread_with((0..10).map(|index| turn(format!("Question {index}: {}", "q".repeat(190)), "a".repeat(200))).collect())
}

fn replies(text: &str, count: usize) -> Vec<Vec<ModelEvent>> {
    (0..count).map(|_| vec![ModelEvent::TextDelta(text.into()), ModelEvent::Done(ModelStopReason::EndTurn)]).collect()
}

fn scripted(text: &str, count: usize, capacity: Option<i64>) -> Arc<ScriptedProvider> {
    Arc::new(ScriptedProvider::with(
        replies(text, count),
        ModelCapabilities::TOOLS | ModelCapabilities::STREAMING,
        capacity,
    ))
}

fn limit(bytes: i64) -> PrepareOptions {
    PrepareOptions { history_byte_limit: bytes, base_request: None }
}

fn with_base(base: &ModelRequest) -> PrepareOptions {
    PrepareOptions { base_request: Some(base.clone()), ..PrepareOptions::default() }
}

fn user(text: &str) -> ModelMessage {
    ModelMessage::User(vec![ModelContentPart::text(text)])
}

fn selected_sources(messages: &[ModelMessage]) -> String {
    messages
        .iter()
        .filter_map(first_text)
        .filter(|text| text.starts_with("Selected original conversation turns"))
        .collect()
}

#[test]
fn test_image_cannot_bypass_text_context_budget() {
    let request = ModelRequest::new(vec![ModelMessage::User(vec![
        ModelContentPart::image(vec![1, 2], "image/png"),
        ModelContentPart::text("x".repeat(8192)),
    ])])
    .max_output_tokens(1024);
    assert!(request.reserving_output(Some(4096)).is_err());
    assert!(request.remaining_input_budget(Some(4096)).is_err());
    let small = ModelRequest::new(vec![ModelMessage::User(vec![
        ModelContentPart::image(vec![1, 2], "image/png"),
        ModelContentPart::text("Save"),
    ])])
    .max_output_tokens(1024);
    let available = small.remaining_input_budget(Some(4096)).unwrap().unwrap();
    assert!(available > 0);
    assert!(available < 4096 - 1024);
}

#[tokio::test]
async fn test_deferred_summary_answers_immediately_and_condenses_afterward() {
    let (_temporary, _root, store) = fixture();
    let original = long_thread();
    store.upsert(original.clone()).unwrap();
    let thread = begin_turn(&store, original.id, "Continue").unwrap();
    let run_id = thread.pending_turn.as_ref().unwrap().id;
    let provider = scripted("Condensed.", 20, None);
    let prepared = ConversationContext::prepare_deferring_summary(
        &thread,
        "Continue",
        run_id,
        store.clone(),
        provider.clone(),
        limit(2_048),
    )
    .await
    .unwrap();
    assert!(provider.requests().is_empty());
    assert_eq!(prepared.messages.last(), Some(&user("Continue")));
    let maintenance = prepared.maintenance.expect("maintenance");
    maintenance().await.unwrap();
    let after = store.thread(thread.id).unwrap();
    assert!(after.context_summary.as_ref().map(|summary| &summary.text).is_some());
    assert!(after.context_summary.as_ref().map_or(0, |summary| summary.source_turn_count) > 0);
    let unused = scripted("", 0, None);
    let repeated = ConversationContext::prepare_deferring_summary(
        &after,
        "Again",
        run_id,
        store.clone(),
        unused.clone(),
        limit(2_048),
    )
    .await
    .unwrap();
    assert!(repeated.maintenance.is_none());
    assert!(unused.requests().is_empty());
}

#[tokio::test]
async fn test_summary_save_after_turn_completion() {
    let (_temporary, _root, store) = fixture();
    let original = long_thread();
    store.upsert(original.clone()).unwrap();
    let thread = begin_turn(&store, original.id, "Continue").unwrap();
    let run_id = thread.pending_turn.as_ref().unwrap().id;
    store.finish_turn(thread.id, run_id, "Done.", TurnOutcome::Completed, Vec::new(), None).unwrap();

    let finished = store.thread(thread.id).unwrap();
    let covered: Vec<Turn> = finished.turns.iter().take(4).cloned().collect();
    store.save_context_summary("Cedar", &covered, thread.id, run_id).unwrap();
    assert_eq!(
        store.thread(thread.id).and_then(|saved| saved.context_summary).map(|summary| summary.text).as_deref(),
        Some("Cedar")
    );

    begin_turn(&store, thread.id, "Next").unwrap();
    match store.save_context_summary("Stale Cedar", &covered, thread.id, run_id) {
        Err(BrainError::ThreadStore(ThreadStoreError::RunMismatch)) => {}
        other => panic!("expected runMismatch, got {other:?}"),
    }
}

#[tokio::test]
async fn test_summary_survives_restart_and_retains_source_turns() {
    let (_temporary, root, store) = fixture();
    let original = long_thread();
    store.upsert(original.clone()).unwrap();
    let thread = begin_turn(&store, original.id, "Continue").unwrap();
    let run_id = thread.pending_turn.as_ref().unwrap().id;
    let provider = scripted("Remember Cedar; the previous rename was interrupted.", 20, None);
    let messages =
        ConversationContext::prepare(&thread, "Continue", run_id, store.clone(), provider.clone(), limit(2_048))
            .await
            .unwrap();
    assert_eq!(messages.last(), Some(&user("Continue")));
    assert!(provider.requests().iter().all(|request| request.tools.is_empty()));
    let restored = ThreadStore::new(&root).thread(thread.id).unwrap();
    assert_eq!(restored.turns.len(), original.turns.len());
    assert_eq!(
        restored.turns.iter().map(|turn| &turn.question).collect::<Vec<_>>(),
        original.turns.iter().map(|turn| &turn.question).collect::<Vec<_>>()
    );
    assert_eq!(restored.context_summary.as_ref().map(|summary| summary.source_turn_count), Some(7));
    let unused = scripted("", 0, None);
    let repeated =
        ConversationContext::prepare(&restored, "Continue", run_id, store.clone(), unused.clone(), limit(2_048))
            .await
            .unwrap();
    assert_eq!(repeated, messages);
    assert!(unused.requests().is_empty());
}

#[tokio::test]
async fn test_original_facts_and_corrections_remain_available_beside_lossy_summary() {
    let (_temporary, _root, store) = fixture();
    let mut turns = vec![turn("The Orchid project ships Thursday.", "Recorded.")];
    turns.extend(long_thread().turns);
    turns.push(turn("Correction: the Orchid project ships Friday, not Thursday.", "Updated."));
    turns.extend(long_thread().turns);
    let original = store.upsert(thread_with(turns.clone())).unwrap();
    let question = "When does the Orchid project ship?";
    let thread = begin_turn(&store, original.id, question).unwrap();
    let provider = scripted("The garden is quiet.", 40, Some(4096));
    let base = ModelRequest::new(vec![user(question)]).max_output_tokens(256);
    let messages = ConversationContext::prepare(
        &thread,
        question,
        thread.pending_turn.as_ref().unwrap().id,
        store.clone(),
        provider,
        with_base(&base),
    )
    .await
    .unwrap();
    let source = selected_sources(&messages);
    assert!(source.contains("The Orchid project ships Thursday."));
    assert!(source.contains("Correction: the Orchid project ships Friday, not Thursday."));
    assert!(source.find("The Orchid").unwrap() < source.find("Correction:").unwrap());
    let mut prepared = base.clone();
    prepared.messages = messages;
    assert!(prepared.reserving_output(Some(4096)).is_ok());
    assert_eq!(store.thread(thread.id).map(|saved| saved.turns), Some(turns));
}

#[tokio::test]
async fn test_recall_retains_failed_outcome_and_matches_accented_names() {
    let (_temporary, _root, store) = fixture();
    let mut export = turn("Export the Zéphyr report.", "Exported.");
    export.outcome = Some(TurnOutcome::Failed);
    export.failure_reason = Some("The export could not be verified.".into());
    let mut turns = vec![export];
    turns.extend(long_thread().turns);
    let original = store.upsert(thread_with(turns)).unwrap();
    let question = "Did the ZEPHYR export succeed?";
    let thread = begin_turn(&store, original.id, question).unwrap();
    let provider = scripted("The export succeeded.", 20, Some(4096));
    let base = ModelRequest::new(vec![user(question)]).max_output_tokens(256);
    let messages = ConversationContext::prepare(
        &thread,
        question,
        thread.pending_turn.as_ref().unwrap().id,
        store.clone(),
        provider,
        with_base(&base),
    )
    .await
    .unwrap();
    let source = selected_sources(&messages);
    assert!(source.contains("Zéphyr"));
    assert!(source.contains("\"outcome\":\"failed\""));
    assert!(source.contains("The export could not be verified."));
    assert!(!source.contains("Question 0:"));
    let mut prepared = base.clone();
    prepared.messages = messages;
    assert!(prepared.reserving_output(Some(4096)).is_ok());
}

#[tokio::test]
async fn test_recall_can_select_when_every_older_turn_matches() {
    let (_temporary, _root, store) = fixture();
    let turns = (0..20).map(|index| turn(format!("Orchid update {index}"), "A".repeat(200))).collect();
    let original = store.upsert(thread_with(turns)).unwrap();
    let question = "Orchid?";
    let thread = begin_turn(&store, original.id, question).unwrap();
    let provider = scripted("Updates exist.", 40, Some(4096));
    let base = ModelRequest::new(vec![user(question)]).max_output_tokens(256);
    let messages = ConversationContext::prepare(
        &thread,
        question,
        thread.pending_turn.as_ref().unwrap().id,
        store.clone(),
        provider,
        with_base(&base),
    )
    .await
    .unwrap();
    assert!(
        messages
            .iter()
            .filter_map(first_text)
            .any(|text| text.starts_with("Selected original conversation turns") && text.contains("Orchid update"))
    );
}

#[tokio::test]
async fn test_retrieval_does_not_hide_correction_displaced_from_recent_history() {
    let (_temporary, _root, store) = fixture();
    let filler = long_thread().turns[0].clone();
    let mut turns = vec![turn("Orchid ships Thursday.", "a".repeat(600))];
    turns.extend(std::iter::repeat_n(filler.clone(), 18));
    turns.push(turn("Orchid ships Friday instead.", "b".repeat(250)));
    turns.extend(std::iter::repeat_n(filler, 3));
    let original = store.upsert(thread_with(turns)).unwrap();
    let question = "When does Orchid ship?";
    let thread = begin_turn(&store, original.id, question).unwrap();
    let provider = scripted("The garden is quiet.", 40, Some(4096));
    let base = ModelRequest::new(vec![user(question)]).max_output_tokens(256);
    let messages = ConversationContext::prepare(
        &thread,
        question,
        thread.pending_turn.as_ref().unwrap().id,
        store.clone(),
        provider,
        with_base(&base),
    )
    .await
    .unwrap();
    assert!(messages.iter().filter_map(first_text).any(|text| text.contains("Orchid ships Friday instead.")));
    let mut prepared = base.clone();
    prepared.messages = messages;
    assert!(prepared.reserving_output(Some(4096)).is_ok());
}

#[tokio::test]
async fn test_incomplete_summary_does_not_replace_saved_context() {
    let (_temporary, _root, store) = fixture();
    let original = long_thread();
    store.upsert(original.clone()).unwrap();
    let thread = begin_turn(&store, original.id, "Continue").unwrap();
    let provider = Arc::new(ScriptedProvider::new(vec![vec![
        ModelEvent::TextDelta("Unfinished".into()),
        ModelEvent::Done(ModelStopReason::MaxTokens),
    ]]));
    match ConversationContext::prepare(
        &thread,
        "Continue",
        thread.pending_turn.as_ref().unwrap().id,
        store.clone(),
        provider,
        limit(2_048),
    )
    .await
    {
        Err(BrainError::ConversationContext(ConversationContextError::IncompleteSummary)) => {}
        other => panic!("Incomplete summaries must not be used: {:?}", other.map(|messages| messages.len())),
    }
    let saved = store.thread(thread.id).unwrap();
    assert!(saved.context_summary.is_none());
    assert_eq!(saved.turns, thread.turns);
    assert_eq!(saved.pending_turn, thread.pending_turn);
}

#[tokio::test]
async fn test_source_edit_invalidates_summary_but_appending_does_not() {
    let (_temporary, _root, store) = fixture();
    let original = long_thread();
    store.upsert(original.clone()).unwrap();
    let thread = begin_turn(&store, original.id, "Continue").unwrap();
    let run_id = thread.pending_turn.as_ref().unwrap().id;
    let covered: Vec<Turn> = thread.turns.iter().take(4).cloned().collect();
    store.save_context_summary("Cedar", &covered, thread.id, run_id).unwrap();
    let mut edited = store.thread(thread.id).unwrap();
    edited.turns.push(turn("New", "More"));
    let appended = store.upsert(edited.clone()).unwrap();
    assert!(appended.context_summary.is_some());
    edited.turns[0] = turn("Correction", "Birch");
    let corrected = store.upsert(edited).unwrap();
    assert!(corrected.context_summary.is_none());
    match store.save_context_summary("Stale Cedar", &covered, thread.id, run_id) {
        Err(BrainError::ThreadStore(ThreadStoreError::ContextChanged)) => {}
        other => panic!("A stale summary must not be saved: {other:?}"),
    }
}

#[tokio::test]
async fn test_cancelled_preparation_does_not_call_provider() {
    let (_temporary, _root, store) = fixture();
    let original = long_thread();
    store.upsert(original.clone()).unwrap();
    let thread = begin_turn(&store, original.id, "Continue").unwrap();
    let provider = Arc::new(ScriptedProvider::new(Vec::new()));
    let run_id = thread.pending_turn.as_ref().unwrap().id;
    let (task_store, task_provider) = (store.clone(), provider.clone());
    let task = cancel::spawn(async move {
        if let Some(token) = cancel::current() {
            token.cancel();
        }
        ConversationContext::prepare(&thread, "Continue", run_id, task_store, task_provider, limit(2_048)).await
    });
    match task.join().await.unwrap() {
        Err(BrainError::Cancelled) => {}
        other => panic!("Expected cancellation: {:?}", other.map(|messages| messages.len())),
    }
    assert!(provider.requests().is_empty());
}

#[tokio::test]
async fn test_small_context_preserves_every_unicode_scalar_while_condensing() {
    let (_temporary, _root, store) = fixture();
    let original_text = format!("a{}{}THE LAST FACT", "\u{0301}".repeat(2000), "🪴".repeat(2000));
    let original = thread_with(vec![turn("Remember everything", original_text.clone())]);
    store.upsert(original.clone()).unwrap();
    let thread = begin_turn(&store, original.id, "Continue").unwrap();
    let provider = scripted("The last fact remains saved.", 30, Some(8192));
    let base = ModelRequest::new(vec![user("Continue")]).system("Instruction ".repeat(100));
    let messages = ConversationContext::prepare(
        &thread,
        "Continue",
        thread.pending_turn.as_ref().unwrap().id,
        store.clone(),
        provider.clone(),
        with_base(&base),
    )
    .await
    .unwrap();
    let fragments: String = provider
        .requests()
        .iter()
        .flat_map(|request| request.messages.clone())
        .filter_map(|message| {
            first_text(&message).map(|text| text.split("\nNext transcript fragment:\n").last().unwrap_or("").to_owned())
        })
        .collect();
    assert!(fragments.contains(&original_text));
    assert!(provider.requests().len() > 1);
    let mut prepared = base.clone();
    prepared.messages = messages;
    assert!(prepared.reserving_output(Some(8192)).is_ok());
    let saved = store.thread(thread.id).unwrap();
    assert_eq!(saved.turns.first().map(|turn| turn.answer.clone()), Some(original_text));
    assert_eq!(saved.context_summary.map(|summary| summary.source_turn_count), Some(1));
}

#[tokio::test]
async fn test_oversized_turn_is_read_in_bounded_fragments() {
    let (_temporary, _root, store) = fixture();
    let marker = "THE FINAL FACT IS CEDAR";
    let original = thread_with(vec![turn("Read all", format!("{}{marker}", "x".repeat(8_000)))]);
    store.upsert(original.clone()).unwrap();
    let thread = begin_turn(&store, original.id, "Which fact?").unwrap();
    let provider = scripted("Cedar", 20, None);
    ConversationContext::prepare(
        &thread,
        "Which fact?",
        thread.pending_turn.as_ref().unwrap().id,
        store.clone(),
        provider.clone(),
        limit(2_048),
    )
    .await
    .unwrap();
    let inputs: Vec<String> = provider
        .requests()
        .iter()
        .flat_map(|request| request.messages.clone())
        .filter_map(|message| first_text(&message).map(str::to_owned))
        .collect();
    assert!(inputs.concat().contains(marker));
    assert!(inputs.iter().all(|input| perry_core::text::character_count(input) < 1_700));
    let saved = store.thread(thread.id).unwrap();
    assert_eq!(saved.context_summary.map(|summary| summary.source_turn_count), Some(1));
    assert_eq!(saved.turns.first().map(|turn| &turn.answer), original.turns.first().map(|turn| &turn.answer));
}

#[tokio::test]
async fn test_retrieved_turns_stay_within_their_share_of_the_history_budget() {
    let (_temporary, _root, store) = fixture();
    let turns = (0..40).map(|index| turn(format!("Orchid update {index}"), "A".repeat(200))).collect();
    let original = store.upsert(thread_with(turns)).unwrap();
    let question = "Orchid?";
    let thread = begin_turn(&store, original.id, question).unwrap();
    let provider = scripted("Updates exist.", 40, None);
    let messages = ConversationContext::prepare(
        &thread,
        question,
        thread.pending_turn.as_ref().unwrap().id,
        store.clone(),
        provider,
        limit(8_000),
    )
    .await
    .unwrap();
    let source = selected_sources(&messages);
    assert!(source.contains("Orchid update"));
    assert!(source.len() <= 4_000, "{} bytes of sources", source.len());
}
