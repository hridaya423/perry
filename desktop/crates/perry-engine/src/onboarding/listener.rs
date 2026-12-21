//! `InterviewListener`: hears one spoken interview answer and ends the turn on silence.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use perry_core::end_of_turn_detector::{EndOfTurnDetector, Event, Parameters};
use perry_platform::permissions::{PermissionProbe, PermissionStatus};

use crate::voice::dictation::{DictationAudio, DictationCallbacks, DictationController};

struct Inner {
    audio: Option<DictationAudio>,
    permissions: Arc<dyn PermissionProbe>,
    changed: Rc<dyn Fn(bool)>,
    listening: Cell<bool>,
    input: RefCell<Option<DictationController>>,
    detector: RefCell<Option<EndOfTurnDetector>>,
    last_level_at: Cell<f64>,
}

/// Main actor only. Clones share one listener.
#[derive(Clone)]
pub struct InterviewListener {
    inner: Rc<Inner>,
}

fn ensure_permission(permissions: &dyn PermissionProbe) -> bool {
    match permissions.check_microphone() {
        PermissionStatus::Granted => true,
        PermissionStatus::NotDetermined => permissions.request_microphone(),
        PermissionStatus::Denied => false,
    }
}

impl InterviewListener {
    pub fn new(
        audio: Option<DictationAudio>,
        permissions: Arc<dyn PermissionProbe>,
        changed: Rc<dyn Fn(bool)>,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                audio,
                permissions,
                changed,
                listening: Cell::new(false),
                input: RefCell::new(None),
                detector: RefCell::new(None),
                last_level_at: Cell::new(0.0),
            }),
        }
    }

    fn upgrade(weak: &Weak<Inner>) -> Option<Self> {
        weak.upgrade().map(|inner| Self { inner })
    }

    pub fn is_listening(&self) -> bool {
        self.inner.listening.get()
    }

    fn set_listening(&self, listening: bool) {
        self.inner.listening.set(listening);
        (self.inner.changed)(listening);
    }

    pub fn start(&self, on_partial: Rc<dyn Fn(&str)>, on_done: Rc<dyn Fn(&str)>) {
        if self.is_listening() || !ensure_permission(self.inner.permissions.as_ref()) {
            return;
        }
        let weak = Rc::downgrade(&self.inner);
        let (done, partial, level, failure) = (weak.clone(), weak.clone(), weak.clone(), weak);
        let input = DictationController::new(
            self.inner.audio.clone(),
            DictationCallbacks {
                on_transcript: Box::new(move |text| {
                    if let Some(this) = Self::upgrade(&done) {
                        this.stop();
                        on_done(&text);
                    }
                }),
                on_partial: Box::new(move |text| {
                    let Some(this) = Self::upgrade(&partial).filter(Self::is_listening) else { return };
                    on_partial(&text);
                    let at = this.inner.last_level_at.get();
                    if let Some(detector) = this.inner.detector.borrow_mut().as_mut() {
                        let _ = detector.transcript(at, &text, 0.0);
                    }
                }),
                on_level: Box::new(move |time, rms| {
                    if let Some(this) = Self::upgrade(&level) {
                        this.level(rms, time);
                    }
                }),
                on_failure: Box::new(move |_| {
                    if let Some(this) = Self::upgrade(&failure) {
                        this.stop();
                    }
                }),
                ..DictationCallbacks::default()
            },
        );
        if input.start().is_err() {
            return;
        }
        *self.inner.input.borrow_mut() = Some(input);
        self.inner.last_level_at.set(0.0);
        *self.inner.detector.borrow_mut() = Some(EndOfTurnDetector::new(0.0, None, Parameters::default()));
        self.set_listening(true);
    }

    pub fn finish(&self) {
        if !self.is_listening() {
            return;
        }
        self.set_listening(false);
        let input = self.inner.input.borrow().clone();
        if let Some(input) = input {
            input.finish();
        }
    }

    pub fn stop(&self) {
        let input = self.inner.input.borrow_mut().take();
        *self.inner.detector.borrow_mut() = None;
        self.set_listening(false);
        if let Some(input) = input {
            input.cancel();
        }
    }

    fn level(&self, rms: f64, time: f64) {
        if !self.is_listening() {
            return;
        }
        self.inner.last_level_at.set(time);
        let event = self.inner.detector.borrow_mut().as_mut().and_then(|detector| detector.frame(time, rms));
        match event {
            Some(Event::Commit(_)) => self.finish(),
            Some(Event::Abort(_)) => self.stop(),
            _ => {}
        }
    }
}
