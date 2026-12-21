#![allow(dead_code)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use perry_engine::executor::MainActor;
use perry_engine::shortcuts::gesture::ModifierSet;
use perry_engine::shortcuts::modifier_hold::{HoldCallbacks, ModifierHoldMonitor};
use perry_platform::geometry::Point;
use perry_platform::input::{
    InputEvent, InputKind, InputMonitor, KeyEvent, KeyEventKind, PointerEvent, PointerEventKind,
};
use perry_platform::service::{Events, ServiceError, ServiceResult};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CallLog {
    pub starts: usize,
    pub commits: usize,
    pub ends: usize,
    pub cancels: usize,
    pub taps: usize,
    pub composers: usize,
}

#[derive(Clone, Default)]
pub struct SharedLog(Rc<RefCell<CallLog>>);

impl SharedLog {
    pub fn get(&self) -> CallLog {
        *self.0.borrow()
    }

    pub fn callbacks(&self) -> HoldCallbacks {
        let log = |edit: fn(&mut CallLog)| {
            let shared = self.0.clone();
            Box::new(move || edit(&mut shared.borrow_mut())) as Box<dyn Fn()>
        };
        HoldCallbacks {
            on_hold_start: log(|log| log.starts += 1),
            on_hold_commit: log(|log| log.commits += 1),
            on_hold_end: log(|log| log.ends += 1),
            on_hold_cancel: log(|log| log.cancels += 1),
            on_hold_tap: log(|log| log.taps += 1),
            on_composer: log(|log| log.composers += 1),
        }
    }
}

pub fn control_option() -> ModifierSet {
    ModifierSet::of(&[ModifierSet::CONTROL, ModifierSet::OPTION])
}

pub fn monitor(commit_delay: f64, talk_hold: ModifierSet) -> (ModifierHoldMonitor, SharedLog) {
    monitor_with(commit_delay, talk_hold, ModifierSet::CONTROL)
}

pub fn monitor_with(
    commit_delay: f64,
    talk_hold: ModifierSet,
    type_tap: ModifierSet,
) -> (ModifierHoldMonitor, SharedLog) {
    let log = SharedLog::default();
    let monitor = ModifierHoldMonitor::new(commit_delay, move || talk_hold, move || type_tap, log.callbacks());
    (monitor, log)
}

pub fn run(test: impl std::future::Future<Output = ()>) {
    MainActor::new().unwrap().block_on(test);
}

pub async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

pub fn key(kind: KeyEventKind, key_code: u16, modifiers: u64, timestamp: f64) -> InputEvent {
    InputEvent::Key(KeyEvent { kind, key_code, modifiers, is_repeat: false, timestamp })
}

pub fn flags(modifiers: u64, timestamp: f64) -> InputEvent {
    key(KeyEventKind::FlagsChanged, 0, modifiers, timestamp)
}

pub fn pointer(kind: PointerEventKind, x: f64, y: f64, modifiers: u64) -> InputEvent {
    InputEvent::Pointer(PointerEvent {
        kind,
        location: Point { x, y },
        modifiers,
        click_count: 1,
        timestamp: 0.0,
        on_own_window: false,
    })
}

/// An input hook whose streams a test can end, the way a system removes a
/// hook that took too long; it can also refuse to start.
#[derive(Default)]
pub struct EndableInput {
    senders: Mutex<Vec<(InputKind, UnboundedSender<InputEvent>)>>,
    pub refuse: Mutex<bool>,
    pub capturing: Mutex<Vec<bool>>,
    pub subscriptions: Mutex<usize>,
}

impl EndableInput {
    pub fn send(&self, event: InputEvent) {
        let kind = match event {
            InputEvent::Key(_) => InputKind::Keys,
            InputEvent::Pointer(_) => InputKind::Pointer,
        };
        self.senders.lock().unwrap().retain(|(candidate, sender)| *candidate != kind || sender.send(event).is_ok());
    }

    pub fn end_streams(&self) {
        self.senders.lock().unwrap().clear();
    }

    pub fn capturing(&self) -> Vec<bool> {
        self.capturing.lock().unwrap().clone()
    }
}

impl InputMonitor for EndableInput {
    fn subscribe(&self, kind: InputKind) -> ServiceResult<Events<InputEvent>> {
        if *self.refuse.lock().unwrap() {
            return Err(ServiceError::Denied("no input hook".into()));
        }
        *self.subscriptions.lock().unwrap() += 1;
        let (sender, receiver) = unbounded_channel();
        self.senders.lock().unwrap().push((kind, sender));
        Ok(receiver)
    }

    fn pointer_location(&self) -> Option<Point> {
        None
    }

    fn capture_keys(&self, capture: bool) -> ServiceResult<()> {
        self.capturing.lock().unwrap().push(capture);
        Ok(())
    }
}

pub fn shared_input() -> Arc<EndableInput> {
    Arc::new(EndableInput::default())
}
