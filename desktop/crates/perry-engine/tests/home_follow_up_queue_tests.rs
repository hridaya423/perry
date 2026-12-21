use std::cell::{Cell, RefCell};
use std::rc::Rc;

use perry_brain::thread_store::{PendingTurn, PerryThread, WaitingInput};
use perry_brain::tools::agent_loop::AgentFinish;
use perry_contract::state::home::{PendingQuestion, QueuedFollowUp};
use perry_core::date::Date;
use perry_engine::home::model::{HomeModel, action_label};
use uuid::Uuid;

struct Fixture {
    model: HomeModel,
    thread: Uuid,
    sent: Rc<RefCell<Vec<String>>>,
    stopped: Rc<RefCell<Vec<Uuid>>>,
    accepting: Rc<Cell<bool>>,
    staged: Rc<RefCell<Vec<WaitingInput>>>,
    removed: Rc<RefCell<Vec<Uuid>>>,
    sent_ids: Rc<RefCell<Vec<Option<Uuid>>>>,
}

fn pending(text: &str) -> PendingQuestion {
    PendingQuestion { text: text.into(), turn_index: 0, input_id: None }
}

impl Fixture {
    fn new() -> Self {
        let model = HomeModel::new();
        let thread = Uuid::new_v4();
        let fixture = Self {
            model: model.clone(),
            thread,
            sent: Rc::default(),
            stopped: Rc::default(),
            accepting: Rc::new(Cell::new(true)),
            staged: Rc::default(),
            removed: Rc::default(),
            sent_ids: Rc::default(),
        };
        model.set_threads(vec![PerryThread::new(thread)]);
        let staged = fixture.staged.clone();
        model.set_on_queue_follow_up(move |(_, input)| staged.borrow_mut().push(input));
        let removed = fixture.removed.clone();
        model.set_on_remove_waiting_input(move |(_, id)| removed.borrow_mut().push(id));
        let (accepting, sent, sent_ids, sending) =
            (fixture.accepting.clone(), fixture.sent.clone(), fixture.sent_ids.clone(), model.clone());
        model.set_on_send(move |(_, text, id)| {
            if !accepting.get() {
                return false;
            }
            sent.borrow_mut().push(text.clone());
            sent_ids.borrow_mut().push(id);
            sending.set_pending_question(thread, Some(pending(&text)));
            true
        });
        let stopped = fixture.stopped.clone();
        model.set_on_stop(move |id| stopped.borrow_mut().push(id));
        fixture
    }

    fn finish(&self, outcome: AgentFinish) {
        self.model.turn_ended(self.thread, &outcome);
        self.model.set_pending_question(self.thread, None);
    }

    fn send(&self, text: &str) {
        self.model.send(self.thread, text);
    }

    fn sent(&self) -> Vec<String> {
        self.sent.borrow().clone()
    }

    fn queued(&self) -> Option<Vec<QueuedFollowUp>> {
        self.model.state().queued_follow_ups.get(&self.thread).cloned()
    }

    fn queued_texts(&self) -> Option<Vec<String>> {
        self.queued().map(|queue| queue.into_iter().map(|item| item.text).collect())
    }

    fn paused(&self) -> bool {
        self.model.state().paused_queues.contains(&self.thread)
    }
}

#[test]
fn test_idle_send_goes_straight_through() {
    let f = Fixture::new();
    f.send("first ");
    assert_eq!(f.sent(), ["first "]);
    assert!(f.queued().is_none());
}

#[test]
fn test_follow_up_while_working_waits_and_sends_when_the_turn_completes() {
    let f = Fixture::new();
    f.send("first");
    f.model.draft_changed(f.thread, "second");
    f.send("second");
    assert_eq!(f.sent(), ["first"]);
    assert_eq!(f.queued_texts(), Some(vec!["second".to_owned()]));
    assert_eq!(f.model.state().drafts.get(&f.thread).map(String::as_str), Some(""));
    f.finish(AgentFinish::Completed);
    assert_eq!(f.sent(), ["first", "second"]);
    assert!(f.queued().is_none());
}

