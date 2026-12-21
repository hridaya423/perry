//! `DemonstrationRecorder`: watches clicks and keys while the person shows Perry a workflow.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};
use perry_guide::ax_models::{AXElement, AXElementFrame, AXSensitivity, Role};
use perry_guide::guide_plan::GuideObservation;
use perry_guide::learned_routine::{RecordedDemonstration, RecordedEvent, RoutineTarget};
use perry_platform::hotkeys::keymap::KEYS;
use perry_platform::hotkeys::{COMMAND, CONTROL, OPTION, SHIFT};
use perry_platform::input::{InputEvent, InputKind, InputMonitor, KeyEventKind, PointerEventKind};
use tokio::task::JoinHandle;

pub const MAXIMUM_EVENTS: usize = 60;
pub const FUNCTION: i64 = 0x800000;
const ESCAPE: u16 = 53;

pub type Observe = Rc<dyn Fn() -> LocalBoxFuture<'static, Result<GuideObservation, String>>>;

pub struct RecorderHooks {
    pub on_event_count: Rc<dyn Fn(usize)>,
    pub on_recognized_control: Rc<dyn Fn(AXElementFrame)>,
    pub on_cancel_requested: Rc<dyn Fn()>,
    pub on_limit_warning: Rc<dyn Fn()>,
    pub on_time_limit: Rc<dyn Fn()>,
}

impl Default for RecorderHooks {
    fn default() -> Self {
        Self {
            on_event_count: Rc::new(|_| {}),
            on_recognized_control: Rc::new(|_| {}),
            on_cancel_requested: Rc::new(|| {}),
            on_limit_warning: Rc::new(|| {}),
            on_time_limit: Rc::new(|| {}),
        }
    }
}

#[derive(Default)]
struct State {
    events: Vec<RecordedEvent>,
    bundle_id: Option<String>,
    last_click_target: Option<RoutineTarget>,
    typing_blocked: bool,
    typing_withheld: bool,
    consecutive_escapes: u32,
}

type Chain = Shared<LocalBoxFuture<'static, ()>>;

/// Main actor only.
pub struct DemonstrationRecorder {
    observe: Observe,
    bundle_id_provider: Rc<dyn Fn() -> Option<String>>,
    hooks: RecorderHooks,
    input: Option<Arc<dyn InputMonitor>>,
    maximum_duration: Duration,
    warning_lead: Duration,
    state: RefCell<State>,
    recording: Cell<bool>,
    correlation_chain: RefCell<Option<Chain>>,
    tasks: RefCell<Vec<JoinHandle<()>>>,
    this: Weak<Self>,
}

fn modifier(modifiers: i64, flag: i64) -> bool {
    modifiers & flag != 0
}

pub fn named_key(key_code: u16) -> Option<&'static str> {
    Some(match key_code {
        36 => "return",
        48 => "tab",
        53 => "escape",
        49 => "space",
        51 => "delete",
        123 => "left",
        124 => "right",
        125 => "down",
        126 => "up",
        _ => return None,
    })
}

fn chord_character(characters: Option<&str>) -> Option<String> {
    let character = characters?.to_lowercase();
    let mut chars = character.chars();
    let first = chars.next()?;
    (chars.next().is_none() && first.is_alphanumeric()).then_some(character)
}

fn modifier_names(modifiers: i64) -> Vec<String> {
    [(COMMAND, "command"), (CONTROL, "control"), (OPTION, "option"), (SHIFT, "shift")]
        .into_iter()
        .filter(|(flag, _)| modifier(modifiers, *flag))
        .map(|(_, name)| name.to_owned())
        .collect()
}

/// The character a Mac key code types on a US layout, from the platform keymap's printable X11
/// keysym. Shift upper-cases letters only.
pub fn us_layout_characters(key_code: u16, modifiers: i64) -> Option<String> {
    let keysym = KEYS.iter().find(|mapping| mapping.mac == key_code)?.x11_keysym?;
    let character = char::from_u32(keysym).filter(|c| (' '..='~').contains(c))?;
    Some(if modifier(modifiers, SHIFT) { character.to_ascii_uppercase() } else { character }.to_string())
}

