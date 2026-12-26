mod home_support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use home_support::{
    TempDir, answers, block, coordinator, home_with, main_actor, poll_until, recording_answers, store, suspended,
    unblock,
};
use perry_brain::thread_store::{PerryThread, ThreadStore, Turn, TurnOutcome, WaitingInput};
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_contract::state::home::{PendingQuestion, Selection};
use perry_core::date::Date;
use perry_drivers::models::screen::ScreenTargetHint;
use perry_engine::agent::coordinator::RunKind;
use perry_engine::home::controller::HomeController;
use perry_engine::home::model::HomeModel;
use perry_engine::talk::session::TalkError;
use uuid::Uuid;

fn thread_with_draft(draft: &str) -> PerryThread {
    let mut thread = PerryThread::new(Uuid::new_v4());
    thread.draft = draft.into();
    thread
}

fn waiting_texts(thread: Option<&PerryThread>) -> Option<Vec<String>> {
    thread?.waiting_inputs.as_ref().map(|inputs| inputs.iter().map(|input| input.text.clone()).collect())
}

fn waiting_is_empty(thread: Option<&PerryThread>) -> Option<bool> {
    thread.and_then(|thread| thread.waiting_inputs.as_ref().map(Vec::is_empty))
}

fn unsaved_texts(home: &HomeController) -> Vec<String> {
    home.model().state().unsaved_inputs.iter().map(|input| input.request.text.clone()).collect()
}

fn first_thread(home: &HomeController) -> Option<PerryThread> {
    home.model().state().threads().first().map(|thread| (**thread).clone())
}

fn target(bundle: &str, process: i32, window: i64) -> ScreenTargetHint {
    ScreenTargetHint {
        bundle_id: Some(bundle.into()),
        process_id: Some(process),
        window_id: Some(window),
        window_title: None,
    }
}

type Delivery = (Uuid, Option<ScreenTargetHint>);

#[test]
fn test_home_follow_up_save_failure_preserves_accepted_text_and_cannot_dispatch() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().join("threads");
        let store = store(&root);
        let thread = store.upsert(thread_with_draft("Original follow-up")).unwrap();
        let home = home_with(&store);
        home.model().set_threads(vec![thread.clone()]);
        let dispatched = Rc::new(RefCell::new(0));
        home.set_answer_provider(recording_answers(&dispatched, AgentFinish::Completed));
        block(&root);
        home.model().send(thread.id, "Original follow-up");
        home.model().update(|state| state.drafts.insert(thread.id, "A different draft".into()));
        home.join_all().await;
        assert_eq!(*dispatched.borrow(), 0);
        assert_eq!(unsaved_texts(&home), ["Original follow-up"]);
        assert!(home.model().state().pending_questions().is_empty());
        unblock(&root);
        let id = home.model().state().unsaved_inputs.first().map(|input| input.id()).unwrap();
        home.model().on_retry_input_save(id);
        home.join_input_saves().await;
        let saved = ThreadStore::new(&root).thread(thread.id);
        assert_eq!(
            saved.as_ref().and_then(|saved| saved.waiting_inputs.as_ref()?.first().map(|input| input.text.clone())),
            Some("Original follow-up".into())
        );
        assert!(saved.unwrap().pending_turn.is_none());
        assert_eq!(*dispatched.borrow(), 0);
        assert_eq!(home.model().state().drafts.get(&thread.id).map(String::as_str), Some("A different draft"));
    });
}