#[test]
fn test_return_on_the_message_already_being_answered_clears_it_without_queueing_a_copy() {
    let f = Fixture::new();
    f.model.draft_changed(f.thread, "first");
    f.send("first");
    f.send(" first ");
    assert_eq!(f.sent(), ["first"]);
    assert!(f.queued().is_none());
    assert_eq!(f.model.state().drafts.get(&f.thread).map(String::as_str), Some(""));
}

#[test]
fn test_queue_waits_for_the_worker_to_finish_too() {
    let f = Fixture::new();
    f.send("first");
    f.model.set_working_threads([f.thread].into());
    f.send("second");
    f.finish(AgentFinish::Completed);
    assert_eq!(f.sent(), ["first"]);
    f.model.set_working_threads(Default::default());
    assert_eq!(f.sent(), ["first", "second"]);
}

#[test]
fn test_queued_messages_go_one_at_a_time_in_order() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    f.send("third");
    f.finish(AgentFinish::Completed);
    assert_eq!(f.sent(), ["first", "second"]);
    f.finish(AgentFinish::Completed);
    assert_eq!(f.sent(), ["first", "second", "third"]);
}

#[test]
fn test_stop_pauses_the_queue_until_the_user_sends_it() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    f.model.stop(f.thread);
    assert_eq!(*f.stopped.borrow(), [f.thread]);
    f.finish(AgentFinish::Interrupted);
    assert_eq!(f.sent(), ["first"]);
    assert!(f.paused());
    let queued = f.queued().unwrap()[0].clone();
    f.model.send_queued_now(f.thread, queued.id);
    assert_eq!(f.sent(), ["first", "second"]);
    assert!(!f.paused());
}

#[test]
fn test_a_failed_turn_pauses_the_queue() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    f.finish(AgentFinish::Failed("no network".into()));
    assert_eq!(f.sent(), ["first"]);
    assert!(f.paused());
}

#[test]
fn test_send_now_stops_the_current_turn_and_sends_when_it_ends() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    f.send("third");
    let third = f.queued().unwrap().last().cloned().unwrap();
    f.model.send_queued_now(f.thread, third.id);
    assert_eq!(*f.stopped.borrow(), [f.thread]);
    f.finish(AgentFinish::Interrupted);
    assert_eq!(f.sent(), ["first", "third"]);
    assert_eq!(f.queued_texts(), Some(vec!["second".to_owned()]));
}

#[test]
fn test_removing_the_last_queued_message_clears_the_pause() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    f.model.stop(f.thread);
    f.finish(AgentFinish::Interrupted);
    let queued = f.queued().unwrap()[0].clone();
    f.model.remove_queued(f.thread, queued.id);
    assert!(f.queued().is_none());
    assert!(!f.paused());
}

#[test]
fn test_a_new_message_after_a_stop_is_sent_rather_than_queued_behind_the_pause() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    f.model.stop(f.thread);
    f.finish(AgentFinish::Interrupted);
    f.send("different");
    assert_eq!(f.sent(), ["first", "different"]);
    assert_eq!(f.queued_texts(), Some(vec!["second".to_owned()]));
}

#[test]
fn test_a_rejected_send_keeps_the_message_queued() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    f.accepting.set(false);
    f.finish(AgentFinish::Completed);
    assert_eq!(f.sent(), ["first"]);
    assert_eq!(f.queued_texts(), Some(vec!["second".to_owned()]));
    f.accepting.set(true);
    f.model.send_queued_follow_ups();
    assert_eq!(f.sent(), ["first", "second"]);
    assert!(f.queued().is_none());
}

#[test]
fn test_queued_work_is_dropped_when_the_thread_no_longer_exists() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    f.model.set_threads(Vec::new());
    f.finish(AgentFinish::Completed);
    assert_eq!(f.sent(), ["first"]);
    assert!(f.queued().is_none());
}

