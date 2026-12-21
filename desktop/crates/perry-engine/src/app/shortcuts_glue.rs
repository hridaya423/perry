use std::time::Duration;

use perry_contract::event::ShellEvent;
use perry_contract::state::SliceId;
use perry_contract::state::settings::ShortcutCheckResult;
use perry_contract::state::talk::ClickState;

use super::Engine;
use crate::session::controller::SessionState;
use crate::shortcuts::check::ShortcutCheck;
use crate::shortcuts::gesture::{Gesture, KeyboardSystem};
use crate::shortcuts::hotkey::{self, HotkeyController, WAKE_HOTKEY_ID};
use crate::shortcuts::modifier_hold::{self, HoldCallbacks, ModifierHoldMonitor};
use crate::shortcuts::recorder::ShortcutRecorders;
use crate::shortcuts::role::ShortcutRole;
use crate::talk::session::Phase;

pub(super) struct Shortcuts {
    pub wake: Option<HotkeyController>,
    pub hold: ModifierHoldMonitor,
    pub check: ShortcutCheck,
    pub recorders: ShortcutRecorders,
    pub steering: bool,
}

impl Engine {
    fn hold_callback(&self, act: fn(&Engine)) -> Box<dyn Fn()> {
        let weak = self.weak();
        Box::new(move || {
            if let Some(this) = Self::upgrade(&weak) {
                act(&this);
            }
        })
    }

    fn steering(&self) -> bool {
        self.inner.shortcuts.borrow().as_ref().is_some_and(|shortcuts| shortcuts.steering)
    }

    fn set_steering(&self, steering: bool) {
        if let Some(shortcuts) = self.inner.shortcuts.borrow_mut().as_mut() {
            shortcuts.steering = steering;
        }
    }

    fn hold_start(&self) {
        if !self.maintenance().is_idle() {
            return;
        }
        let talk = &self.interaction_ref().talk;
        if talk.click_state() == ClickState::Listening {
            talk.send_now();
            return;
        }
        talk.cancel_click();
        self.core_ref().probe.pin_invocation_target(None);
        if matches!(self.inner.session.borrow().state(), SessionState::Executing(_)) {
            self.set_steering(true);
            self.interaction_ref().voice.begin_dictation(true, false);
            return;
        }
        talk.key_down();
    }

    fn hold_end(&self) {
        if self.steering() {
            self.set_steering(false);
            self.interaction_ref().voice.finish_dictation();
        } else {
            self.interaction_ref().talk.key_up();
        }
    }

    fn hold_cancel(&self) {
        if self.steering() {
            self.set_steering(false);
            self.interaction_ref().voice.cancel_input();
        } else {
            self.interaction_ref().talk.hold_cancelled();
        }
    }

    fn hold_tap(&self) {
        let talk = &self.interaction_ref().talk;
        if self.steering() {
            self.set_steering(false);
            self.interaction_ref().voice.cancel_input();
        } else if talk.phase() == Phase::Listening {
            talk.hold_cancelled();
            talk.start_click(false);
        }
    }

    pub(super) fn wire_shortcuts(&self) {
        let defaults = self.inner.platform.defaults.clone();
        if !crate::shortcuts::role::adapt_saved_gestures(defaults.as_ref(), KeyboardSystem::current()).is_empty()
            && let Some(interaction) = self.interaction()
        {
            interaction.voice.update_push_to_talk_gesture(ShortcutRole::Dictate.saved(defaults.as_ref()));
        }
        self.grab_dictate_chord();
        let (talk_defaults, type_defaults) = (defaults.clone(), defaults.clone());
        let hold = ModifierHoldMonitor::new(
            0.12,
            move || modifier_hold::talk_hold_modifiers(ShortcutRole::Talk.saved(talk_defaults.as_ref())),
            move || modifier_hold::type_tap_modifiers(ShortcutRole::Type.saved(type_defaults.as_ref())),
            HoldCallbacks {
                on_hold_start: self.hold_callback(Engine::hold_start),
                on_hold_commit: self.hold_callback(|this| {
                    if !this.steering() {
                        this.interaction_ref().talk.hold_committed();
                    }
                }),
                on_hold_end: self.hold_callback(Engine::hold_end),
                on_hold_cancel: self.hold_callback(Engine::hold_cancel),
                on_hold_tap: self.hold_callback(Engine::hold_tap),
                on_composer: self.hold_callback(Engine::toggle_session),
            },
        );
        let check = ShortcutCheck::default();
        let intercept = check.clone();
        hold.set_intercept_hold(move || intercept.intercept());
        let store = self.inner.store.clone();
        check.set_on_change(move |result| {
            store.write(SliceId::Settings, |app| app.settings.shortcut_check = result);
        });
        let (current, save, cancel) = (defaults.clone(), self.weak(), check.clone());
        let recorders = ShortcutRecorders::new(
            self.inner.platform.input.clone(),
            KeyboardSystem::current(),
            move || ShortcutRole::current(current.as_ref()),
            Box::new(move |role, gesture| match Self::upgrade(&save) {
                Some(this) => this.save_gesture(role, gesture),
                None => Ok(()),
            }),
            move || cancel.cancel(),
        );
        let changed = self.weak();
        recorders.set_on_change(move || {
            if let Some(this) = Self::upgrade(&changed) {
                this.write_shortcut_rows();
            }
        });
        *self.inner.shortcuts.borrow_mut() = Some(Shortcuts { wake: None, hold, check, recorders, steering: false });
        self.write_shortcut_rows();
    }