#[test]
fn test_failed_inputs_remain_separate_and_retry_only_saves() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().to_path_buf();
        let home = HomeController::new();
        let dispatched = Rc::new(RefCell::new(0));
        home.set_answer_provider(recording_answers(&dispatched, AgentFinish::Failed("Must not run".into())));
        home.model().update(|state| state.new_conversation_draft = "Another draft".into());
        let first = home.accept_input("First unsaved request", None, None, None);
        let second = home.accept_input("Second unsaved request", Some(first.thread_id), None, None);
        for input in [&first, &second] {
            assert!(input.saved.clone().await.is_err(), "Missing storage must fail");
        }
        assert_eq!(unsaved_texts(&home), [first.request.text.clone(), second.request.text.clone()]);
        home.model().on_retry_input_save(first.request.id);
        home.join_input_saves().await;
        assert_eq!(home.model().state().unsaved_inputs.len(), 2);
        home.set_thread_store(Some(Arc::new(ThreadStore::new(&root))));
        home.model().on_retry_input_save(first.request.id);
        home.model().on_retry_input_save(first.request.id);
        home.join_input_saves().await;
        let ids: Vec<Uuid> = home.model().state().unsaved_inputs.iter().map(|input| input.id()).collect();
        assert_eq!(ids, [second.request.id]);
        let disk = ThreadStore::new(&root).thread(first.thread_id).unwrap();
        assert_eq!(
            disk.waiting_inputs.map(|inputs| inputs.iter().map(|input| input.id).collect::<Vec<_>>()),
            Some(vec![first.request.id])
        );
        assert!(disk.pending_turn.is_none());
        assert!(disk.turns.is_empty());
        assert_eq!(*dispatched.borrow(), 0);
        assert_eq!(home.model().state().new_conversation_draft, "Another draft");
        home.close_admission();
        home.model().on_discard_unsaved_input(second.request.id);
        assert_eq!(home.model().state().unsaved_inputs.len(), 1);
        home.reopen_admission();
        home.model().on_discard_unsaved_input(second.request.id);
        assert!(home.model().state().unsaved_inputs.is_empty());
    });
}

#[test]
fn test_save_retry_rechecks_repaired_storage_without_replacing_the_store() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().join("Threads");
        std::fs::write(&root, "Unavailable directory").unwrap();
        let home = home_with(&store(&root));
        let input = home.accept_input("Keep this request", None, None, None);
        assert!(input.saved.clone().await.is_err(), "Storage must fail");
        unblock(&root);
        home.model().on_retry_input_save(input.request.id);
        home.join_input_saves().await;
        assert!(home.model().state().unsaved_inputs.is_empty());
        let saved = ThreadStore::new(&root).thread(input.thread_id);
        assert_eq!(
            waiting_texts(saved.as_ref()).and_then(|texts| texts.first().cloned()),
            Some(input.request.text.clone())
        );
        assert!(saved.unwrap().pending_turn.is_none());
    });
}

#[test]
fn test_welcome_failure_retains_original_text_after_composer_changes() {
    main_actor(async {
        let directory = TempDir::new();
        let home = HomeController::new();
        home.model().on_start_conversation("Original request".into());
        home.join_all().await;
        home.model().update(|state| state.new_conversation_draft = "Replacement draft".into());
        assert_eq!(unsaved_texts(&home), ["Original request"]);
        home.set_thread_store(Some(store(directory.path())));
        let id = home.model().state().unsaved_inputs.first().map(|input| input.id()).unwrap();
        home.model().on_retry_input_save(id);
        home.join_input_saves().await;
        assert_eq!(home.model().state().new_conversation_draft, "Replacement draft");
        let first = first_thread(&home);
        assert_eq!(
            waiting_texts(first.as_ref()).and_then(|texts| texts.first().cloned()),
            Some("Original request".into())
        );
        assert!(first.unwrap().pending_turn.is_none());
    });
}

