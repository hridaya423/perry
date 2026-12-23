//! `ModifierHoldMonitor`: hold-to-talk (the talk role's modifier hold) and
//! the type role's double-tap, as a state machine on key events.
//!
//! Key events arrive from the platform's `InputMonitor` with macOS key codes
//! and `NSEvent` modifier bits. A hold starts only on exactly its modifiers;
//! any other key cancels it. When the key stream ends, which is what the Mac's
//! disabled event tap reported (a hook the system removed loses the key-up),
//! a running hold is cancelled and the stream is opened again. On Wayland the
//! talk role is a portal chord, and the portal's press and release drive the
//! same machine.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use perry_platform::defaults::Defaults;
use perry_platform::global_hotkeys::{Chord, GlobalHotkeys, HotkeyEvent};
use perry_platform::input::{InputEvent, InputKind, InputMonitor, KeyEventKind};
use tokio::task::JoinHandle;

use super::check::Capture;
use super::gesture::{Gesture, ModifierSet};
use crate::preferences;

pub const DEFAULT_COMMIT_DELAY: f64 = 0.12;
pub const DOUBLE_TAP_WINDOW: f64 = 0.35;
pub const TAP_MAX_DURATION: f64 = 0.25;
/// How often a refused key hook is tried again, as `KeyEventSource`'s `tapRetry`.
pub const SUBSCRIBE_RETRY: Duration = Duration::from_secs(2);
/// The portal registration id of the Wayland talk chord.
pub const TALK_CHORD_ID: &str = "perry.talk";

/// `TalkGesture`: the talk and type gestures as the interface says them.
pub mod talk_gesture {
    use super::*;

    pub fn keys(defaults: &dyn Defaults) -> String {
        preferences::TALK_GESTURE.get(defaults).keys()
    }

    pub fn talk(defaults: &dyn Defaults) -> String {
        format!("{} to talk", preferences::TALK_GESTURE.get(defaults).spoken())
    }

    pub fn steer(defaults: &dyn Defaults) -> String {
        format!("{} to steer", preferences::TALK_GESTURE.get(defaults).spoken())
    }

    pub fn type_text(defaults: &dyn Defaults) -> String {
        format!("{} to type", preferences::TYPE_GESTURE.get(defaults).spoken())
    }
}

/// The modifiers the talk role holds: a hold's own, or a portal chord's.
pub fn talk_hold_modifiers(gesture: Gesture) -> ModifierSet {
    match gesture {
        Gesture::Hold(set) | Gesture::Chord(set, _) => set,
        Gesture::DoubleTap(_) => ModifierSet::of(&[ModifierSet::CONTROL, ModifierSet::OPTION]),
    }
}

/// The type role's double-tap modifiers.
pub fn type_tap_modifiers(gesture: Gesture) -> ModifierSet {
    gesture.double_tap_modifiers().unwrap_or(ModifierSet::CONTROL)
}

pub struct HoldCallbacks {
    pub on_hold_start: Box<dyn Fn()>,
    pub on_hold_commit: Box<dyn Fn()>,
    pub on_hold_end: Box<dyn Fn()>,
    pub on_hold_cancel: Box<dyn Fn()>,
    pub on_hold_tap: Box<dyn Fn()>,
    pub on_composer: Box<dyn Fn()>,
}

#[derive(Default)]
struct State {
    holding: bool,
    swallowing: bool,
    hold_started_at: f64,
    committed: bool,
    commit_task: Option<JoinHandle<()>>,
    type_down: bool,
    type_press_clean: bool,
    type_press_at: f64,
    last_clean_type_release: Option<f64>,
}

enum Fire {
    Nothing,
    Start { commit_now: bool },
    Tap,
    End,
    Cancel,
}

type ChordBinding = (Arc<dyn GlobalHotkeys>, JoinHandle<()>);

struct Inner {
    commit_delay: f64,
    talk_hold: Box<dyn Fn() -> ModifierSet>,
    type_tap: Box<dyn Fn() -> ModifierSet>,
    callbacks: HoldCallbacks,
    intercept_hold: RefCell<Box<dyn Fn() -> bool>>,
    state: RefCell<State>,
    keys: RefCell<Option<JoinHandle<()>>>,
    keys_subscribed: Cell<bool>,
    chord: RefCell<Option<ChordBinding>>,
    clock: tokio::time::Instant,
}

/// Runs on the main actor.
#[derive(Clone)]
pub struct ModifierHoldMonitor {
    inner: Rc<Inner>,
}

