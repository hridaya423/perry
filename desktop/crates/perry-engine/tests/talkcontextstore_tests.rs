mod home_support;

use home_support::main_actor;
use perry_brain::thread_store::PerryThread;
use perry_engine::home::controller::HomeController;
use perry_engine::talk::context::TalkContextKey;

const KEY: TalkContextKey = TalkContextKey { process_id: 7, window_id: 9 };

#[test]
fn test_accept_input_reuses_window_thread() {
    main_actor(async {
        let home = HomeController::new();
        let first = home.accept_input("what is this", None, Some(KEY), None);
        home.model().set_threads(vec![PerryThread::new(first.thread_id)]);
        let follow_up = home.accept_input("and that one", None, Some(KEY), None);
        assert_eq!(first.thread_id, follow_up.thread_id);
    });
}

#[test]
fn test_accept_input_separates_windows() {
    main_actor(async {
        let home = HomeController::new();
        let editor_key = TalkContextKey { process_id: 7, window_id: 9 };
        let browser_key = TalkContextKey { process_id: 8, window_id: 4 };
        let editor = home.accept_input("what is this", None, Some(editor_key), None);
        let browser = home.accept_input("what is this", None, Some(browser_key), None);
        assert_ne!(editor.thread_id, browser.thread_id);
    });
}

#[test]
fn test_accept_input_reset_phrase_starts_fresh_for_window() {
    main_actor(async {
        let home = HomeController::new();
        let first = home.accept_input("what is this", None, Some(KEY), None);
        let fresh = home.accept_input("new topic — what's that", None, Some(KEY), None);
        assert_ne!(first.thread_id, fresh.thread_id);
    });
}

#[test]
fn test_accept_input_drops_mapped_thread_that_no_longer_exists() {
    main_actor(async {
        let home = HomeController::new();
        let first = home.accept_input("what is this", None, Some(KEY), None);
        let remaining: Vec<PerryThread> = home
            .model()
            .state()
            .threads()
            .iter()
            .filter(|thread| thread.id != first.thread_id)
            .map(|thread| (**thread).clone())
            .collect();
        home.model().set_threads(remaining);
        let next = home.accept_input("and this", None, Some(KEY), None);
        assert_ne!(first.thread_id, next.thread_id);
    });
}