#[test]
fn test_maintenance_drains_input_and_invalidates_erased_conversation_cache() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().join("threads");
        let store = store(&root);
        let mut old = thread_with_draft("Old draft");
        old.turns = vec![Turn::new("Old secret", "Old answer", Vec::new(), Date::now())];
        let thread = store.upsert(old).unwrap();
        let home = home_with(&store);
        home.model().set_threads(vec![thread.clone()]);
        home.model().update(|state| {
            state.sidebar_selection = Some(Selection::Thread { id: thread.id });
            state.drafts.insert(thread.id, "Unsaved old draft".into());
            state.new_conversation_draft = "Old welcome draft".into();
        });
        let accepted = home.accept_input("Accepted before maintenance", Some(thread.id), None, None);
        home.close_admission();
        let rejected = home.accept_input("Too late", Some(Uuid::new_v4()), None, None);
        assert_eq!(rejected.saved.clone().await, Err(TalkError::Cancelled), "Closed Home accepted input");
        home.join_all().await;
        accepted.saved.clone().await.unwrap();
        let before = store.thread(thread.id);
        assert_eq!(before.and_then(|before| before.waiting_inputs).map(|inputs| inputs.len()), Some(1));
        std::fs::remove_dir_all(&root).unwrap();
        home.reload_after_erasure().await;
        assert!(home.model().state().threads().is_empty());
        assert!(home.model().state().drafts.is_empty());
        assert!(home.model().state().new_conversation_draft.is_empty());
        assert!(home.model().state().sidebar_selection.is_none());
        home.reopen_admission();
        let fresh = home.accept_input("Fresh request", Some(thread.id), None, None);
        fresh.saved.clone().await.unwrap();
        let reopened = ThreadStore::new(&root).thread(thread.id);
        assert!(reopened.as_ref().is_some_and(|reopened| reopened.turns.is_empty()));
        assert_eq!(waiting_texts(reopened.as_ref()), Some(vec!["Fresh request".to_owned()]));
        assert_eq!(reopened.map(|reopened| reopened.draft), Some(String::new()));
    });
}

#[test]
fn test_maintenance_blocks_queued_home_send_and_joins_draft_writes() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let home = home_with(&store);
        let dispatched = Rc::new(RefCell::new(0));
        home.set_answer_provider(recording_answers(&dispatched, AgentFinish::Completed));
        home.model().update_new_draft("Save this before quitting");
        home.model().on_start_conversation("Save this before quitting".into());
        home.close_admission();
        home.join_all().await;
        assert_eq!(*dispatched.borrow(), 0);
        assert!(!home.model().state().is_creating_conversation);
        assert!(home.model().state().pending_questions().is_empty());
        assert_eq!(store.welcome_draft().unwrap(), "Save this before quitting");
        let saved = store.list();
        assert_eq!(saved.first().map(|thread| thread.draft.as_str()), Some("Save this before quitting"));
        assert!(saved.first().is_some_and(|thread| thread.turns.is_empty()));
    });
}

#[test]
fn test_waiting_request_restores_without_sending_or_overwriting_other_drafts() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let thread_id = Uuid::new_v4();
        let input = WaitingInput::new(Uuid::new_v4(), "Show me how to save this document", Date::now());
        store.stage_input(input.clone(), thread_id).unwrap();
        let home = home_with(&store);
        home.model().set_threads(store.list());
        home.model().update(|state| state.new_conversation_draft = "Welcome draft".into());
        let sent = Rc::new(RefCell::new(0));
        home.set_answer_provider(recording_answers(&sent, AgentFinish::Completed));
        home.model().update(|state| state.drafts.insert(thread_id, "Unrelated draft".into()));
        home.model().on_restore_waiting_input(thread_id, input.id);
        assert_eq!(home.model().state().drafts.get(&thread_id).map(String::as_str), Some("Unrelated draft"));
        home.model().update(|state| state.drafts.insert(thread_id, String::new()));
        home.model().on_restore_waiting_input(thread_id, input.id);
        assert_eq!(home.model().state().drafts.get(&thread_id), Some(&input.text));
        home.model().update(|state| state.drafts.insert(thread_id, "Edited during the save".into()));
        let restored = poll_until(|| waiting_is_empty(first_thread(&home).as_ref()) == Some(true)).await;
        assert!(restored);
        assert_eq!(home.model().state().drafts.get(&thread_id).map(String::as_str), Some("Edited during the save"));
        assert_eq!(home.model().state().new_conversation_draft, "Welcome draft");
        assert_eq!(*sent.borrow(), 0);
        let saved = store.thread(thread_id).unwrap();
        assert_eq!(saved.draft, input.text);
        assert!(saved.pending_turn.is_none());
    });
}

fn queued_home(store: &Arc<ThreadStore>, thread: &PerryThread) -> HomeController {
    let home = home_with(store);
    home.model().set_threads(vec![thread.clone()]);
    home.model().set_working_threads([thread.id].into());
    home
}

fn queued_ids(home: &HomeController, thread: Uuid) -> Option<Vec<Uuid>> {
    home.model().state().queued_follow_ups.get(&thread).map(|queue| queue.iter().map(|item| item.id).collect())
}