    fn announce_dead_wake(&self, gesture: Gesture) {
        let defaults = self.inner.platform.defaults.clone();
        let raw = gesture.raw_value();
        if crate::preferences::WAKE_FAILURE_SHOWN.get(defaults.as_ref()).as_deref() == Some(raw.as_str()) {
            return;
        }
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            loop {
                let Some(this) = Self::upgrade(&weak) else { return };
                if this.wake_registered() {
                    return;
                }
                let defaults = this.inner.platform.defaults.as_ref();
                if crate::preferences::ONBOARDING_COMPLETED.get(defaults)
                    || crate::preferences::ONBOARDING_DISMISSED.get(defaults)
                {
                    crate::preferences::WAKE_FAILURE_SHOWN.set(defaults, Some(raw));
                    this.open_settings(crate::settings::SettingsPage::Shortcuts);
                    return;
                }
                drop(this);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
    }

    fn wake_registered(&self) -> bool {
        self.inner.shortcuts.borrow().as_ref().is_some_and(|shortcuts| shortcuts.wake.is_some())
    }

    fn write_shortcut_rows(&self) {
        let Some((rows, error)) = self
            .inner
            .shortcuts
            .borrow()
            .as_ref()
            .map(|shortcuts| (shortcuts.recorders.rows(), shortcuts.recorders.error()))
        else {
            return;
        };
        let preferences = crate::fixtures::settings(self.inner.platform.defaults.as_ref()).preferences;
        self.inner.store.write(SliceId::Settings, |app| {
            app.settings.shortcuts = rows;
            app.settings.shortcut_error = error;
            app.settings.preferences = preferences;
        });
    }

    pub(super) fn start_shortcuts(&self) {
        let gesture = crate::preferences::wake_gesture(self.inner.platform.defaults.as_ref());
        if let Err(error) = self.register_wake(gesture) {
            let taken = error == hotkey::HotkeyError::Registration(hotkey::HOT_KEY_EXISTS);
            if taken && let Some(shortcuts) = self.inner.shortcuts.borrow().as_ref() {
                shortcuts.recorders.mark_taken(ShortcutRole::Wake, "another app");
            }
            self.write_shortcut_rows();
            let keys = gesture.plain_keys();
            self.set_status(&if taken && !cfg!(target_os = "macos") {
                format!("Another app is using {keys}. Choose another shortcut in Settings > Shortcuts.")
            } else {
                format!("I couldn’t set {keys}. Choose another shortcut in Settings > Shortcuts.")
            });
            self.announce_dead_wake(gesture);
        }
        let Some(hold) = self.inner.shortcuts.borrow().as_ref().map(|shortcuts| shortcuts.hold.clone()) else { return };
        hold.start(self.inner.platform.input.clone());
        self.bind_talk_chord(&hold);
    }

    fn bind_talk_chord(&self, hold: &ModifierHoldMonitor) {
        if KeyboardSystem::current() != KeyboardSystem::Wayland {
            return;
        }
        let talk = ShortcutRole::Talk.saved(self.inner.platform.defaults.as_ref());
        if let Some((key_code, modifiers)) = hotkey::carbon_hotkey(talk)
            && let Err(error) =
                hold.start_chord(self.inner.platform.hotkeys.clone(), hotkey::chord(modifiers, key_code))
        {
            self.set_status(&error);
        }
    }

    fn grab_dictate_chord(&self) {
        if !matches!(KeyboardSystem::current(), KeyboardSystem::X11 | KeyboardSystem::Windows) {
            return;
        }
        let hotkeys = &self.inner.platform.hotkeys;
        hotkeys.unregister(hotkey::DICTATE_CHORD_ID);
        let gesture = ShortcutRole::Dictate.saved(self.inner.platform.defaults.as_ref());
        if let Some((key_code, modifiers)) = hotkey::carbon_hotkey(gesture) {
            let _ = hotkeys.register(hotkey::DICTATE_CHORD_ID, hotkey::chord(modifiers, key_code));
        }
    }

    fn register_wake(&self, gesture: Gesture) -> Result<(), hotkey::HotkeyError> {
        let (key_code, modifiers) = hotkey::carbon_hotkey(gesture).ok_or(hotkey::HotkeyError::NeedsModifier)?;
        let weak = self.weak();
        let controller = HotkeyController::new(
            self.inner.platform.hotkeys.clone(),
            modifiers,
            key_code,
            WAKE_HOTKEY_ID,
            move || {
                if let Some(this) = Self::upgrade(&weak) {
                    this.toggle_session();
                }
            },
        )?;
        if let Some(shortcuts) = self.inner.shortcuts.borrow_mut().as_mut() {
            shortcuts.wake = Some(controller);
        }
        Ok(())
    }

    fn save_gesture(&self, role: ShortcutRole, gesture: Gesture) -> Result<(), String> {
        let defaults = self.inner.platform.defaults.clone();
        match role {
            ShortcutRole::Wake => {
                let mut wake = self.inner.shortcuts.borrow_mut().as_mut().and_then(|shortcuts| shortcuts.wake.take());
                let weak = self.weak();
                let result = hotkey::update_wake_shortcut(
                    &mut wake,
                    self.inner.platform.hotkeys.clone(),
                    defaults.as_ref(),
                    gesture,
                    move || {
                        if let Some(this) = Self::upgrade(&weak) {
                            this.toggle_session();
                        }
                    },
                );
                if let Some(shortcuts) = self.inner.shortcuts.borrow_mut().as_mut() {
                    shortcuts.wake = wake;
                }
                let status = result.map_err(|error| error.to_string())?;
                self.set_status(&status);
            }
            ShortcutRole::Dictate => {
                role.set_saved(defaults.as_ref(), gesture);
                self.interaction_ref().voice.update_push_to_talk_gesture(gesture);
                self.grab_dictate_chord();
            }
            ShortcutRole::Talk => {
                role.set_saved(defaults.as_ref(), gesture);
                if let Some(hold) = self.inner.shortcuts.borrow().as_ref().map(|shortcuts| shortcuts.hold.clone()) {
                    self.bind_talk_chord(&hold);
                }
            }
            ShortcutRole::Type => role.set_saved(defaults.as_ref(), gesture),
        }
        Ok(())
    }

    pub(super) fn route_shortcuts(&self, event: &ShellEvent) -> bool {
        let Some((recorders, check, hold)) = self
            .inner
            .shortcuts
            .borrow()
            .as_ref()
            .map(|shortcuts| (shortcuts.recorders.clone(), shortcuts.check.clone(), shortcuts.hold.clone()))
        else {
            return false;
        };
        match event {
            ShellEvent::ShortcutCheckBegin => {
                check.begin(hold.capture_mode(), Duration::from_secs(10));
                if check.result() == ShortcutCheckResult::NeedsInputMonitoring {
                    let guide = self.features_ref().guide_permission.clone();
                    tokio::task::spawn_local(guide(crate::permissions::grant_monitor::PrivacyPane::InputMonitoring));
                }
            }
            ShellEvent::ShortcutCheckCancel => check.cancel(),
            ShellEvent::UpdateGesture { role, gesture } => {
                let (Some(role), Some(gesture)) = (ShortcutRole::from_raw(role), Gesture::from_raw(gesture)) else {
                    return false;
                };
                if let Err(error) = self.save_gesture(role, gesture) {
                    self.set_status(&error);
                }
            }
            event if recorders.handle(event, self.inner.platform.system_hotkeys.as_ref()) => {}
            _ => return false,
        }
        self.write_shortcut_rows();
        true
    }
}
