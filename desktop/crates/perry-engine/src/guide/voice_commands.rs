//! `GuideVoiceCommands`: "next", "back", "skip", "stop" and "do it" while a guide is shown.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::voice::dictation::{DictationAudio, DictationCallbacks, DictationController};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Next,
    Back,
    Skip,
    Stop,
    DoIt,
}

impl Command {
    pub fn from_normalized(normalized: &str) -> Option<Self> {
        Some(match normalized {
            "next" | "next step" => Self::Next,
            "back" | "go back" | "previous" => Self::Back,
            "skip" | "skip it" | "skip this" => Self::Skip,
            "stop" | "stop it" | "cancel" => Self::Stop,
            "do it" | "do this" | "do this step" => Self::DoIt,
            _ => return None,
        })
    }
}

/// `normalize`: lower case, punctuation removed, trimmed.
pub fn normalize(transcript: &str) -> String {
    transcript
        .to_lowercase()
        .chars()
        .filter(|character| !character.is_ascii_punctuation() && !is_unicode_punctuation(*character))
        .collect::<String>()
        .trim()
        .to_owned()
}

fn is_unicode_punctuation(character: char) -> bool {
    matches!(character, '‘' | '’' | '“' | '”' | '…' | '–' | '—' | '¿' | '¡' | '«' | '»')
}

struct Inner {
    on_command: Rc<dyn Fn(Command)>,
    is_speaking: Rc<dyn Fn() -> bool>,
    permitted: Rc<dyn Fn() -> bool>,
    audio: Option<DictationAudio>,
    listening: Cell<bool>,
    dictation: RefCell<Option<DictationController>>,
    consumed: RefCell<String>,
    consecutive_failures: Cell<u32>,
}

#[derive(Clone)]
pub struct GuideVoiceCommands {
    inner: Rc<Inner>,
}

impl GuideVoiceCommands {
    pub fn new(
        audio: Option<DictationAudio>,
        permitted: Rc<dyn Fn() -> bool>,
        on_command: Rc<dyn Fn(Command)>,
        is_speaking: Rc<dyn Fn() -> bool>,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                on_command,
                is_speaking,
                permitted,
                audio,
                listening: Cell::new(false),
                dictation: RefCell::new(None),
                consumed: RefCell::new(String::new()),
                consecutive_failures: Cell::new(0),
            }),
        }
    }

    pub fn listening(&self) -> bool {
        self.inner.listening.get()
    }

    pub fn start_if_permitted(&self) {
        if self.inner.listening.get() || !(self.inner.permitted)() || self.inner.audio.is_none() {
            return;
        }
        self.inner.consecutive_failures.set(0);
        let weak = Rc::downgrade(&self.inner);
        let on = |weak: &Weak<Inner>, run: fn(&GuideVoiceCommands, String)| {
            let weak = weak.clone();
            move |text: String| {
                let weak = weak.clone();
                tokio::task::spawn_local(async move {
                    if let Some(inner) = weak.upgrade() {
                        run(&GuideVoiceCommands { inner }, text);
                    }
                });
            }
        };
        let failure = weak.clone();
        let controller = DictationController::new(
            self.inner.audio.clone(),
            DictationCallbacks {
                on_transcript: Box::new(on(&weak, |this, text| this.handle_final(&text))),
                on_partial: Box::new(on(&weak, |this, text| this.handle_partial(&text))),
                on_failure: Box::new(move |_| {
                    let failure = failure.clone();
                    tokio::task::spawn_local(async move {
                        if let Some(inner) = failure.upgrade() {
                            GuideVoiceCommands { inner }.handle_failure();
                        }
                    });
                }),
                ..DictationCallbacks::default()
            },
        );
        controller.configure(&Default::default());
        controller.set_ends_at_pause(true);
        if controller.start().is_ok() {
            *self.inner.dictation.borrow_mut() = Some(controller);
            self.inner.listening.set(true);
        }
    }

    pub fn stop(&self) {
        self.inner.listening.set(false);
        if let Some(dictation) = self.inner.dictation.borrow_mut().take() {
            dictation.cancel();
        }
        self.inner.consumed.borrow_mut().clear();
        self.inner.consecutive_failures.set(0);
    }

    pub fn handle_partial(&self, transcript: &str) {
        if !self.inner.listening.get() || (self.inner.is_speaking)() {
            return;
        }
        let normalized = normalize(transcript);
        if normalized == *self.inner.consumed.borrow() {
            return;
        }
        let Some(command) = Command::from_normalized(&normalized) else {
            self.inner.consumed.borrow_mut().clear();
            return;
        };
        *self.inner.consumed.borrow_mut() = normalized;
        (self.inner.on_command)(command);
    }

    pub fn handle_final(&self, transcript: &str) {
        self.handle_partial(transcript);
        self.inner.consecutive_failures.set(0);
        self.restart_if_listening();
    }

    pub fn handle_failure(&self) {
        let failures = self.inner.consecutive_failures.get() + 1;
        self.inner.consecutive_failures.set(failures);
        if failures >= 2 {
            self.stop();
            return;
        }
        self.restart_if_listening();
    }

    fn restart_if_listening(&self) {
        if !self.inner.listening.get() {
            return;
        }
        let dictation = self.inner.dictation.borrow().clone();
        let Some(dictation) = dictation else { return };
        self.inner.consumed.borrow_mut().clear();
        if dictation.start().is_err() {
            self.handle_failure();
        }
    }
}
