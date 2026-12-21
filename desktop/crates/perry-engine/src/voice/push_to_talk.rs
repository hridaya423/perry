//! `App/PushToTalkController.swift`: the dictate shortcut's press and release.
//!
//! Key events arrive from the platform's `InputMonitor` with macOS key codes
//! and `NSEvent` modifier bits. When the platform's key stream ends while the
//! shortcut is held, which is what a disabled `CGEventTap` reported, the
//! shortcut is released once and the stream is opened again.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use perry_platform::input::{InputEvent, InputKind, InputMonitor, KeyEventKind};
use tokio::task::JoinHandle;

use crate::shortcuts::gesture::{Gesture, ModifierSet};

pub const MODIFIER_HOLD_GRACE: Duration = Duration::from_millis(180);
pub const CAPS_LOCK_DOUBLE_TAP: f64 = 0.35;
/// How often a refused key hook is tried again, as `KeyEventSource`'s `tapRetry`.
pub const SUBSCRIBE_RETRY: Duration = Duration::from_secs(2);
const CAPS_LOCK: u16 = 57;

#[derive(Default)]
struct State {
    pressed: bool,
    caps_key_down: bool,
    last_caps_tap: Option<f64>,
    last_flags: u64,
    modifier_hold_pending: bool,
    modifier_hold_chord: bool,
    modifier_hold_timer: Option<JoinHandle<()>>,
    capturing: bool,
    source: Option<JoinHandle<()>>,
}

struct Inner {
    gesture: RefCell<Gesture>,
    state: RefCell<State>,
    on_press: Box<dyn Fn()>,
    on_release: Box<dyn Fn()>,
    input: Option<Arc<dyn InputMonitor>>,
}

/// Runs on the main actor.
#[derive(Clone)]
pub struct PushToTalkController {
    inner: Rc<Inner>,
}

