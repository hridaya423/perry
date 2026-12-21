//! `ShortcutCapture` and the logic of `ShortcutRecorder` and
//! `ShortcutRecorders`: turning pressed keys into a gesture, refusing and
//! warning about shortcuts something else owns, and saving the choice.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use perry_contract::event::ShellEvent;
use perry_contract::state::settings::{ShortcutPreset, ShortcutRow};
use perry_platform::input::{InputEvent, InputKind, InputMonitor, KeyEventKind};
use perry_platform::{SymbolicHotkey, SystemHotkeys};
use tokio::task::JoinHandle;

use super::gesture::{Gesture, KeyboardSystem, ModifierSet, key_name};
use super::role::ShortcutRole;

const ESCAPE: u16 = 53;
const DELETE: u16 = 51;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureState {
    Idle,
    Recording,
    Captured(Gesture),
    Conflict(Gesture, String),
    Rejected(Gesture, String),
    Refused(Gesture, String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Owner {
    pub gesture: Gesture,
    pub name: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifierKind {
    Hold,
    DoubleTap,
    Unsupported,
}

/// What one system reserves, refuses and is known to bind, in place of the
/// Mac-only lists in `ShortcutCapture`.
#[derive(Debug, Clone, Copy)]
pub struct ShortcutRules {
    /// Taken for good; picking one is rejected by name.
    pub reserved: &'static [Owner],
    /// Taken by popular apps; picking one warns.
    pub known_apps: &'static [Owner],
    /// Modifier sets that, with a one-character key, are app shortcuts the
    /// front app still receives.
    pub app_modifiers: [ModifierSet; 2],
    pub refusal_tail: &'static str,
    /// Who owns a shortcut in the system's list.
    pub system_owner: &'static str,
}

const fn set(bits: i64) -> ModifierSet {
    ModifierSet(bits)
}

const COMMAND: i64 = ModifierSet::COMMAND.0;
const CONTROL: i64 = ModifierSet::CONTROL.0;
const OPTION: i64 = ModifierSet::OPTION.0;
const SHIFT: i64 = ModifierSet::SHIFT.0;

pub const MAC_RULES: ShortcutRules = ShortcutRules {
    reserved: &[
        Owner { gesture: Gesture::Chord(set(COMMAND), 49), name: "Spotlight" },
        Owner { gesture: Gesture::Chord(set(COMMAND | CONTROL), 3), name: "macOS full screen" },
    ],
    known_apps: &[
        Owner { gesture: Gesture::Chord(set(OPTION), 49), name: "Raycast and Alfred" },
        Owner { gesture: Gesture::Chord(set(COMMAND | SHIFT), 49), name: "many launchers" },
        Owner { gesture: Gesture::Hold(ModifierSet::FUNCTION), name: "the macOS fn key setting (Dictation or emoji)" },
    ],
    app_modifiers: [set(COMMAND), set(COMMAND | SHIFT)],
    refusal_tail: "is already a shortcut in most apps and in macOS. Pick one with Control or Option.",
    system_owner: "a macOS keyboard shortcut",
};

/// The Windows key is Command. Windows' own shortcuts, Alt+Space among them,
/// come from `SystemHotkeys`; on a PC the app shortcuts are on Ctrl.
pub const WINDOWS_RULES: ShortcutRules = ShortcutRules {
    reserved: &[],
    known_apps: &[],
    app_modifiers: [set(CONTROL), set(CONTROL | SHIFT)],
    refusal_tail: "is already a shortcut in most apps and in Windows. Pick one with Alt or the Windows key.",
    system_owner: "a Windows keyboard shortcut",
};

/// Super is Command. The desktop's shortcuts come from `SystemHotkeys`.
pub const LINUX_RULES: ShortcutRules = ShortcutRules {
    reserved: &[],
    known_apps: &[],
    app_modifiers: [set(CONTROL), set(CONTROL | SHIFT)],
    refusal_tail: "is already a shortcut in most apps and on the desktop. Pick one with Alt or the Super key.",
    system_owner: "a desktop keyboard shortcut",
};

impl KeyboardSystem {
    pub const fn shortcut_rules(self) -> &'static ShortcutRules {
        match self {
            Self::Mac => &MAC_RULES,
            Self::Windows => &WINDOWS_RULES,
            Self::X11 | Self::Wayland => &LINUX_RULES,
        }
    }
}

fn taken_notice(gesture: Gesture, owner: &str) -> String {
    format!("{} is taken by {owner}. Pick another.", gesture.keys())
}

/// `ShortcutCapture`. It keeps only modifiers and finished gestures, never a
/// typed key on its own.
#[derive(Debug, Clone, PartialEq)]
pub struct ShortcutCapture {
    state: CaptureState,
    saved: Gesture,
    pub default_gesture: Gesture,
    pub allows_chords: bool,
    pub modifier_kind: ModifierKind,
    pub perry_owners: Vec<Owner>,
    pub system_hotkeys: Vec<SymbolicHotkey>,
    pub system: KeyboardSystem,
    held: ModifierSet,
    taken_by: Option<(Gesture, String)>,
}

impl ShortcutCapture {
    pub fn new(saved: Gesture, default_gesture: Gesture, system: KeyboardSystem) -> Self {
        Self {
            state: CaptureState::Idle,
            saved,
            default_gesture,
            allows_chords: true,
            modifier_kind: ModifierKind::Hold,
            perry_owners: Vec::new(),
            system_hotkeys: Vec::new(),
            system,
            held: ModifierSet::default(),
            taken_by: None,
        }
    }

    pub fn state(&self) -> &CaptureState {
        &self.state
    }

    pub fn saved(&self) -> Gesture {
        self.saved
    }

    pub fn prompt(&self) -> &'static str {
        if self.allows_chords {
            return "Press the keys…";
        }
        if self.modifier_kind == ModifierKind::DoubleTap { "Tap the keys…" } else { "Hold the keys…" }
    }

    /// The recorder's pill: the prompt while recording, otherwise the gesture in question.
    pub fn pill_text(&self) -> String {
        match &self.state {
            CaptureState::Recording => self.prompt().into(),
            CaptureState::Conflict(gesture, _)
            | CaptureState::Rejected(gesture, _)
            | CaptureState::Refused(gesture, _) => gesture.keys(),
            CaptureState::Idle | CaptureState::Captured(_) => self.saved.keys(),
        }
    }

    /// The warning under the recorder, also announced to assistive tech.
    pub fn notice(&self) -> Option<String> {
        match &self.state {
            CaptureState::Conflict(_, owner) => Some(format!("{owner} already uses this.")),
            CaptureState::Rejected(gesture, owner) => Some(taken_notice(*gesture, owner)),
            CaptureState::Refused(_, reason) => Some(reason.clone()),
            CaptureState::Idle => self
                .taken_by
                .as_ref()
                .filter(|(gesture, _)| *gesture == self.saved)
                .map(|(gesture, owner)| taken_notice(*gesture, owner)),
            CaptureState::Recording | CaptureState::Captured(_) => None,
        }
    }

    pub fn begin(&mut self) {
        self.state = CaptureState::Recording;
        self.held = ModifierSet::default();
    }

    pub fn flags_changed(&mut self, modifiers: ModifierSet) {
        if self.state != CaptureState::Recording {
            return;
        }
        if modifiers.is_empty() {
            if self.held.is_empty() {
                return;
            }
            let set = std::mem::take(&mut self.held);
            match self.modifier_kind {
                ModifierKind::Hold => self.evaluate(Gesture::Hold(set)),
                ModifierKind::DoubleTap => self.evaluate(Gesture::DoubleTap(set)),
                ModifierKind::Unsupported => {}
            }
        } else {
            self.held = ModifierSet(self.held.0 | modifiers.0);
        }
    }

    pub fn key_down(&mut self, key_code: u16, modifiers: ModifierSet) {
        if self.state != CaptureState::Recording {
            return;
        }
        self.held = ModifierSet::default();
        match key_code {
            ESCAPE if modifiers.is_empty() => self.state = CaptureState::Idle,
            DELETE if modifiers.is_empty() => {
                self.saved = self.default_gesture;
                self.state = CaptureState::Captured(self.default_gesture);
            }
            _ => {
                if !self.allows_chords || modifiers.is_empty() {
                    return;
                }
                self.evaluate(Gesture::Chord(modifiers.without_side(), key_code));
            }
        }
    }

    pub fn cancel(&mut self) {
        self.state = CaptureState::Idle;
        self.held = ModifierSet::default();
    }

    pub fn use_anyway(&mut self) {
        if let CaptureState::Conflict(gesture, _) = self.state {
            self.saved = gesture;
            self.state = CaptureState::Captured(gesture);
        }
    }

    pub fn pick_another(&mut self) {
        self.begin();
    }

    /// The saved gesture could not be registered because `owner` holds it.
    pub fn taken(&mut self, owner: &str) {
        self.taken_by = Some((self.saved, owner.into()));
        self.state = CaptureState::Rejected(self.saved, owner.into());
    }

    pub fn choose(&mut self, gesture: Gesture) {
        self.state = CaptureState::Recording;
        self.evaluate(gesture);
    }

    fn evaluate(&mut self, gesture: Gesture) {
        if let Gesture::Hold(set) | Gesture::DoubleTap(set) = gesture {
            let counted = if set.contains(ModifierSet::RIGHT_OPTION) { ModifierSet(set.0 & !OPTION) } else { set };
            if !(1..=3).contains(&counted.0.count_ones()) {
                self.state = CaptureState::Recording;
                return;
            }
        }
        let rules = self.system.shortcut_rules();
        if let Some(owner) = rules.reserved.iter().find(|owner| owner.gesture == gesture) {
            self.state = CaptureState::Rejected(gesture, owner.name.into());
            return;
        }
        if let Gesture::Chord(set, key) = gesture
            && rules.app_modifiers.contains(&set)
            && key_name::name(key).chars().count() == 1
        {
            self.state = CaptureState::Refused(gesture, format!("{} {}", gesture.keys(), rules.refusal_tail));
            return;
        }
        if let Some(owner) = self.conflict_owner(gesture) {
            self.state = CaptureState::Conflict(gesture, owner);
            return;
        }
        self.saved = gesture;
        self.state = CaptureState::Captured(gesture);
    }

    fn conflict_owner(&self, gesture: Gesture) -> Option<String> {
        if gesture == self.saved {
            return None;
        }
        if let Some(owner) = self.perry_owners.iter().find(|owner| owner.gesture == gesture) {
            return Some(owner.name.into());
        }
        let rules = self.system.shortcut_rules();
        if let Gesture::Chord(set, key) = gesture
            && perry_core::symbolic_hotkeys::conflicts(i64::from(key), symbolic_bits(set), &self.system_hotkeys)
        {
            return Some(rules.system_owner.into());
        }
        rules.known_apps.iter().find(|owner| owner.gesture == gesture).map(|owner| owner.name.into())
    }
}

fn symbolic_bits(set: ModifierSet) -> i64 {
    let bit = |member: ModifierSet, value: i64| if set.contains(member) { value } else { 0 };
    bit(ModifierSet::SHIFT, perry_platform::hotkeys::SHIFT)
        | bit(ModifierSet::CONTROL, perry_platform::hotkeys::CONTROL)
        | bit(ModifierSet::OPTION, perry_platform::hotkeys::OPTION)
        | bit(ModifierSet::COMMAND, perry_platform::hotkeys::COMMAND)
}

/// Saves a role's new gesture: the wake chord re-registers, dictate updates
/// the push-to-talk controller. An error leaves the old gesture and is shown.
pub type SaveGesture = Box<dyn Fn(ShortcutRole, Gesture) -> Result<(), String>>;

struct Inner {
    captures: RefCell<Vec<(ShortcutRole, ShortcutCapture)>>,
    hotkeys: RefCell<Vec<SymbolicHotkey>>,
    error: RefCell<Option<String>>,
    recording: RefCell<Option<(ShortcutRole, JoinHandle<()>)>>,
    input: Arc<dyn InputMonitor>,
    current: Box<dyn Fn() -> Vec<(ShortcutRole, Gesture)>>,
    save: SaveGesture,
    on_recording: Box<dyn Fn()>,
    on_change: RefCell<Box<dyn Fn()>>,
    system: KeyboardSystem,
}

/// `ShortcutRecorders` with each row's `ShortcutRecorder`: one capture per
/// role, and while a row records, every key goes to it and to no other app.
/// Runs on the main actor.
#[derive(Clone)]
pub struct ShortcutRecorders {
    inner: Rc<Inner>,
}

impl ShortcutRecorders {
    /// `current` reads the saved gestures; `on_recording` runs when a row
    /// starts recording, which cancels a running shortcut check.
    pub fn new(
        input: Arc<dyn InputMonitor>,
        system: KeyboardSystem,
        current: impl Fn() -> Vec<(ShortcutRole, Gesture)> + 'static,
        save: SaveGesture,
        on_recording: impl Fn() + 'static,
    ) -> Self {
        let gestures = current();
        let captures =
            ShortcutRole::ALL.into_iter().map(|role| (role, role.capture(&gestures, Vec::new(), system))).collect();
        Self {
            inner: Rc::new(Inner {
                captures: RefCell::new(captures),
                hotkeys: RefCell::new(Vec::new()),
                error: RefCell::new(None),
                recording: RefCell::new(None),
                input,
                current: Box::new(current),
                save,
                on_recording: Box::new(on_recording),
                on_change: RefCell::new(Box::new(|| {})),
                system,
            }),
        }
    }

    /// Runs after a key the recording row took, and after a recording ends without one, so the
    /// rows can be shown again; Swift's pill redraws from the observed recorder.
    pub fn set_on_change(&self, on_change: impl Fn() + 'static) {
        *self.inner.on_change.borrow_mut() = Box::new(on_change);
    }

    pub fn capture(&self, role: ShortcutRole) -> ShortcutCapture {
        self.inner
            .captures
            .borrow()
            .iter()
            .find(|(candidate, _)| *candidate == role)
            .map(|(_, capture)| capture.clone())
            .unwrap()
    }

    pub fn error(&self) -> Option<String> {
        self.inner.error.borrow().clone()
    }

    pub fn dismiss_error(&self) {
        *self.inner.error.borrow_mut() = None;
    }

    /// `ShortcutRecorder.recording`: a row is taking keys.
    pub fn is_recording(&self) -> bool {
        self.inner.recording.borrow().is_some()
    }

    fn edit(&self, role: ShortcutRole, change: impl FnOnce(&mut ShortcutCapture)) {
        let mut captures = self.inner.captures.borrow_mut();
        let capture = &mut captures.iter_mut().find(|(candidate, _)| *candidate == role).unwrap().1;
        change(capture);
    }

    /// `onAppear`: the system's reserved shortcuts, then fresh conflicts.
    pub fn appear(&self, hotkeys: Vec<SymbolicHotkey>) {
        *self.inner.hotkeys.borrow_mut() = hotkeys;
        self.refresh_conflicts();
    }

    /// `onDisappear`: a row that was recording stops taking keys.
    pub fn disappear(&self) {
        if let Some(role) = self.stop_listening() {
            self.edit(role, ShortcutCapture::cancel);
        }
    }

    /// The pill's button: starts recording, or cancels the recording.
    pub fn toggle(&self, role: ShortcutRole) {
        if self.capture(role).state() == &CaptureState::Recording {
            self.stop_listening();
            self.edit(role, ShortcutCapture::cancel);
            return;
        }
        if let Some(other) = self.stop_listening() {
            self.edit(other, ShortcutCapture::cancel);
        }
        self.edit(role, ShortcutCapture::begin);
        (self.inner.on_recording)();
        let subscription = self.inner.input.subscribe(InputKind::Keys);
        let Ok(mut events) = subscription.and_then(|events| self.inner.input.capture_keys(true).map(|()| events))
        else {
            self.edit(role, ShortcutCapture::cancel);
            return;
        };
        let weak = Rc::downgrade(&self.inner);
        let task = tokio::task::spawn_local(async move {
            while let Some(event) = events.recv().await {
                let Some(inner) = weak.upgrade() else { return };
                if let InputEvent::Key(key) = event {
                    let recorders = Self { inner };
                    recorders.key(role, key.kind, key.key_code, ModifierSet::from_event_flags(key.modifiers));
                    (recorders.inner.on_change.borrow())();
                }
            }
            if let Some(inner) = weak.upgrade() {
                let recorders = Self { inner };
                if recorders.stop_listening().is_some() {
                    recorders.edit(role, ShortcutCapture::cancel);
                    (recorders.inner.on_change.borrow())();
                }
            }
        });
        *self.inner.recording.borrow_mut() = Some((role, task));
    }

    fn key(&self, role: ShortcutRole, kind: KeyEventKind, key_code: u16, modifiers: ModifierSet) {
        match kind {
            KeyEventKind::Down => self.edit(role, |capture| capture.key_down(key_code, modifiers)),
            KeyEventKind::FlagsChanged => self.edit(role, |capture| capture.flags_changed(modifiers)),
            KeyEventKind::Up => return,
        }
        let capture = self.capture(role);
        if capture.state() != &CaptureState::Recording {
            self.stop_listening();
            if let CaptureState::Captured(saved) = capture.state() {
                self.save(role, *saved);
            }
        }
    }

    /// A preset chip.
    pub fn choose(&self, role: ShortcutRole, gesture: Gesture) {
        if let Some(other) = self.stop_listening()
            && other != role
        {
            self.edit(other, ShortcutCapture::cancel);
        }
        self.edit(role, |capture| capture.choose(gesture));
        if let CaptureState::Captured(saved) = *self.capture(role).state() {
            self.save(role, saved);
        }
    }

    pub fn use_anyway(&self, role: ShortcutRole) {
        self.edit(role, ShortcutCapture::use_anyway);
        let capture = self.capture(role);
        if let CaptureState::Captured(_) = capture.state() {
            self.save(role, capture.saved());
        }
    }

    pub fn pick_another(&self, role: ShortcutRole) {
        self.toggle(role);
    }

    /// Shows on `role`'s row that another program holds its saved gesture, until a new one is chosen.
    pub fn mark_taken(&self, role: ShortcutRole, owner: &str) {
        self.edit(role, |capture| capture.taken(owner));
    }

    /// Every row as the settings slice shows it, in `ShortcutRole::ALL` order.
    pub fn rows(&self) -> Vec<ShortcutRow> {
        ShortcutRole::ALL.into_iter().map(|role| row(role, &self.capture(role), self.inner.system)).collect()
    }

    /// The recorder rows' events. Returns false for an event the recorders do not handle, or one
    /// naming no known role or gesture.
    pub fn handle(&self, event: &ShellEvent, system_hotkeys: &dyn SystemHotkeys) -> bool {
        let role = |raw: &str| ShortcutRole::from_raw(raw);
        match event {
            ShellEvent::ShortcutRecordersShown => self.appear(system_hotkeys.reserved()),
            ShellEvent::ShortcutRecordersHidden => self.disappear(),
            ShellEvent::ShortcutErrorDismissed => self.dismiss_error(),
            ShellEvent::ShortcutRecordToggle { role: raw } => match role(raw) {
                Some(role) => self.toggle(role),
                None => return false,
            },
            ShellEvent::ShortcutChoosePreset { role: raw, gesture } => match (role(raw), Gesture::from_raw(gesture)) {
                (Some(role), Some(gesture)) => self.choose(role, gesture),
                _ => return false,
            },
            ShellEvent::ShortcutUseAnyway { role: raw } => match role(raw) {
                Some(role) => self.use_anyway(role),
                None => return false,
            },
            ShellEvent::ShortcutPickAnother { role: raw } => match role(raw) {
                Some(role) => self.pick_another(role),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    fn stop_listening(&self) -> Option<ShortcutRole> {
        let (role, task) = self.inner.recording.borrow_mut().take()?;
        task.abort();
        let _ = self.inner.input.capture_keys(false);
        Some(role)
    }

    fn save(&self, role: ShortcutRole, gesture: Gesture) {
        match (self.inner.save)(role, gesture) {
            Ok(()) => self.edit(role, |capture| capture.taken_by = None),
            Err(error) => {
                let gestures = (self.inner.current)();
                let hotkeys = self.inner.hotkeys.borrow().clone();
                self.edit(role, |capture| {
                    let taken_by = capture.taken_by.take();
                    *capture = role.capture(&gestures, hotkeys, self.inner.system);
                    capture.taken_by = taken_by;
                });
                *self.inner.error.borrow_mut() = Some(error);
            }
        }
        self.refresh_conflicts();
    }

    fn refresh_conflicts(&self) {
        let gestures = (self.inner.current)();
        let hotkeys = self.inner.hotkeys.borrow().clone();
        for (role, capture) in self.inner.captures.borrow_mut().iter_mut() {
            capture.perry_owners = role.owners(&gestures);
            capture.system_hotkeys = hotkeys.clone();
        }
    }
}

/// One `ShortcutRecorder` row for the settings slice.
pub fn row(role: ShortcutRole, capture: &ShortcutCapture, system: KeyboardSystem) -> ShortcutRow {
    let saved = capture.saved();
    let presets = role.presets(system);
    ShortcutRow {
        role: role.raw_value().to_owned(),
        title: role.title().to_owned(),
        pill_text: capture.pill_text(),
        recording: capture.state() == &CaptureState::Recording,
        notice: capture.notice(),
        conflict: matches!(capture.state(), CaptureState::Conflict(..)),
        custom_selected: !presets.contains(&saved),
        presets: presets
            .into_iter()
            .map(|preset| ShortcutPreset {
                gesture: preset.raw_value(),
                label: role.label(preset),
                selected: preset == saved,
            })
            .collect(),
    }
}