fn queued_texts(home: &HomeController, thread: Uuid) -> Option<Vec<String>> {
    home.model()
        .state()
        .queued_follow_ups
        .get(&thread)
        .map(|queue| queue.iter().map(|item| item.text.clone()).collect())
}

#[test]
fn test_queued_follow_ups_are_staged_hidden_from_recovery_and_recoverable_after_relaunch() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let thread = store.upsert(PerryThread::new(Uuid::new_v4())).unwrap();
        let home = queued_home(&store, &thread);
        home.model().send(thread.id, "second");
        home.model().send(thread.id, "third");
        home.join_input_saves().await;
        let saved = store.thread(thread.id);
        assert_eq!(waiting_texts(saved.as_ref()), Some(vec!["second".to_owned(), "third".to_owned()]));
        assert_eq!(
            saved
                .and_then(|saved| saved.waiting_inputs)
                .map(|inputs| inputs.iter().map(|input| input.id).collect::<Vec<_>>()),
            queued_ids(&home, thread.id)
        );
        assert_eq!(waiting_is_empty(first_thread(&home).as_ref()), Some(true));
        assert_eq!(queued_texts(&home, thread.id), Some(vec!["second".to_owned(), "third".to_owned()]));
        let relaunched = home_with(&store);
        relaunched.refresh_threads().await;
        assert_eq!(
            waiting_texts(first_thread(&relaunched).as_ref()),
            Some(vec!["second".to_owned(), "third".to_owned()])
        );
        assert!(queued_texts(&relaunched, thread.id).is_none());
    });
}

#[test]
fn test_termination_join_waits_for_staged_follow_ups_and_drafts() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let thread = store.upsert(PerryThread::new(Uuid::new_v4())).unwrap();
        let home = queued_home(&store, &thread);
        home.model().send(thread.id, "queued before quit");
        home.model().update_new_draft("draft before quit");

        home.join_pending_writes(Duration::from_secs(2)).await;

        assert_eq!(waiting_texts(store.thread(thread.id).as_ref()), Some(vec!["queued before quit".to_owned()]));
        assert_eq!(store.welcome_draft().unwrap(), "draft before quit");
    });
}

#[test]
fn test_termination_join_gives_up_after_its_timeout() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let thread = store.upsert(PerryThread::new(Uuid::new_v4())).unwrap();
        let home = queued_home(&store, &thread);
        home.model().update_new_draft("slow draft");

        let started = Instant::now();
        home.join_pending_writes(Duration::from_millis(20)).await;
        let elapsed = started.elapsed();

        assert!(elapsed < Duration::from_millis(300));
        assert_eq!(store.welcome_draft().unwrap(), "");
        home.join_all().await;
        assert_eq!(store.welcome_draft().unwrap(), "slow draft");
    });
}

#[test]
fn test_a_queued_follow_up_being_sent_never_shows_as_waiting_input() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let thread = store.upsert(PerryThread::new(Uuid::new_v4())).unwrap();
        let home = queued_home(&store, &thread);
        let released = Rc::new(Cell::new(false));
        let gate = released.clone();
        home.set_answer_provider(answers(move |_, _, _| {
            let gate = gate.clone();
            async move {
                while !gate.get() {
                    home_support::sleep_ms(10).await;
                }
                AgentFinish::Completed
            }
        }));
        home.model().send(thread.id, "second");
        home.join_input_saves().await;
        home.model().set_working_threads(Default::default());
        let sending = poll_until(|| home.model().pending_question(thread.id).is_some()).await;
        assert!(sending);
        assert!(queued_texts(&home, thread.id).is_none());
        home.join_input_saves().await;
        home.refresh_threads().await;

        assert_eq!(waiting_texts(store.thread(thread.id).as_ref()), Some(vec!["second".to_owned()]));
        assert!(waiting_is_empty(first_thread(&home).as_ref()).unwrap_or(true));

        released.set(true);
        home.join_all().await;
        assert!(home.model().pending_question(thread.id).is_none());
        assert_eq!(waiting_texts(first_thread(&home).as_ref()), Some(vec!["second".to_owned()]));
    });
}