fn element_at(x: f64, y: f64, elements: &[AXElement]) -> Option<&AXElement> {
    elements
        .iter()
        .filter(|element| {
            let frame = element.frame;
            element.is_actionable
                && x >= frame.x
                && x <= frame.x + frame.width
                && y >= frame.y
                && y <= frame.y + frame.height
        })
        .min_by(|a, b| (a.frame.width * a.frame.height).total_cmp(&(b.frame.width * b.frame.height)))
}

impl DemonstrationRecorder {
    pub fn new(
        observe: Observe,
        bundle_id_provider: Rc<dyn Fn() -> Option<String>>,
        hooks: RecorderHooks,
        input: Option<Arc<dyn InputMonitor>>,
    ) -> Rc<Self> {
        Self::with_limits(observe, bundle_id_provider, hooks, input, Duration::from_secs(600), Duration::from_secs(30))
    }

    pub fn with_limits(
        observe: Observe,
        bundle_id_provider: Rc<dyn Fn() -> Option<String>>,
        hooks: RecorderHooks,
        input: Option<Arc<dyn InputMonitor>>,
        maximum_duration: Duration,
        warning_lead: Duration,
    ) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            observe,
            bundle_id_provider,
            hooks,
            input,
            maximum_duration,
            warning_lead,
            state: RefCell::new(State::default()),
            recording: Cell::new(false),
            correlation_chain: RefCell::new(None),
            tasks: RefCell::new(Vec::new()),
            this: this.clone(),
        })
    }

    pub fn is_recording(&self) -> bool {
        self.recording.get()
    }

    pub fn event_count(&self) -> usize {
        self.state.borrow().events.len()
    }

    pub fn events(&self) -> Vec<RecordedEvent> {
        self.state.borrow().events.clone()
    }

    pub fn start(&self) {
        if self.recording.get() {
            return;
        }
        self.recording.set(true);
        self.state.borrow_mut().bundle_id = (self.bundle_id_provider)();
        let mut tasks = Vec::new();
        if let Some(input) = &self.input {
            for kind in [InputKind::Pointer, InputKind::Keys] {
                let Ok(mut events) = input.subscribe(kind) else { continue };
                let weak = self.this.clone();
                tasks.push(tokio::task::spawn_local(async move {
                    while let Some(event) = events.recv().await {
                        let Some(this) = weak.upgrade() else { return };
                        this.handle(event);
                    }
                }));
            }
        }
        let weak = self.this.clone();
        let (lead, total) = (self.warning_lead, self.maximum_duration);
        tasks.push(tokio::task::spawn_local(async move {
            tokio::time::sleep(total.saturating_sub(lead)).await;
            let Some(this) = weak.upgrade().filter(|this| this.recording.get()) else { return };
            (this.hooks.on_limit_warning)();
            drop(this);
            tokio::time::sleep(lead).await;
            let Some(this) = weak.upgrade().filter(|this| this.recording.get()) else { return };
            (this.hooks.on_time_limit)();
        }));
        *self.tasks.borrow_mut() = tasks;
    }

    pub async fn stop(&self) -> Option<RecordedDemonstration> {
        if !self.recording.get() {
            return None;
        }
        self.recording.set(false);
        for task in self.tasks.borrow_mut().drain(..) {
            task.abort();
        }
        let chain = self.correlation_chain.borrow().clone();
        if let Some(chain) = chain {
            chain.await;
        }
        let state = self.state.borrow();
        let bundle_id = state.bundle_id.clone().filter(|_| !state.events.is_empty())?;
        Some(RecordedDemonstration { bundle_id, events: state.events.clone() })
    }

    fn handle(&self, event: InputEvent) {
        match event {
            InputEvent::Pointer(pointer) if pointer.kind == PointerEventKind::LeftDown && !pointer.on_own_window => {
                self.handle_mouse(pointer.location.x, pointer.location.y);
            }
            InputEvent::Key(key) if key.kind == KeyEventKind::Down => {
                if !self.recording.get() || self.event_count() >= MAXIMUM_EVENTS {
                    return;
                }
                let modifiers = key.modifiers as i64;
                let characters = us_layout_characters(key.key_code, modifiers);
                let ignoring = us_layout_characters(key.key_code, 0);
                let Some(previous) = self.correlation_chain.borrow().clone() else {
                    self.record_key(characters.as_deref(), ignoring.as_deref(), key.key_code, modifiers);
                    return;
                };
                let weak = self.this.clone();
                let next = async move {
                    previous.await;
                    if let Some(this) = weak.upgrade() {
                        this.record_key(characters.as_deref(), ignoring.as_deref(), key.key_code, modifiers);
                    }
                }
                .boxed_local()
                .shared();
                *self.correlation_chain.borrow_mut() = Some(next.clone());
                tokio::task::spawn_local(next);
            }
            _ => {}
        }
    }

    fn handle_mouse(&self, x: f64, y: f64) {
        if !self.recording.get() || self.event_count() >= MAXIMUM_EVENTS {
            return;
        }
        self.state.borrow_mut().consecutive_escapes = 0;
        let previous = self.correlation_chain.borrow().clone();
        let weak = self.this.clone();
        let next = async move {
            if let Some(previous) = previous {
                previous.await;
            }
            if let Some(this) = weak.upgrade() {
                this.correlate_click(x, y).await;
            }
        }
        .boxed_local()
        .shared();
        *self.correlation_chain.borrow_mut() = Some(next.clone());
        tokio::task::spawn_local(next);
    }

    /// One click at `(x, y)` in screen coordinates, top-left origin.
    pub async fn record_click(&self, x: f64, y: f64) {
        if self.recording.get() {
            self.correlate_click(x, y).await;
        }
    }

    async fn correlate_click(&self, x: f64, y: f64) {
        let observation = (self.observe)().await.ok();
        let element = observation.as_ref().and_then(|observation| element_at(x, y, &observation.snapshot.elements));
        let Some(element) = element else {
            self.append(RecordedEvent::UnrecognizedClick);
            return;
        };
        (self.hooks.on_recognized_control)(element.frame);
        let target = RoutineTarget::new(element.role.raw_value(), element.label.as_deref(), element.subrole.as_deref());
        {
            let mut state = self.state.borrow_mut();
            state.last_click_target = Some(target.clone());
            state.typing_blocked = element.sensitivity != AXSensitivity::Ordinary;
            state.typing_withheld = element.sensitivity == AXSensitivity::Unknown && element.role == Role::TextField;
        }
        self.append(RecordedEvent::Click(target));
    }

    pub fn record_key(
        &self,
        characters: Option<&str>,
        characters_ignoring_modifiers: Option<&str>,
        key_code: u16,
        modifiers: i64,
    ) {
        let plain = !modifier(modifiers, COMMAND | CONTROL | OPTION | SHIFT);
        if key_code == ESCAPE && plain {
            let cancel = {
                let mut state = self.state.borrow_mut();
                state.consecutive_escapes += 1;
                let cancel = state.consecutive_escapes >= 2;
                if cancel {
                    state.consecutive_escapes = 0;
                }
                cancel
            };
            if cancel {
                (self.hooks.on_cancel_requested)();
                return;
            }
        } else {
            self.state.borrow_mut().consecutive_escapes = 0;
        }
        if modifier(modifiers, COMMAND | CONTROL | OPTION) {
            let key = named_key(key_code)
                .map(str::to_owned)
                .or_else(|| chord_character(characters_ignoring_modifiers.or(characters)));
            if let Some(key) = key {
                self.append(RecordedEvent::Chord { key, modifiers: modifier_names(modifiers) });
            }
            return;
        }
        if let Some(name) = named_key(key_code) {
            self.append(RecordedEvent::KeyPress(name.to_owned()));
            if name == "tab" || name == "return" {
                let mut state = self.state.borrow_mut();
                state.typing_blocked = true;
                state.typing_withheld = false;
            }
            return;
        }
        let Some(characters) = characters.filter(|characters| !characters.is_empty()) else { return };
        if modifier(modifiers, COMMAND | CONTROL | OPTION | FUNCTION) {
            return;
        }
        let (blocked, withheld, into) = {
            let state = self.state.borrow();
            (state.typing_blocked, state.typing_withheld, state.last_click_target.clone())
        };
        if blocked {
            if withheld {
                self.state.borrow_mut().typing_withheld = false;
                self.append(RecordedEvent::TypedWithheld { into });
            }
            return;
        }
        self.append(RecordedEvent::Typed { text: characters.to_owned(), into });
    }

    fn append(&self, event: RecordedEvent) {
        let count = {
            let mut state = self.state.borrow_mut();
            state.events.push(event);
            state.events.len()
        };
        (self.hooks.on_event_count)(count);
    }
}
