//! `OnboardingDirector`: which onboarding beat is showing and how the person moves between them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use perry_contract::state::onboarding::{Beat, Direction, OnboardingSlice, PermissionSnapshot};
use perry_contract::wire::PermissionState;
use perry_platform::defaults::Defaults;

use crate::onboarding::interview::InterviewModel;
use crate::permissions::grant_monitor::PrivacyPane;
use crate::preferences::{ONBOARDING_BEAT, ONBOARDING_DISMISSED};

pub const BEATS: [Beat; 4] = [Beat::Hello, Beat::Brain, Beat::Access, Beat::FirstGoal];

pub fn raw_value(beat: Beat) -> &'static str {
    match beat {
        Beat::Hello => "hello",
        Beat::Brain => "brain",
        Beat::Access => "access",
        Beat::Interview => "interview",
        Beat::FirstGoal => "firstGoal",
    }
}

pub fn beat_from_raw(raw: &str) -> Option<Beat> {
    if raw == "interview" {
        return Some(Beat::FirstGoal);
    }
    BEATS.into_iter().find(|beat| raw_value(*beat) == raw)
}

fn mark(beat: Beat) -> &'static str {
    match beat {
        Beat::Hello => "onboarding.beat.hello",
        Beat::Brain => "onboarding.beat.brain",
        Beat::Access => "onboarding.beat.access",
        Beat::Interview => "onboarding.beat.interview",
        Beat::FirstGoal => "onboarding.beat.firstGoal",
    }
}

pub fn suggested_name(saved: Option<&str>, full_name: &str) -> String {
    saved
        .map(str::to_owned)
        .unwrap_or_else(|| full_name.split(' ').find(|part| !part.is_empty()).unwrap_or("").to_owned())
}

fn usable(state: PermissionState) -> bool {
    state == PermissionState::Granted
}

#[derive(Clone)]
pub struct DirectorEffects {
    pub permission_probe: Rc<dyn Fn() -> LocalBoxFuture<'static, PermissionSnapshot>>,
    pub grant: Rc<dyn Fn(PrivacyPane) -> LocalBoxFuture<'static, ()>>,
    pub say: super::Say,
    pub save_name: Rc<dyn Fn(&str)>,
    pub mark: Rc<dyn Fn(&'static str)>,
    pub dismiss: Rc<dyn Fn()>,
    pub finish: Rc<dyn Fn(bool)>,
    /// Called after every change to the `onboarding` slice's director fields.
    pub changed: Rc<dyn Fn()>,
}

impl Default for DirectorEffects {
    fn default() -> Self {
        Self {
            permission_probe: Rc::new(|| {
                Box::pin(async {
                    PermissionSnapshot {
                        accessibility: false,
                        screen_recording: PermissionState::NotDetermined,
                        microphone: PermissionState::NotDetermined,
                        input_monitoring: false,
                    }
                })
            }),
            grant: Rc::new(|_| Box::pin(async {})),
            say: Rc::new(|_| Box::pin(async {})),
            save_name: Rc::new(|_| {}),
            mark: Rc::new(|_| {}),
            dismiss: Rc::new(|| {}),
            finish: Rc::new(|_| {}),
            changed: Rc::new(|| {}),
        }
    }
}

/// Main actor only.
pub struct OnboardingDirector {
    beat: Cell<Option<Beat>>,
    direction: Cell<Direction>,
    permissions: Cell<Option<PermissionSnapshot>>,
    choosing_brain: Cell<bool>,
    interview: RefCell<Option<InterviewModel>>,
    effects: DirectorEffects,
    defaults: Option<Arc<dyn Defaults>>,
    first_answer_marked: Cell<bool>,
    is_refreshing_permissions: Cell<bool>,
}

impl OnboardingDirector {
    pub fn new(effects: DirectorEffects, defaults: Option<Arc<dyn Defaults>>) -> Self {
        Self {
            beat: Cell::new(None),
            direction: Cell::new(Direction::Forward),
            permissions: Cell::new(None),
            choosing_brain: Cell::new(false),
            interview: RefCell::new(None),
            effects,
            defaults,
            first_answer_marked: Cell::new(false),
            is_refreshing_permissions: Cell::new(false),
        }
    }

    fn changed(&self) {
        (self.effects.changed)();
    }

    pub fn beat(&self) -> Option<Beat> {
        self.beat.get()
    }

    pub fn direction(&self) -> Direction {
        self.direction.get()
    }

    pub fn permissions(&self) -> Option<PermissionSnapshot> {
        self.permissions.get()
    }

    pub fn choosing_brain(&self) -> bool {
        self.choosing_brain.get()
    }

    pub fn set_choosing_brain(&self, choosing: bool) {
        self.choosing_brain.set(choosing);
        self.changed();
    }

    pub fn interview(&self) -> Option<InterviewModel> {
        self.interview.borrow().clone()
    }