fn busy_thread(id: Uuid) -> PerryThread {
    let mut thread = PerryThread::new(id);
    thread.pending_turn = Some(PendingTurn { id: Uuid::new_v4(), question: "first".into(), started_at: Date::now() });
    thread
}

#[test]
fn test_queue_drains_when_the_pending_turn_clears_from_the_thread_list() {
    let f = Fixture::new();
    f.model.set_threads(vec![busy_thread(f.thread)]);
    f.send("first");
    f.send("second");
    f.finish(AgentFinish::Completed);
    assert_eq!(f.sent(), ["first"]);
    f.model.set_threads(vec![PerryThread::new(f.thread)]);
    assert_eq!(f.sent(), ["first", "second"]);
}

#[test]
fn test_send_now_does_not_leave_a_lingering_flag_when_the_stop_never_ends_a_turn() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    f.send("third");
    let third = f.queued().unwrap().last().cloned().unwrap();
    f.model.send_queued_now(f.thread, third.id);
    f.model.set_pending_question(f.thread, None);
    assert_eq!(f.sent(), ["first", "third"]);
    f.finish(AgentFinish::Interrupted);
    assert!(f.paused());
    assert_eq!(f.sent(), ["first", "third"]);
}

#[test]
fn test_an_interrupted_thread_does_not_receive_queued_work() {
    let f = Fixture::new();
    f.model.set_threads(vec![busy_thread(f.thread)]);
    f.model.set_pending_question(f.thread, Some(pending("first")));
    f.send("second");
    f.model.set_pending_question(f.thread, None);
    assert!(f.sent().is_empty());
}

#[test]
fn test_queuing_stages_the_trimmed_text_with_the_queued_rows_id() {
    let f = Fixture::new();
    f.send("first");
    f.send("  second  ");
    f.send("third");
    let queued = f.queued().unwrap();
    let staged = f.staged.borrow();
    assert_eq!(
        staged.iter().map(|input| input.id).collect::<Vec<_>>(),
        queued.iter().map(|item| item.id).collect::<Vec<_>>()
    );
    assert_eq!(staged.iter().map(|input| input.text.as_str()).collect::<Vec<_>>(), ["second", "third"]);
}

#[test]
fn test_idle_send_and_the_in_flight_duplicate_stage_nothing() {
    let f = Fixture::new();
    f.send("first");
    f.send("first");
    assert!(f.staged.borrow().is_empty());
    assert_eq!(*f.sent_ids.borrow(), [None]);
}

#[test]
fn test_draining_sends_the_queued_rows_id() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    let queued = f.queued().unwrap()[0].clone();
    f.finish(AgentFinish::Completed);
    assert_eq!(*f.sent_ids.borrow(), [None, Some(queued.id)]);
}

#[test]
fn test_send_now_sends_that_rows_id() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    f.send("third");
    let third = f.queued().unwrap().last().cloned().unwrap();
    f.model.send_queued_now(f.thread, third.id);
    f.finish(AgentFinish::Interrupted);
    assert_eq!(f.sent_ids.borrow().last().copied().flatten(), Some(third.id));
    assert!(f.removed.borrow().is_empty());
}

#[test]
fn test_removing_a_queued_row_removes_its_staged_input_once() {
    let f = Fixture::new();
    f.send("first");
    f.send("second");
    let queued = f.queued().unwrap()[0].clone();
    f.model.remove_queued(f.thread, queued.id);
    f.model.remove_queued(f.thread, queued.id);
    assert_eq!(*f.removed.borrow(), [queued.id]);
}

#[test]
fn test_queue_buttons_name_the_message_they_affect() {
    assert_eq!(action_label("Send now", "Add the totals"), "Send now: Add the totals");
    assert_eq!(
        action_label("Remove", "Please summarise the last three meetings for Priya"),
        "Remove: Please summarise the last three meetings…"
    );
    assert_eq!(action_label("Remove", &"x".repeat(100)), format!("Remove: {}…", "x".repeat(60)));
}
