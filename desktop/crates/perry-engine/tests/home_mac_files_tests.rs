mod home_support;

use std::cell::RefCell;
use std::rc::Rc;

use home_support::{TempDir, home_with, main_actor, poll_until, recording_answers, store};
use perry_brain::thread_store::TurnOutcome;
use perry_brain::tools::agent_loop::AgentFinish;
use perry_contract::state::home::Selection;
use uuid::Uuid;

const THREAD_ID: &str = "6F9619FF-8B86-D011-B42D-00C04FC964FF";
const INPUT_ID: &str = "1B4E28BA-2FA1-11D2-883F-0016D3CCA427";

const MAC_THREAD: &str = r#"{
  "conversation" : {
    "createdAt" : "2026-11-01T09:00:00Z",
    "draft" : "Half-written follow-up",
    "id" : "6F9619FF-8B86-D011-B42D-00C04FC964FF",
    "title" : "Rename the report",
    "turns" : [
      {
        "answer" : "I renamed it to Q3 Report.",
        "at" : "2026-11-01T09:00:05Z",
        "elementLabels" : [
          "Save"
        ],
        "outcome" : "completed",
        "question" : "Rename the report"
      }
    ],
    "updatedAt" : "2026-11-01T09:00:05Z",
    "waitingInputs" : [
      {
        "id" : "1B4E28BA-2FA1-11D2-883F-0016D3CCA427",
        "receivedAt" : "2026-11-01T09:01:00Z",
        "text" : "Also add the date"
      }
    ]
  },
  "schemaVersion" : 2
}"#;

const MAC_WELCOME_DRAFT: &str = "Draft I left on the welcome page";

#[test]
fn test_thread_and_draft_files_written_by_the_mac_app_load_unchanged() {
    main_actor(async {
        let directory = TempDir::new();
        let thread_file = directory.path().join(format!("{THREAD_ID}.json"));
        let welcome_file = directory.path().join("welcome.draft");
        std::fs::write(&thread_file, MAC_THREAD).unwrap();
        std::fs::write(&welcome_file, MAC_WELCOME_DRAFT).unwrap();
        let id = Uuid::parse_str(THREAD_ID).unwrap();

        let threads = store(directory.path());
        let home = home_with(&threads);
        let dispatched = Rc::new(RefCell::new(0));
        home.set_answer_provider(recording_answers(&dispatched, AgentFinish::Completed));
        home.open_home(Some(Selection::Thread { id }));
        assert!(poll_until(|| home.model().state().thread(id).is_some()).await);
        home.join_all().await;

        let state = home.model().state();
        let thread = state.thread(id).unwrap();
        assert_eq!(thread.title, "Rename the report");
        assert_eq!(thread.draft, "Half-written follow-up");
        assert_eq!(thread.turns.len(), 1);
        assert_eq!(thread.turns[0].answer, "I renamed it to Q3 Report.");
        assert_eq!(thread.turns[0].outcome, Some(TurnOutcome::Completed));
        assert_eq!(thread.turns[0].element_labels, ["Save"]);
        let waiting = thread.waiting_inputs.clone().unwrap_or_default();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].id, Uuid::parse_str(INPUT_ID).unwrap());
        assert_eq!(waiting[0].text, "Also add the date");
        assert!(thread.pending_turn.is_none());
        assert_eq!(state.draft(thread), "Half-written follow-up");
        assert_eq!(state.new_conversation_draft, MAC_WELCOME_DRAFT);
        assert!(state.pending_questions().is_empty());
        drop(state);

        assert_eq!(*dispatched.borrow(), 0, "loading must not start the waiting message");
        assert_eq!(std::fs::read_to_string(&thread_file).unwrap(), MAC_THREAD, "loading must not rewrite the thread");
        assert_eq!(std::fs::read_to_string(&welcome_file).unwrap(), MAC_WELCOME_DRAFT);
        assert!(threads.read_issues().is_empty());
    });
}

#[test]
fn a_thread_file_from_a_newer_mac_keeps_its_bytes_after_loading() {
    main_actor(async {
        let directory = TempDir::new();
        let thread_file = directory.path().join(format!("{THREAD_ID}.json"));
        let newer: String = MAC_THREAD
            .replacen(r#""draft""#, r#""pinnedByNewerMac" : true, "draft""#, 1)
            .lines()
            .map(str::trim)
            .collect();
        std::fs::write(&thread_file, &newer).unwrap();
        let id = Uuid::parse_str(THREAD_ID).unwrap();

        let threads = store(directory.path());
        let home = home_with(&threads);
        let dispatched = Rc::new(RefCell::new(0));
        home.set_answer_provider(recording_answers(&dispatched, AgentFinish::Completed));
        home.open_home(Some(Selection::Thread { id }));
        assert!(poll_until(|| home.model().state().thread(id).is_some()).await);
        home.join_all().await;

        assert_eq!(home.model().state().thread(id).unwrap().title, "Rename the report");
        assert_eq!(*dispatched.borrow(), 0);
        assert_eq!(std::fs::read_to_string(&thread_file).unwrap(), newer, "loading must not rewrite the thread");
    });
}