impl PushToTalkController {
    pub fn new(
        gesture: Gesture,
        input: Option<Arc<dyn InputMonitor>>,
        on_press: impl Fn() + 'static,
        on_release: impl Fn() + 'static,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                gesture: RefCell::new(gesture),
                state: RefCell::default(),
                on_press: Box::new(on_press),
                on_release: Box::new(on_release),
                input,
            }),
        }
    }

    pub fn gesture(&self) -> Gesture {
        *self.inner.gesture.borrow()
    }

    pub fn update(&self, gesture: Gesture) {
        if self.gesture() == gesture {
            return;
        }
        self.reset_capture_state();
        *self.inner.gesture.borrow_mut() = gesture;
    }

    /// `captureMode != nil`: whether key events are being observed.
    pub fn is_capturing(&self) -> bool {
        self.inner.state.borrow().capturing
    }

    pub fn start(&self) {
        if self.inner.state.borrow().source.is_some() {
            return;
        }
        self.inner.state.borrow_mut().capturing = true;
        let weak = Rc::downgrade(&self.inner);
        let task = tokio::task::spawn_local(async move {
            loop {
                let subscription = {
                    let Some(inner) = weak.upgrade() else { return };
                    inner.input.as_ref().map(|input| input.subscribe(InputKind::Keys))
                };
                let mut events = match subscription {
                    Some(Ok(events)) => events,
                    Some(Err(_)) => {
                        tokio::time::sleep(SUBSCRIBE_RETRY).await;
                        continue;
                    }
                    None => std::future::pending().await,
                };
                while let Some(event) = events.recv().await {
                    let Some(inner) = weak.upgrade() else { return };
                    if let InputEvent::Key(key) = event {
                        Self { inner }.handle_key(key);
                    }
                }
                let Some(inner) = weak.upgrade() else { return };
                Self { inner }.handle(0, 0.0, 0, false, false, true);
            }
        });
        self.inner.state.borrow_mut().source = Some(task);
    }

    pub fn stop(&self) {
        {
            let mut state = self.inner.state.borrow_mut();
            if let Some(source) = state.source.take() {
                source.abort();
            }
            state.capturing = false;
        }
        self.reset_capture_state();
    }

    fn handle_key(&self, key: perry_platform::input::KeyEvent) {
        if key.kind == KeyEventKind::FlagsChanged
            && key.key_code == CAPS_LOCK
            && self.gesture() == Gesture::DoubleTap(ModifierSet::CAPS_LOCK)
        {
            self.caps_lock_toggled(key.timestamp, key.modifiers);
            return;
        }
        self.handle(
            key.key_code,
            key.timestamp,
            key.modifiers,
            key.kind == KeyEventKind::Down,
            key.kind == KeyEventKind::Up,
            false,
        );
    }

    pub fn caps_lock_toggled(&self, timestamp: f64, flags: u64) {
        self.handle(CAPS_LOCK, timestamp, flags, true, false, false);
        self.handle(CAPS_LOCK, timestamp, flags, false, true, false);
    }

    /// `handle(keyCode:timestamp:flags:isKeyDown:isKeyUp:tapDisabled:)`.
    pub fn handle(
        &self,
        key_code: u16,
        timestamp: f64,
        flags: u64,
        is_key_down: bool,
        is_key_up: bool,
        tap_disabled: bool,
    ) {
        if tap_disabled {
            self.reset_capture_state();
            return;
        }
        self.inner.state.borrow_mut().last_flags = flags;
        match self.gesture() {
            Gesture::Chord(modifiers, chord_key) => {
                if key_code != chord_key {
                    return;
                }
                let pressed = self.inner.state.borrow().pressed;
                if is_key_down
                    && !pressed
                    && ModifierSet::from_event_flags(flags).without_side() == modifiers.without_side()
                {
                    self.inner.state.borrow_mut().pressed = true;
                    (self.inner.on_press)();
                } else if is_key_up && pressed {
                    self.release_if_needed();
                }
            }
            Gesture::DoubleTap(set) if set == ModifierSet::CAPS_LOCK => {
                if key_code != CAPS_LOCK {
                    return;
                }
                let (pressed, caps_key_down, last_tap) = {
                    let state = self.inner.state.borrow();
                    (state.pressed, state.caps_key_down, state.last_caps_tap)
                };
                if is_key_down && !caps_key_down {
                    self.inner.state.borrow_mut().caps_key_down = true;
                    if pressed {
                        self.release_if_needed();
                        self.inner.state.borrow_mut().last_caps_tap = None;
                    } else if let Some(last_tap) = last_tap
                        && timestamp - last_tap <= CAPS_LOCK_DOUBLE_TAP
                    {
                        {
                            let mut state = self.inner.state.borrow_mut();
                            state.last_caps_tap = None;
                            state.pressed = true;
                        }
                        (self.inner.on_press)();
                    } else {
                        self.inner.state.borrow_mut().last_caps_tap = Some(timestamp);
                    }
                } else if is_key_up {
                    self.inner.state.borrow_mut().caps_key_down = false;
                }
            }
            Gesture::Hold(_) => self.handle_modifier_hold(flags, is_key_down),
            Gesture::DoubleTap(_) => {}
        }
    }

    fn handle_modifier_hold(&self, flags: u64, is_key_down: bool) {
        if is_key_down {
            let mut state = self.inner.state.borrow_mut();
            if state.modifier_hold_pending {
                state.modifier_hold_pending = false;
                state.modifier_hold_chord = true;
                if let Some(timer) = state.modifier_hold_timer.take() {
                    timer.abort();
                }
            }
            return;
        }
        if self.hold_modifiers_held(flags) {
            let mut state = self.inner.state.borrow_mut();
            if state.pressed || state.modifier_hold_pending {
                return;
            }
            state.modifier_hold_pending = true;
            state.modifier_hold_chord = false;
            let weak = Rc::downgrade(&self.inner);
            state.modifier_hold_timer = Some(tokio::task::spawn_local(async move {
                tokio::time::sleep(MODIFIER_HOLD_GRACE).await;
                let Some(inner) = weak.upgrade() else { return };
                let controller = Self { inner };
                let commit = {
                    let mut state = controller.inner.state.borrow_mut();
                    state.modifier_hold_timer = None;
                    let commit = state.modifier_hold_pending
                        && !state.modifier_hold_chord
                        && !state.pressed
                        && controller.hold_modifiers_held(state.last_flags);
                    if commit {
                        state.modifier_hold_pending = false;
                        state.pressed = true;
                    }
                    commit
                };
                if commit {
                    (controller.inner.on_press)();
                }
            }));
        } else {
            {
                let mut state = self.inner.state.borrow_mut();
                state.modifier_hold_pending = false;
                state.modifier_hold_chord = false;
                if let Some(timer) = state.modifier_hold_timer.take() {
                    timer.abort();
                }
            }
            self.release_if_needed();
        }
    }

    fn hold_modifiers_held(&self, flags: u64) -> bool {
        match self.gesture() {
            Gesture::Hold(set) => ModifierSet::from_event_flags(flags) == set,
            _ => false,
        }
    }

    fn release_if_needed(&self) {
        {
            let mut state = self.inner.state.borrow_mut();
            if !state.pressed {
                return;
            }
            state.pressed = false;
            state.last_caps_tap = None;
        }
        (self.inner.on_release)();
    }

    fn reset_capture_state(&self) {
        let was_pressed = {
            let mut state = self.inner.state.borrow_mut();
            let was_pressed = state.pressed;
            state.pressed = false;
            state.caps_key_down = false;
            state.last_caps_tap = None;
            state.modifier_hold_pending = false;
            state.modifier_hold_chord = false;
            if let Some(timer) = state.modifier_hold_timer.take() {
                timer.abort();
            }
            was_pressed
        };
        if was_pressed {
            (self.inner.on_release)();
        }
    }
}