    pub fn slice(&self, listening: bool) -> OnboardingSlice {
        OnboardingSlice {
            beat: self.beat.get(),
            direction: self.direction.get(),
            permissions: self.permissions.get(),
            choosing_brain: self.choosing_brain.get(),
            interview: self.interview.borrow().as_ref().map(InterviewModel::view),
            listening,
            heard: String::new(),
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.beat.get().is_some_and(|beat| beat != Beat::Hello)
    }

    pub fn access_granted(&self) -> bool {
        self.permissions
            .get()
            .is_some_and(|permissions| permissions.accessibility && usable(permissions.screen_recording))
    }

    pub fn interview_model(&self, make: impl FnOnce() -> InterviewModel) -> InterviewModel {
        if let Some(interview) = self.interview.borrow().as_ref()
            && interview.step() != perry_contract::state::onboarding::InterviewStep::Done
        {
            return interview.clone();
        }
        let model = make();
        *self.interview.borrow_mut() = Some(model.clone());
        model
    }

    pub fn start(&self, resume: bool) {
        *self.interview.borrow_mut() = None;
        let saved = if resume {
            self.defaults
                .as_deref()
                .and_then(|defaults| ONBOARDING_BEAT.get(defaults))
                .and_then(|raw| beat_from_raw(&raw))
        } else {
            None
        };
        if let Some(defaults) = &self.defaults {
            ONBOARDING_DISMISSED.reset(defaults.as_ref());
        }
        self.first_answer_marked.set(false);
        (self.effects.mark)("onboarding.start");
        self.enter(saved.unwrap_or(Beat::Hello), Direction::Forward);
    }

    pub fn skip(&self) {
        let Some(beat) = self.beat.get() else { return };
        if let Some(interview) = self.interview() {
            interview.cancel_import();
        }
        match neighbor(beat, 1) {
            Some(next) => self.enter(next, Direction::Forward),
            None => self.finish(false),
        }
    }

    pub fn accept_name(&self, name: &str) {
        if self.beat.get() != Some(Beat::Hello) {
            return;
        }
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            (self.effects.save_name)(trimmed);
        }
        self.skip();
    }

    pub fn go_back(&self) {
        if self.choosing_brain.get() {
            return self.set_choosing_brain(false);
        }
        let Some(previous) = self.beat.get().filter(|_| self.can_go_back()).and_then(|beat| neighbor(beat, -1)) else {
            return;
        };
        self.enter(previous, Direction::Backward);
    }

    pub fn close(&self) {
        if self.beat.get().is_none() {
            return;
        }
        if let Some(defaults) = &self.defaults {
            ONBOARDING_DISMISSED.set(defaults.as_ref(), true);
        }
        self.stop();
        (self.effects.dismiss)();
    }

    pub fn stop(&self) {
        self.beat.set(None);
        self.changed();
    }

    pub fn note_talk_turn_completed(&self) {
        if self.beat.get().is_none() || self.first_answer_marked.get() {
            return;
        }
        self.first_answer_marked.set(true);
        (self.effects.mark)("onboarding.first_answer");
    }

    pub async fn grant(&self, pane: PrivacyPane) {
        if self.beat.get() != Some(Beat::Access) {
            return;
        }
        if pane == PrivacyPane::ScreenRecording {
            (self.effects.say)("Once you allow this, I’ll restart and we’ll carry on.").await;
        }
        (self.effects.grant)(pane).await;
        self.refresh_permissions().await;
    }

    pub async fn introduce_access(&self) {
        if self.beat.get() != Some(Beat::Access) || self.access_granted() {
            return;
        }
        (self.effects.say)(if cfg!(target_os = "macos") {
            "I need two permissions in System Settings. I’ll show you where."
        } else if cfg!(windows) {
            "I need microphone access in Windows Settings. I’ll show you where."
        } else {
            "I need a few permissions. Your desktop asks for each one; I’ll show you where."
        })
        .await;
    }

    pub async fn refresh_permissions(&self) {
        if self.beat.get() != Some(Beat::Access) || self.is_refreshing_permissions.get() {
            return;
        }
        self.is_refreshing_permissions.set(true);
        let is_first_probe = self.permissions.get().is_none();
        let snapshot = (self.effects.permission_probe)().await;
        self.is_refreshing_permissions.set(false);
        if self.beat.get() != Some(Beat::Access) {
            return;
        }
        self.permissions.set(Some(snapshot));
        self.changed();
        if is_first_probe && self.direction.get() == Direction::Forward && self.access_granted() {
            self.skip();
        }
    }

    pub fn begin_first_task(&self) {
        if self.beat.get() == Some(Beat::FirstGoal) {
            self.finish(true);
        }
    }

    fn finish(&self, keep_notch_open: bool) {
        let interview = self.interview.borrow_mut().take();
        if let Some(interview) = interview {
            interview.cancel();
        }
        self.stop();
        if let Some(defaults) = &self.defaults {
            ONBOARDING_BEAT.reset(defaults.as_ref());
        }
        (self.effects.mark)("onboarding.finish");
        (self.effects.finish)(keep_notch_open);
    }

    fn enter(&self, next: Beat, direction: Direction) {
        self.direction.set(direction);
        self.choosing_brain.set(false);
        self.beat.set(Some(next));
        self.permissions.set(None);
        if let Some(defaults) = &self.defaults {
            ONBOARDING_BEAT.set(defaults.as_ref(), Some(raw_value(next).to_owned()));
        }
        (self.effects.mark)(mark(next));
        self.changed();
    }
}

fn neighbor(beat: Beat, step: isize) -> Option<Beat> {
    let index = BEATS.iter().position(|candidate| *candidate == beat)? as isize + step;
    usize::try_from(index).ok().and_then(|index| BEATS.get(index).copied())
}
