use std::cell::Cell;
use std::rc::Rc;

use perry_engine::talk::context::{TalkContextKey, TalkContextStore};
use uuid::Uuid;

const KEY: TalkContextKey = TalkContextKey { process_id: 7, window_id: 9 };

fn clock(start: f64) -> (Rc<Cell<f64>>, Box<dyn Fn() -> f64>) {
    let now = Rc::new(Cell::new(start));
    let reading = now.clone();
    (now, Box::new(move || reading.get()))
}

#[test]
fn test_thread_persists_within_ttl() {
    let (now, read) = clock(1000.0);
    let mut store = TalkContextStore::new(read, 600.0);
    let thread = Uuid::new_v4();
    store.record(KEY, thread);
    now.set(now.get() + 120.0);
    assert_eq!(store.thread(KEY), Some(thread));
}

#[test]
fn test_thread_expires_after_ttl() {
    let (now, read) = clock(1000.0);
    let mut store = TalkContextStore::new(read, 600.0);
    store.record(KEY, Uuid::new_v4());
    now.set(now.get() + 601.0);
    assert_eq!(store.thread(KEY), None);
}

#[test]
fn test_read_refreshes_ttl() {
    let (now, read) = clock(1000.0);
    let mut store = TalkContextStore::new(read, 600.0);
    let thread = Uuid::new_v4();
    store.record(KEY, thread);
    now.set(now.get() + 550.0);
    assert_eq!(store.thread(KEY), Some(thread));
    now.set(now.get() + 550.0);
    assert_eq!(store.thread(KEY), Some(thread));
}

#[test]
fn test_reset_phrase_clears_context() {
    let mut store = TalkContextStore::default();
    store.record(KEY, Uuid::new_v4());
    assert!(TalkContextStore::is_reset_phrase("new topic: tell me about that"));
    store.reset(KEY);
    assert_eq!(store.thread(KEY), None);
}

#[test]
fn test_keys_are_independent() {
    let mut store = TalkContextStore::default();
    let other = TalkContextKey { process_id: 8, window_id: 9 };
    let thread = Uuid::new_v4();
    store.record(KEY, thread);
    assert_eq!(store.thread(other), None);
    assert_eq!(store.thread(KEY), Some(thread));
}