#[test]
fn test_sending_a_queued_follow_up_leaves_no_waiting_input() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let thread = store.upsert(PerryThread::new(Uuid::new_v4())).unwrap();
        let home = queued_home(&store, &thread);
        let begun = Rc::new(RefCell::new(Vec::new()));
        let (writer, record) = (store.clone(), begun.clone());
        home.set_answer_provider(answers(move |input, _, _| {
            let (store, begun) = (writer.clone(), record.clone());
            async move {
                let started = match store.begin_turn(
                    input.thread_id,
                    &input.request.text,
                    None,
                    input.request.id,
                    Some(input.request.id),
                ) {
                    Ok(started) => started,
                    Err(error) => return AgentFinish::Failed(error.to_string()),
                };
                begun.borrow_mut().push(input.request.id);
                let run_id = started.pending_turn.unwrap().id;
                match store.finish_turn(input.thread_id, run_id, "Done", TurnOutcome::Completed, Vec::new(), None) {
                    Ok(()) => AgentFinish::Completed,
                    Err(error) => AgentFinish::Failed(error.to_string()),
                }
            }
        }));
        home.model().send(thread.id, "second");
        home.join_input_saves().await;
        let staged_id = queued_ids(&home, thread.id).unwrap()[0];
        let elsewhere = Uuid::new_v4();
        home.model().update(|state| state.sidebar_selection = Some(Selection::Thread { id: elsewhere }));
        home.model().set_working_threads(Default::default());
        let finished = poll_until(|| {
            queued_texts(&home, thread.id).is_none() && home.model().state().pending_questions().is_empty()
        })
        .await;
        assert!(finished);
        home.join_all().await;
        assert_eq!(*begun.borrow(), [staged_id]);
        let saved = store.thread(thread.id).unwrap();
        assert_eq!(saved.turns.iter().map(|turn| turn.question.as_str()).collect::<Vec<_>>(), ["second"]);
        assert!(saved.waiting_inputs.as_ref().is_none_or(Vec::is_empty));
        assert!(waiting_is_empty(first_thread(&home).as_ref()).unwrap_or(true));
        assert!(home.model().state().unsaved_inputs.is_empty());
        assert_eq!(
            home.model().state().sidebar_selection,
            Some(Selection::Thread { id: elsewhere }),
            "a queued send must not pull you back to its conversation"
        );
    });
}

#[test]
fn test_removing_a_queued_follow_up_deletes_its_staged_input() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let thread = store.upsert(PerryThread::new(Uuid::new_v4())).unwrap();
        let home = queued_home(&store, &thread);
        home.model().send(thread.id, "second");
        home.model().send(thread.id, "third");
        let second = queued_ids(&home, thread.id).unwrap()[0];
        home.model().remove_queued(thread.id, second);
        home.join_all().await;
        assert_eq!(waiting_texts(store.thread(thread.id).as_ref()), Some(vec!["third".to_owned()]));
        assert_eq!(queued_texts(&home, thread.id), Some(vec!["third".to_owned()]));
    });
}

#[test]
fn test_failed_stage_keeps_the_queued_text_and_reports_the_error() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().join("threads");
        let store = store(&root);
        let thread = store.upsert(PerryThread::new(Uuid::new_v4())).unwrap();
        let home = queued_home(&store, &thread);
        block(&root);
        home.model().send(thread.id, "Keep these words");
        home.join_input_saves().await;
        assert_eq!(queued_texts(&home, thread.id), Some(vec!["Keep these words".to_owned()]));
        assert!(home.model().state().storage_error.is_some());
    });
}

#[test]
fn test_erasure_leaves_no_queued_or_staged_follow_ups() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().join("threads");
        let store = store(&root);
        let thread = store.upsert(PerryThread::new(Uuid::new_v4())).unwrap();
        let home = queued_home(&store, &thread);
        home.model().send(thread.id, "second");
        home.join_input_saves().await;
        std::fs::remove_dir_all(&root).unwrap();
        home.reload_after_erasure().await;
        assert!(home.model().state().queued_follow_ups.is_empty());
        assert!(home.model().state().threads().is_empty());
        let reopened = ThreadStore::new(&root).list();
        assert!(reopened.iter().flat_map(|thread| thread.waiting_inputs.iter().flatten()).next().is_none());
    });
}

