mod home_support;

use home_support::{TempDir, home_with, main_actor, store};
use perry_brain::perrys::perry_store::Perry;
use perry_brain::thread_store::PerryThread;
use perry_contract::state::home::Selection;
use uuid::Uuid;

#[test]
fn test_perry_row_creates_its_thread_stamped_with_perry_id() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let home = home_with(&store);
        home.open_home(None);

        let thread_uuid = Uuid::new_v4();
        let perry = Perry::new("Tidy Desk", "tidy", perry_core::uuid_string(thread_uuid));
        home.model().on_perry_selected(perry.clone());
        home.join_all().await;

        let thread = store.thread(thread_uuid);
        assert_eq!(thread.as_ref().and_then(|thread| thread.perry_id.clone()), Some(perry_core::uuid_string(perry.id)));
        assert_eq!(thread.map(|thread| thread.title), Some("Tidy Desk".to_owned()));
        assert_eq!(home.model().state().sidebar_selection, Some(Selection::Thread { id: thread_uuid }));
    });
}

#[test]
fn test_perry_row_opens_existing_thread_without_rewriting_it() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let home = home_with(&store);
        home.open_home(None);

        let thread_uuid = Uuid::new_v4();
        let mut original = PerryThread::new(thread_uuid);
        original.title = "Original title".into();
        store.upsert(original).unwrap();
        let existing = store.begin_turn(thread_uuid, "earlier work", None, Uuid::new_v4(), None).unwrap();
        assert!(existing.pending_turn.is_some());

        let perry = Perry::new("Different name", "tidy", perry_core::uuid_string(thread_uuid));
        home.model().on_perry_selected(perry);
        home.join_all().await;

        let thread = store.thread(thread_uuid).unwrap();
        assert_eq!(thread.title, "Original title");
        assert_eq!(thread.pending_turn.map(|turn| turn.question), Some("earlier work".to_owned()));
        assert_eq!(home.model().state().sidebar_selection, Some(Selection::Thread { id: thread_uuid }));
    });
}

#[test]
fn test_perry_row_is_rejected_while_admission_closed() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let home = home_with(&store);
        home.open_home(None);

        home.close_admission();
        let thread_uuid = Uuid::new_v4();
        let perry = Perry::new("Tidy Desk", "tidy", perry_core::uuid_string(thread_uuid));
        home.model().on_perry_selected(perry);
        home.join_all().await;

        assert!(store.thread(thread_uuid).is_none());
        assert!(home.model().state().sidebar_selection.is_none());
        home.reopen_admission();
    });
}
