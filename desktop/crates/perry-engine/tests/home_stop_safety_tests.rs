mod home_support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use home_support::{TempDir, home_with, main_actor, poll_until, recording_answers, store};
use perry_brain::thread_store::PerryThread;
use perry_brain::tools::agent_loop::AgentFinish;
use uuid::Uuid;

#[test]
fn test_a_run_stopped_before_dispatch_is_never_seen_waiting_without_its_question() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let mut thread = PerryThread::new(Uuid::new_v4());
        thread.draft = "Keep this request".into();
        let thread = store.upsert(thread).unwrap();
        let home = home_with(&store);
        home.model().set_threads(vec![thread.clone()]);
        let dispatched = Rc::new(RefCell::new(0));
        home.set_answer_provider(recording_answers(&dispatched, AgentFinish::Completed));
        let stuck_states = Rc::new(Cell::new(0));
        let (observed, counted) = (home.model().clone(), stuck_states.clone());
        home.model().set_on_change(move || {
            let state = observed.state();
            if state.pending_questions().is_empty() && !state.stopping_threads.is_empty() {
                counted.set(counted.get() + 1);
            }
        });

        home.model().send(thread.id, &thread.draft);
        home.model().on_stop(thread.id);
        assert!(poll_until(|| home.model().state().pending_questions().is_empty()).await);
        home.join_all().await;

        assert_eq!(stuck_states.get(), 0, "a stopped thread must not stay stopping once its question is gone");
        assert_eq!(*dispatched.borrow(), 0, "a stopped run must never reach the provider");
        assert_eq!(home.model().state().draft(&thread), "Keep this request");
        assert!(store.thread(thread.id).is_some_and(|saved| saved.turns.is_empty()));
    });
}

#[test]
fn test_a_run_stopped_while_answering_is_never_seen_idle_and_stopping() {
    main_actor(async {
        let directory = TempDir::new();
        let store = store(directory.path());
        let thread = store.upsert(PerryThread::new(Uuid::new_v4())).unwrap();
        let home = home_with(&store);
        home.model().set_threads(vec![thread.clone()]);
        let entered = Rc::new(Cell::new(false));
        let released = Rc::new(Cell::new(false));
        let (flag, gate) = (entered.clone(), released.clone());
        home.set_answer_provider(home_support::answers(move |_, _, _| {
            let (flag, gate) = (flag.clone(), gate.clone());
            async move {
                flag.set(true);
                while !gate.get() {
                    home_support::sleep_ms(5).await;
                }
                AgentFinish::Interrupted
            }
        }));
        let stuck_states = Rc::new(Cell::new(0));
        let (observed, counted) = (home.model().clone(), stuck_states.clone());
        home.model().set_on_change(move || {
            let state = observed.state();
            if state.pending_questions().is_empty() && !state.stopping_threads.is_empty() {
                counted.set(counted.get() + 1);
            }
        });

        home.model().send(thread.id, "Answer this");
        assert!(poll_until(|| entered.get()).await);
        home.model().on_stop(thread.id);
        assert!(home.model().state().stopping_threads.contains(&thread.id));
        released.set(true);
        assert!(poll_until(|| home.model().state().pending_questions().is_empty()).await);
        home.join_all().await;

        assert_eq!(stuck_states.get(), 0, "a thread stopped during its answer was idle and still stopping");
    });
}