#[test]
fn test_stop_before_provider_dispatch_preserves_draft_and_prevents_run() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let thread = store.upsert(thread_with_draft("Do not lose this request")).unwrap();
        let home = home_with(&store);
        home.model().set_threads(vec![thread.clone()]);
        let dispatched = Rc::new(RefCell::new(0));
        home.set_answer_provider(recording_answers(&dispatched, AgentFinish::Completed));
        home.model().send(thread.id, &thread.draft);
        home.model().on_stop(thread.id);
        assert!(home.model().state().stopping_threads.contains(&thread.id));
        let settled = poll_until(|| home.model().state().pending_questions().is_empty()).await;
        assert!(settled);
        assert_eq!(*dispatched.borrow(), 0);
        assert!(home.model().state().stopping_threads.is_empty());
        assert_eq!(home.model().state().draft(&thread), "Do not lose this request");
        assert!(store.thread(thread.id).is_some_and(|saved| saved.turns.is_empty()));
    });
}

#[test]
fn test_stop_acknowledges_while_coordinator_retires_and_preserves_input() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let thread = store.upsert(thread_with_draft("Keep this unfinished task")).unwrap();
        let entered = Rc::new(tokio::sync::Notify::new());
        let coordinator = coordinator(suspended(entered.clone()), &store);
        let home = home_with(&store);
        home.model().set_threads(vec![thread.clone()]);
        let running = coordinator.clone();
        home.set_answer_provider(answers(move |input, target, _| {
            let coordinator = running.clone();
            async move {
                let mut finish = AgentFinish::Interrupted;
                let events = coordinator.run(
                    input.thread_id,
                    &input.request.text,
                    RunKind::Chat,
                    input.request.id,
                    target,
                    Some(input.request.id),
                );
                events
                    .to_end(|event| {
                        if let AgentLoopEvent::Finished(result) = event {
                            finish = result.clone();
                        }
                    })
                    .await;
                finish
            }
        }));
        let stop_requests = Rc::new(Cell::new(0));
        let (requests, stopping) = (stop_requests.clone(), coordinator.clone());
        home.set_on_stop(move |id| {
            requests.set(requests.get() + 1);
            stopping.stop(id);
        });
        home.model().send(thread.id, &thread.draft);
        tokio::time::timeout(Duration::from_secs(2), entered.notified()).await.expect("Provider setup started");
        home.model().on_stop(thread.id);
        home.model().on_stop(thread.id);
        assert_eq!(stop_requests.get(), 1);
        assert!(home.model().state().stopping_threads.contains(&thread.id));
        let settled = poll_until(|| home.model().state().pending_questions().is_empty()).await;
        assert!(settled);
        assert!(home.model().state().stopping_threads.is_empty());
        assert!(coordinator.running_threads().is_empty());
        let saved = store.thread(thread.id).unwrap();
        assert_eq!(saved.turns.first().and_then(|turn| turn.outcome), Some(TurnOutcome::Interrupted));
        assert!(saved.pending_turn.is_none());
        assert_eq!(saved.draft, thread.draft);
        let refreshed = home.model().state().thread(thread.id).cloned().unwrap();
        assert_eq!(home.model().state().draft(&refreshed), thread.draft);
    });
}