impl ModifierHoldMonitor {
    pub fn new(
        commit_delay: f64,
        talk_hold: impl Fn() -> ModifierSet + 'static,
        type_tap: impl Fn() -> ModifierSet + 'static,
        callbacks: HoldCallbacks,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                commit_delay,
                talk_hold: Box::new(talk_hold),
                type_tap: Box::new(type_tap),
                callbacks,
                intercept_hold: RefCell::new(Box::new(|| false)),
                state: RefCell::new(State { type_press_clean: true, ..State::default() }),
                keys: RefCell::new(None),
                keys_subscribed: Cell::new(false),
                chord: RefCell::new(None),
                clock: tokio::time::Instant::now(),
            }),
        }
    }

    /// `interceptHold`: asked before a hold starts; `true` takes the hold
    /// away from talk (the shortcut check).
    pub fn set_intercept_hold(&self, intercept: impl Fn() -> bool + 'static) {
        *self.inner.intercept_hold.borrow_mut() = Box::new(intercept);
    }

    /// `captureMode`: `EventTap` while Perry sees the talk keys in every app.
    pub fn capture_mode(&self) -> Option<Capture> {
        (self.inner.keys_subscribed.get() || self.inner.chord.borrow().is_some()).then_some(Capture::EventTap)
    }

    /// Listens to every key through `input`, retrying while the hook is refused.
    pub fn start(&self, input: Arc<dyn InputMonitor>) {
        if self.inner.keys.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(&self.inner);
        let task = tokio::task::spawn_local(async move {
            loop {
                let subscription = input.subscribe(InputKind::Keys);
                let Some(inner) = weak.upgrade() else { return };
                let mut events = match subscription {
                    Ok(events) => events,
                    Err(_) => {
                        inner.keys_subscribed.set(false);
                        drop(inner);
                        tokio::time::sleep(SUBSCRIBE_RETRY).await;
                        continue;
                    }
                };
                inner.keys_subscribed.set(true);
                drop(inner);
                while let Some(event) = events.recv().await {
                    let Some(inner) = weak.upgrade() else { return };
                    if let InputEvent::Key(key) = event {
                        Self { inner }.key_event(key.kind, key.modifiers, key.timestamp);
                    }
                }
                let Some(inner) = weak.upgrade() else { return };
                inner.keys_subscribed.set(false);
                Self { inner }.handle(0.0, ModifierSet::default(), false, true);
            }
        });
        *self.inner.keys.borrow_mut() = Some(task);
    }

    /// Wayland: the talk role is `chord`, bound through the portal; its press
    /// starts the hold and its release ends it.
    pub fn start_chord(&self, hotkeys: Arc<dyn GlobalHotkeys>, chord: Chord) -> Result<(), String> {
        self.stop_chord();
        let mut events = hotkeys.events();
        hotkeys.register(TALK_CHORD_ID, chord).map_err(|error| error.to_string())?;
        let weak = Rc::downgrade(&self.inner);
        let task = tokio::task::spawn_local(async move {
            while let Some(event) = events.recv().await {
                let Some(inner) = weak.upgrade() else { return };
                let monitor = Self { inner };
                match event {
                    HotkeyEvent::Activated(id) if id == TALK_CHORD_ID => monitor.chord_pressed(),
                    HotkeyEvent::Deactivated(id) if id == TALK_CHORD_ID => monitor.chord_released(),
                    _ => {}
                }
            }
            if let Some(inner) = weak.upgrade() {
                Self { inner }.handle(0.0, ModifierSet::default(), false, true);
            }
        });
        *self.inner.chord.borrow_mut() = Some((hotkeys, task));
        Ok(())
    }

    fn stop_chord(&self) {
        if let Some((hotkeys, task)) = self.inner.chord.borrow_mut().take() {
            task.abort();
            hotkeys.unregister(TALK_CHORD_ID);
        }
    }

    pub fn stop(&self) {
        if let Some(task) = self.inner.keys.borrow_mut().take() {
            task.abort();
        }
        self.inner.keys_subscribed.set(false);
        self.stop_chord();
        self.reset_capture_state();
    }

    fn now(&self) -> f64 {
        self.inner.clock.elapsed().as_secs_f64()
    }

    /// The portal chord went down. A second press while held ends the hold,
    /// for portals that never report the release.
    pub fn chord_pressed(&self) {
        let now = self.now();
        if self.inner.state.borrow().holding {
            self.handle(now, ModifierSet::default(), true, false);
        } else {
            self.handle(now, (self.inner.talk_hold)(), true, false);
        }
    }

    pub fn chord_released(&self) {
        self.handle(self.now(), ModifierSet::default(), true, false);
    }

    fn key_event(&self, kind: KeyEventKind, flags: u64, timestamp: f64) {
        let modifiers = ModifierSet::from_event_flags(flags);
        match kind {
            KeyEventKind::Down => self.handle_key_down(),
            KeyEventKind::FlagsChanged => self.handle(timestamp, modifiers, true, false),
            KeyEventKind::Up => {
                let released = {
                    let state = self.inner.state.borrow();
                    state.holding && !state.swallowing && !modifiers.contains((self.inner.talk_hold)())
                };
                if released {
                    self.handle(timestamp, modifiers, true, false);
                }
            }
        }
    }

    /// `handle(timestamp:modifiers:isFlagsChanged:tapDisabled:)`.
    pub fn handle(&self, timestamp: f64, modifiers: ModifierSet, is_flags_changed: bool, tap_disabled: bool) {
        let type_set = (self.inner.type_tap)();
        let type_held = modifiers.contains(type_set);
        if tap_disabled {
            self.reset_capture_state();
            return;
        }
        if !is_flags_changed {
            return;
        }
        let talk = (self.inner.talk_hold)();
        let (swallowing, holding) = {
            let state = self.inner.state.borrow();
            (state.swallowing, state.holding)
        };
        let mut fire = Fire::Nothing;
        if swallowing {
            if !modifiers.contains(talk) {
                let mut state = self.inner.state.borrow_mut();
                state.swallowing = false;
                state.holding = false;
            }
        } else if modifiers == talk {
            self.inner.state.borrow_mut().last_clean_type_release = None;
            if !holding {
                let intercepted = (self.inner.intercept_hold.borrow())();
                let mut state = self.inner.state.borrow_mut();
                state.holding = true;
                if intercepted {
                    state.swallowing = true;
                } else {
                    state.hold_started_at = timestamp;
                    state.committed = self.inner.commit_delay <= 0.0;
                    fire = Fire::Start { commit_now: state.committed };
                }
            }
        } else if holding && modifiers.contains(talk) && modifiers != talk {
            self.handle_key_down();
        } else if holding {
            let mut state = self.inner.state.borrow_mut();
            state.holding = false;
            if let Some(task) = state.commit_task.take() {
                task.abort();
            }
            let was_committed = std::mem::replace(&mut state.committed, false);
            fire = if timestamp - state.hold_started_at < TAP_MAX_DURATION {
                Fire::Tap
            } else if was_committed {
                Fire::End
            } else {
                Fire::Cancel
            };
        }
        self.fire(fire);

        let composer = {
            let mut state = self.inner.state.borrow_mut();
            let mut composer = false;
            if type_held && !state.type_down {
                state.type_press_clean = modifiers == type_set;
                state.type_press_at = timestamp;
                if state.type_press_clean
                    && let Some(last) = state.last_clean_type_release
                    && timestamp - last <= DOUBLE_TAP_WINDOW
                {
                    state.last_clean_type_release = None;
                    composer = true;
                }
            }
            if !type_held
                && state.type_down
                && type_set.contains(modifiers)
                && state.type_press_clean
                && timestamp - state.type_press_at <= TAP_MAX_DURATION
            {
                state.last_clean_type_release = Some(timestamp);
            }
            state.type_down = type_held;
            composer
        };
        if composer {
            (self.inner.callbacks.on_composer)();
        }
    }

    fn fire(&self, fire: Fire) {
        let callbacks = &self.inner.callbacks;
        match fire {
            Fire::Nothing => {}
            Fire::Start { commit_now } => {
                (callbacks.on_hold_start)();
                if commit_now {
                    (callbacks.on_hold_commit)();
                } else {
                    self.schedule_commit();
                }
            }
            Fire::Tap => (callbacks.on_hold_tap)(),
            Fire::End => (callbacks.on_hold_end)(),
            Fire::Cancel => (callbacks.on_hold_cancel)(),
        }
    }

    fn schedule_commit(&self) {
        let weak: Weak<Inner> = Rc::downgrade(&self.inner);
        let delay = Duration::from_secs_f64(self.inner.commit_delay);
        let task = tokio::task::spawn_local(async move {
            tokio::time::sleep(delay).await;
            let Some(inner) = weak.upgrade() else { return };
            {
                let mut state = inner.state.borrow_mut();
                state.commit_task = None;
                state.committed = true;
            }
            (inner.callbacks.on_hold_commit)();
        });
        self.inner.state.borrow_mut().commit_task = Some(task);
    }

    /// A key went down. The key itself is neither kept nor reported.
    pub fn handle_key_down(&self) {
        let cancel = {
            let mut state = self.inner.state.borrow_mut();
            state.last_clean_type_release = None;
            if state.type_down {
                state.type_press_clean = false;
            }
            if !state.holding || state.swallowing {
                false
            } else {
                state.holding = false;
                state.committed = false;
                if let Some(task) = state.commit_task.take() {
                    task.abort();
                }
                true
            }
        };
        if cancel {
            (self.inner.callbacks.on_hold_cancel)();
        }
    }

    fn reset_capture_state(&self) {
        let was_holding = {
            let mut state = self.inner.state.borrow_mut();
            if let Some(task) = state.commit_task.take() {
                task.abort();
            }
            let was_holding = state.holding && !state.swallowing;
            *state = State { type_press_clean: true, ..State::default() };
            was_holding
        };
        if was_holding {
            (self.inner.callbacks.on_hold_cancel)();
        }
    }
}
