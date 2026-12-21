use std::thread;

use perry_contract::bridge::DispatchError;
use perry_contract::event::ShellEvent;
use perry_engine::executor::{MainActor, mailbox, run};
use perry_platform::geometry::Point;
use proptest::prelude::*;

fn pointer(x: f64) -> ShellEvent {
    ShellEvent::PointerMoved { screen: None, point: Point { x, y: 0.0 } }
}

fn circle(x: f64, y: f64) -> ShellEvent {
    ShellEvent::CircleMove { point: Point { x, y } }
}

#[test]
fn test_events_arrive_in_the_order_they_were_posted() {
    let (mailbox, mut inbox) = mailbox();
    mailbox.post(ShellEvent::TalkKeyDown).unwrap();
    mailbox.post(ShellEvent::TalkHoldCommitted).unwrap();
    mailbox.post(ShellEvent::TalkKeyUp).unwrap();
    assert_eq!(inbox.try_next(), Some(ShellEvent::TalkKeyDown));
    assert_eq!(inbox.try_next(), Some(ShellEvent::TalkHoldCommitted));
    assert_eq!(inbox.try_next(), Some(ShellEvent::TalkKeyUp));
    assert_eq!(inbox.try_next(), None);
}

#[test]
fn test_each_sender_keeps_its_order_across_threads() {
    let (mailbox, mut inbox) = mailbox();
    let senders: Vec<_> = (0..4)
        .map(|sender| {
            let mailbox = mailbox.clone();
            thread::spawn(move || {
                for sequence in 0..500 {
                    mailbox.post(circle(f64::from(sender), f64::from(sequence))).unwrap();
                }
            })
        })
        .collect();
    drop(mailbox);
    let received = MainActor::new().unwrap().block_on(async move {
        let mut received = Vec::new();
        while let Some(event) = inbox.next().await {
            received.push(event);
        }
        received
    });
    for sender in senders {
        sender.join().unwrap();
    }
    assert_eq!(received.len(), 2000);
    let mut last = [-1.0; 4];
    for event in received {
        let ShellEvent::CircleMove { point } = event else { panic!("unexpected {event:?}") };
        let sender = point.x as usize;
        assert!(point.y > last[sender], "sender {sender} went from {} to {}", last[sender], point.y);
        last[sender] = point.y;
    }
}

#[test]
fn test_a_waiting_pointer_move_takes_the_newest_coordinates_and_keeps_its_place() {
    let (mailbox, mut inbox) = mailbox();
    mailbox.post(pointer(1.0)).unwrap();
    mailbox.post(ShellEvent::Escape).unwrap();
    mailbox.post(pointer(2.0)).unwrap();
    mailbox.post(pointer(3.0)).unwrap();
    assert_eq!(inbox.try_next(), Some(pointer(3.0)));
    mailbox.post(pointer(4.0)).unwrap();
    assert_eq!(inbox.try_next(), Some(ShellEvent::Escape));
    assert_eq!(inbox.try_next(), Some(pointer(4.0)));
    assert_eq!(inbox.try_next(), None);
}

#[test]
fn test_the_inbox_ends_after_the_last_mailbox_is_dropped_and_the_queue_drains() {
    let (mailbox, mut inbox) = mailbox();
    mailbox.post(ShellEvent::Escape).unwrap();
    let late = mailbox.clone();
    drop(mailbox);
    let poster = thread::spawn(move || {
        thread::sleep(std::time::Duration::from_millis(20));
        late.post(ShellEvent::ToggleNotch).unwrap();
    });
    let received = MainActor::new().unwrap().block_on(async move {
        let mut received = Vec::new();
        while let Some(event) = inbox.next().await {
            received.push(event);
        }
        received
    });
    poster.join().unwrap();
    assert_eq!(received, [ShellEvent::Escape, ShellEvent::ToggleNotch]);
}

#[test]
fn test_posting_after_the_engine_stops_fails() {
    let (mailbox, inbox) = mailbox();
    drop(inbox);
    assert_eq!(mailbox.post(ShellEvent::Escape), Err(DispatchError::EngineStopped));
}

#[test]
fn test_each_event_is_handled_to_completion_before_the_next() {
    let (mailbox, inbox) = mailbox();
    for x in 0..3 {
        mailbox.post(circle(f64::from(x), 0.0)).unwrap();
    }
    drop(mailbox);
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let actor = MainActor::new().unwrap();
    let handled = log.clone();
    actor.block_on(run(inbox, move |event| {
        let ShellEvent::CircleMove { point } = event else { return };
        handled.borrow_mut().push(format!("start {}", point.x));
        let spawned = handled.clone();
        tokio::task::spawn_local(async move { spawned.borrow_mut().push(format!("async {}", point.x)) });
        handled.borrow_mut().push(format!("end {}", point.x));
    }));
    let log = log.borrow();
    for x in 0..3 {
        let start = log.iter().position(|line| *line == format!("start {x}")).unwrap();
        assert_eq!(log[start + 1], format!("end {x}"));
    }
    assert_eq!(log.iter().filter(|line| line.starts_with("async")).count(), 3);
}

#[derive(Debug, Clone)]
enum Op {
    Pointer(u8),
    Other(u8),
    Take,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![any::<u8>().prop_map(Op::Pointer), any::<u8>().prop_map(Op::Other), Just(Op::Take)]
}

proptest! {
    #[test]
    fn mailbox_matches_its_model(ops in proptest::collection::vec(op(), 0..200)) {
        let (mailbox, mut inbox) = mailbox();
        let mut model: Vec<ShellEvent> = Vec::new();
        for op in ops {
            match op {
                Op::Pointer(x) => {
                    let event = pointer(f64::from(x));
                    mailbox.post(event.clone()).unwrap();
                    match model.iter_mut().find(|queued| matches!(queued, ShellEvent::PointerMoved { .. })) {
                        Some(queued) => *queued = event,
                        None => model.push(event),
                    }
                }
                Op::Other(x) => {
                    let event = circle(f64::from(x), 0.0);
                    mailbox.post(event.clone()).unwrap();
                    model.push(event);
                }
                Op::Take => {
                    let expected = (!model.is_empty()).then(|| model.remove(0));
                    prop_assert_eq!(inbox.try_next(), expected);
                }
            }
        }
        for expected in model {
            prop_assert_eq!(inbox.try_next(), Some(expected));
        }
        prop_assert_eq!(inbox.try_next(), None);
    }
}