#[test]
fn test_compact_conversation_saves_before_home_opens_and_reopens_in_home() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().to_path_buf();
        let store = store(&root);
        let home = home_with(&store);
        let fixture = target("fixture.editor", 10, 20);
        let received = Rc::new(RefCell::new(Vec::new()));
        let (writer, seen) = (store.clone(), received.clone());
        home.set_answer_provider(answers(move |input, target, partial| {
            let (store, seen) = (writer.clone(), seen.clone());
            async move {
                seen.borrow_mut().push(target);
                let thread = match store.begin_turn(
                    input.thread_id,
                    &input.request.text,
                    None,
                    input.request.id,
                    Some(input.request.id),
                ) {
                    Ok(thread) => thread,
                    Err(error) => return AgentFinish::Failed(error.to_string()),
                };
                partial("Cedar".into());
                match store.finish_turn(
                    input.thread_id,
                    thread.pending_turn.unwrap().id,
                    "Cedar",
                    TurnOutcome::Completed,
                    Vec::new(),
                    None,
                ) {
                    Ok(()) => AgentFinish::Completed,
                    Err(error) => AgentFinish::Failed(error.to_string()),
                }
            }
        }));
        home.prepare_conversation(Some(fixture.clone()));
        home.model().update_new_draft("Our project is Cedar");
        let draft = home.model().state().new_conversation_draft.clone();
        home.model().on_start_conversation(draft);
        let finished = poll_until(|| {
            first_thread(&home).is_some_and(|thread| thread.turns.len() == 1)
                && home.model().state().pending_questions().is_empty()
        })
        .await;
        assert!(finished);
        assert_eq!(*received.borrow(), [Some(fixture.clone())]);
        let id = first_thread(&home).unwrap().id;
        let saved = ThreadStore::new(&root).thread(id);
        assert_eq!(saved.and_then(|saved| saved.turns.first().map(|turn| turn.answer.clone())), Some("Cedar".into()));
        assert_eq!(home.model().state().sidebar_selection, Some(Selection::Thread { id }));
        let presented = Rc::new(Cell::new(false));
        let shown = presented.clone();
        home.set_on_open_conversation(move || shown.set(true));
        let selection = home.model().state().sidebar_selection.clone();
        home.open_home(selection);
        assert!(presented.get());
        assert_eq!(home.model().state().sidebar_selection, Some(Selection::Thread { id }));
        assert_eq!(home.model().state().conversation_targets.get(&id), Some(&fixture));
    });
}

#[test]
fn test_reopening_compact_workspace_refreshes_target_without_losing_draft() {
    main_actor(async {
        let directory = TempDir::new();
        let home = home_with(&store(directory.path()));
        let first = target("fixture.editor", 10, 20);
        let next = target("fixture.preview", 30, 40);
        home.prepare_conversation(Some(first));
        home.model().update_new_draft("Summarize this document");
        home.prepare_conversation(Some(next.clone()));
        assert_eq!(home.model().state().new_conversation_target, Some(next.clone()));
        home.prepare_conversation(None);
        assert_eq!(home.model().state().new_conversation_target, None);
        assert_eq!(home.model().state().new_conversation_draft, "Summarize this document");
        home.model().update_new_draft("");
        home.prepare_conversation(Some(next.clone()));
        assert_eq!(home.model().state().new_conversation_target, Some(next));
    });
}

#[test]
fn test_follow_ups_use_the_latest_open_without_retargeting_pending_input() {
    main_actor(async {
        let directory = TempDir::new();
        let home = home_with(&store(directory.path()));
        let first = target("fixture.editor", 10, 20);
        let next = target("fixture.preview", 30, 40);
        let captured_before_presentation = Rc::new(Cell::new(false));
        let delivered: Rc<RefCell<Vec<Delivery>>> = Rc::default();
        let presented = Rc::new(Cell::new(false));
        let shown = presented.clone();
        home.set_on_open_conversation(move || shown.set(true));
        let (captured, seen, capture_first) = (captured_before_presentation.clone(), presented.clone(), first.clone());
        home.set_capture_target(move || {
            captured.set(!seen.get());
            Some(capture_first.clone())
        });
        let record = delivered.clone();
        home.set_answer_provider(answers(move |input, target, _| {
            record.borrow_mut().push((input.thread_id, target));
            async { AgentFinish::Completed }
        }));
        home.open_home(None);
        home.model().update_new_draft("First question");
        let capture_next = next.clone();
        home.set_capture_target(move || Some(capture_next.clone()));
        home.open_home(Some(Selection::Settings));
        assert_eq!(home.model().state().new_conversation_target, Some(next.clone()));
        home.model().on_start_conversation("First question".into());
        home.prepare_conversation(Some(first.clone()));
        let first_finished =
            poll_until(|| delivered.borrow().len() == 1 && home.model().state().pending_questions().is_empty()).await;
        assert!(first_finished);
        assert!(captured_before_presentation.get());
        let id = delivered.borrow()[0].0;
        home.model().send(id, "Follow-up");
        let follow_up_finished = poll_until(|| delivered.borrow().len() == 2).await;
        assert!(follow_up_finished);
        let targets: Vec<Option<ScreenTargetHint>> =
            delivered.borrow().iter().map(|(_, target)| target.clone()).collect();
        assert_eq!(targets, [Some(next), Some(first)]);
        assert!(poll_until(|| home.model().state().pending_questions().is_empty()).await);
        home.set_capture_target(|| None);
        home.open_home(None);
        home.model().send(id, "Another follow-up");
        assert!(poll_until(|| delivered.borrow().len() == 3).await);
        assert_eq!(delivered.borrow()[2], (id, None));
    });
}

#[test]
fn test_closing_interrupted_task_preserves_input_and_never_executes_it() {
    main_actor(async {
        let directory = TempDir::new();
        let root = directory.path().to_path_buf();
        let store = store(&root);
        let id = Uuid::new_v4();
        store.begin_turn(id, "Rename these files", None, Uuid::new_v4(), None).unwrap();
        store.set_draft("A separate follow-up", id).unwrap();
        let home = home_with(&store);
        let dispatched = Rc::new(RefCell::new(0));
        home.set_answer_provider(recording_answers(&dispatched, AgentFinish::Completed));
        home.open_home(Some(Selection::Thread { id }));
        let loaded = poll_until(|| first_thread(&home).is_some_and(|thread| thread.pending_turn.is_some())).await;
        assert!(loaded);
        home.model().update(|state| state.streaming_answers.insert(id, "I renamed one file before stopping.".into()));
        home.model().on_resolve_interrupted(id);
        let reconciled = poll_until(|| first_thread(&home).is_some_and(|thread| thread.turns.len() == 1)).await;
        assert!(reconciled);
        let saved = ThreadStore::new(&root).thread(id).unwrap();
        assert!(saved.pending_turn.is_none());
        assert_eq!(saved.turns[0].question, "Rename these files");
        assert_eq!(saved.turns[0].answer, "I renamed one file before stopping.");
        assert_eq!(saved.turns[0].outcome, Some(TurnOutcome::Interrupted));
        assert_eq!(saved.draft, "A separate follow-up");
        assert_eq!(*dispatched.borrow(), 0);
    });
}

#[test]
fn test_home_restores_the_unsent_welcome_draft() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        store.set_welcome_draft("Help me think through a trip").unwrap();
        let home = home_with(&store);
        home.open_home(None);
        let loaded = poll_until(|| home.model().state().new_conversation_draft == "Help me think through a trip").await;
        let disk_draft = store.welcome_draft().unwrap();
        assert!(
            loaded,
            "Visible: {}, disk: {disk_draft}, error: {}",
            home.model().state().new_conversation_draft,
            home.model().state().storage_error.clone().unwrap_or_else(|| "none".into())
        );
        assert!(home.model().state().threads().is_empty());
    });
}

#[test]
fn test_saving_a_streamed_answer_keeps_one_visible_turn() {
    let mut thread = PerryThread::new(Uuid::new_v4());
    thread.turns = vec![Turn::new("First", "First answer", Vec::new(), Date::now())];
    let model = HomeModel::new();
    model.set_pending_question(
        thread.id,
        Some(PendingQuestion { text: "Second".into(), turn_index: 1, input_id: None }),
    );
    model.update(|state| state.streaming_answers.insert(thread.id, "Second answer".into()));
    let streamed = model.state().displayed_turns(&thread);
    let questions = |turns: &[Turn]| turns.iter().map(|turn| turn.question.clone()).collect::<Vec<_>>();
    let answers = |turns: &[Turn]| turns.iter().map(|turn| turn.answer.clone()).collect::<Vec<_>>();
    assert_eq!(questions(&streamed), ["First", "Second"]);
    assert_eq!(streamed.last().map(|turn| turn.answer.as_str()), Some("Second answer"));
    thread.turns.push(Turn::new("Second", "Second answer", Vec::new(), Date::now()));
    let saved = model.state().displayed_turns(&thread);
    assert_eq!(questions(&saved), questions(&streamed));
    assert_eq!(answers(&saved), answers(&streamed));
}
