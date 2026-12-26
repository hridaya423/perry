//! `OnboardingCoordinator` and `FirstGoal`: runs onboarding once, wires the director's effects to
//! the rest of the app and routes the first goal into Home.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use perry_contract::state::home::ComposerMode;
use perry_contract::state::onboarding::{Beat, OnboardingSlice, PermissionSnapshot};
use perry_platform::defaults::Defaults;
use perry_platform::permissions::PermissionStatus;

use crate::onboarding::director::{DirectorEffects, OnboardingDirector};
use crate::onboarding::interview::{InterviewModel, heard_yes};
use crate::onboarding::listener::InterviewListener;
use crate::permissions::grant_monitor::{GrantStatus, PrivacyPane};
use crate::preferences::{ONBOARDING_COMPLETED, ONBOARDING_DISMISSED, OPEN_AT_LOGIN};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstGoal {
    Guide { app: String },
    Ask,
    Make,
}

pub const MAKE_VERBS: [&str; 7] = ["write ", "make ", "build ", "create ", "draft ", "design ", "plan "];

fn names_app(goal: &str, app: &str) -> bool {
    let goal = goal.to_lowercase();
    let app = app.to_lowercase();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    goal.match_indices(&app).any(|(start, _)| {
        !word(goal[..start].chars().next_back()) && !word(goal[start + app.len()..].chars().next()) && !app.is_empty()
    })
}

impl FirstGoal {
    pub fn route(goal: &str, installed_apps: &[String]) -> Self {
        let named = installed_apps.iter().filter(|app| names_app(goal, app)).max_by_key(|app| app.chars().count());
        if let Some(app) = named {
            return Self::Guide { app: app.clone() };
        }
        let lowered = goal.to_lowercase();
        if MAKE_VERBS.iter().any(|verb| lowered.starts_with(verb)) { Self::Make } else { Self::Ask }
    }

    pub fn request(saved: &str, route: &FirstGoal) -> String {
        if *route == Self::Make { saved.to_owned() } else { format!("I want to learn {saved}.") }
    }

    pub fn needs_screen(&self) -> bool {
        *self != Self::Ask
    }

    pub fn mode(&self) -> ComposerMode {
        match self {
            Self::Guide { .. } => ComposerMode::Guide,
            Self::Ask => ComposerMode::Ask,
            Self::Make => ComposerMode::Task,
        }
    }
}

/// What the first-goal beat does with what the person said, given the goal the interview saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstGoalHeard {
    Start(Option<String>),
    ClearSaved,
    Ignore,
}

pub fn first_goal_heard(text: &str, saved: &str) -> FirstGoalHeard {
    let words = text.trim();
    if words.is_empty() {
        return FirstGoalHeard::Ignore;
    }
    if saved.trim().is_empty() {
        return FirstGoalHeard::Start(Some(words.to_owned()));
    }
    match heard_yes(words) {
        Some(true) => FirstGoalHeard::Start(None),
        Some(false) if words.split(' ').filter(|word| !word.is_empty()).count() <= 2 => FirstGoalHeard::ClearSaved,
        _ => FirstGoalHeard::Start(Some(words.to_owned())),
    }
}

pub struct OnboardingServices {
    pub defaults: Arc<dyn Defaults>,
    pub show_notch: Rc<dyn Fn()>,
    pub collapse_notch: Rc<dyn Fn()>,
    pub set_home_onboarding: Rc<dyn Fn(bool)>,
    pub permission_probe: Rc<dyn Fn() -> LocalBoxFuture<'static, PermissionSnapshot>>,
    pub microphone_status: Rc<dyn Fn() -> PermissionStatus>,
    pub request_microphone: Rc<dyn Fn() -> bool>,
    pub open_privacy: Rc<dyn Fn(PrivacyPane)>,
    pub guide_permission: Rc<dyn Fn(PrivacyPane) -> LocalBoxFuture<'static, GrantStatus>>,
    pub relaunch: Rc<dyn Fn()>,
    pub speak_and_wait: super::Say,
    pub save_profile_field: super::SaveField,
    pub profile_field: super::ReadField,
    pub set_login_item: Rc<dyn Fn(bool)>,
    pub mark: Rc<dyn Fn(&'static str)>,
    pub make_interview: Rc<dyn Fn(&str) -> InterviewModel>,
    pub installed_apps: Rc<dyn Fn() -> Vec<String>>,
    pub screen_recording_usable: Rc<dyn Fn() -> bool>,
    pub start_conversation: super::StartConversation,
    pub listener: InterviewListener,
    /// Called after every change to the `onboarding` slice.
    pub changed: Rc<dyn Fn(&OnboardingSlice)>,
    /// `false` in debug builds, which never register the login item.
    pub registers_login_item: bool,
}

struct Inner {
    services: OnboardingServices,
    director: RefCell<Option<Rc<OnboardingDirector>>>,
    heard: RefCell<String>,
    listening_for: RefCell<Option<String>>,
    listening_stopped: Cell<bool>,
    generation: Cell<u64>,
}

fn first_goal_title(saved: &str) -> String {
    if saved.is_empty() {
        "What do you want to learn first?".to_owned()
    } else {
        format!("Shall we start with {saved}?")
    }
}

/// Main actor only. Clones share one coordinator.
#[derive(Clone)]
pub struct OnboardingCoordinator {
    inner: Rc<Inner>,
}

impl OnboardingCoordinator {
    pub fn new(services: OnboardingServices) -> Self {
        Self {
            inner: Rc::new(Inner {
                services,
                director: RefCell::new(None),
                heard: RefCell::new(String::new()),
                listening_for: RefCell::new(None),
                listening_stopped: Cell::new(false),
                generation: Cell::new(0),
            }),
        }
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.inner)
    }

    fn upgrade(weak: &Weak<Inner>) -> Option<Self> {
        weak.upgrade().map(|inner| Self { inner })
    }

    pub fn is_parked(defaults: &dyn Defaults) -> bool {
        !ONBOARDING_COMPLETED.get(defaults) && ONBOARDING_DISMISSED.get(defaults)
    }

    pub fn director(&self) -> Option<Rc<OnboardingDirector>> {
        self.inner.director.borrow().clone()
    }

    pub fn slice(&self) -> OnboardingSlice {
        let listening = self.inner.services.listener.is_listening();
        let mut slice = self.director().map(|director| director.slice(listening)).unwrap_or_default();
        slice.heard = self.inner.heard.borrow().clone();
        slice
    }

    pub fn publish(&self) {
        (self.inner.services.changed)(&self.slice());
    }

    pub fn run_if_needed(&self) {
        let defaults = self.inner.services.defaults.as_ref();
        if !ONBOARDING_COMPLETED.get(defaults) && !ONBOARDING_DISMISSED.get(defaults) {
            self.run(false);
        }
    }

    pub fn run(&self, force: bool) {
        if self.director().is_some() && !force {
            return;
        }
        self.start(None, !force);
    }

    pub fn note_talk_turn_completed(&self) {
        if let Some(director) = self.director() {
            director.note_talk_turn_completed();
        }
    }

    /// `runDenied`: onboarding with every permission reported missing, for the debug menu.
    pub fn run_denied(&self) {
        let denied = PermissionSnapshot {
            accessibility: false,
            screen_recording: perry_contract::wire::PermissionState::Denied,
            microphone: perry_contract::wire::PermissionState::Denied,
            input_monitoring: false,
        };
        self.start(Some(Rc::new(move || Box::pin(async move { denied }))), true);
    }

    fn start(
        &self,
        permission_probe: Option<Rc<dyn Fn() -> LocalBoxFuture<'static, PermissionSnapshot>>>,
        resume: bool,
    ) {
        if let Some(director) = self.director() {
            director.stop();
        }
        let services = &self.inner.services;
        let weak = self.weak();
        let grant_weak = weak.clone();
        let changed_weak = weak.clone();
        let dismiss_weak = weak.clone();
        let finish_weak = weak.clone();
        let speak = services.speak_and_wait.clone();
        let save = services.save_profile_field.clone();
        let effects = DirectorEffects {
            permission_probe: permission_probe.unwrap_or_else(|| services.permission_probe.clone()),
            grant: Rc::new(move |pane| {
                let weak = grant_weak.clone();
                Box::pin(async move {
                    if let Some(this) = Self::upgrade(&weak) {
                        this.grant(pane).await;
                    }
                })
            }),
            say: Rc::new(move |text| speak(text)),
            save_name: Rc::new(move |name| save("Name", name)),
            mark: services.mark.clone(),
            dismiss: Rc::new(move || {
                if let Some(this) = Self::upgrade(&dismiss_weak) {
                    this.tear_down(true);
                }
            }),
            finish: Rc::new(move |keep_notch_open| {
                if let Some(this) = Self::upgrade(&finish_weak) {
                    this.finish(keep_notch_open);
                }
            }),
            changed: Rc::new(move || {
                if let Some(this) = Self::upgrade(&changed_weak) {
                    this.publish();
                    if this.director().is_some_and(|director| director.beat().is_some()) {
                        (this.inner.services.show_notch)();
                    }
                    this.sync_first_goal();
                }
            }),
        };
        let director = Rc::new(OnboardingDirector::new(effects, Some(services.defaults.clone())));
        *self.inner.director.borrow_mut() = Some(director.clone());
        (services.set_home_onboarding)(true);
        director.start(resume);
    }

    async fn grant(&self, pane: PrivacyPane) {
        let services = &self.inner.services;
        if pane == PrivacyPane::Microphone {
            if (services.microphone_status)() == PermissionStatus::Denied {
                (services.open_privacy)(pane);
            } else {
                (services.request_microphone)();
            }
            return;
        }
        (services.collapse_notch)();
        if (services.guide_permission)(pane).await == GrantStatus::NeedsRelaunch {
            (services.relaunch)();
            return;
        }
        (services.show_notch)();
    }

    fn finish(&self, keep_notch_open: bool) {
        let services = &self.inner.services;
        let first_completion = !ONBOARDING_COMPLETED.get(services.defaults.as_ref());
        ONBOARDING_COMPLETED.set(services.defaults.as_ref(), true);
        if services.registers_login_item && first_completion && OPEN_AT_LOGIN.get(services.defaults.as_ref()) {
            (services.set_login_item)(true);
        }
        self.tear_down(!keep_notch_open);
    }

    fn tear_down(&self, collapse: bool) {
        *self.inner.director.borrow_mut() = None;
        (self.inner.services.set_home_onboarding)(false);
        self.inner.listening_stopped.set(false);
        self.leave_first_goal();
        self.publish();
        if collapse {
            (self.inner.services.collapse_notch)();
        }
    }

    pub fn interview(&self) -> Option<InterviewModel> {
        let director = self.director()?;
        let make = self.inner.services.make_interview.clone();
        let name = (self.inner.services.profile_field)("Name").unwrap_or_default();
        let interview = director.interview_model(|| make(&name));
        let weak = self.weak();
        interview.set_on_change(move || {
            if let Some(this) = Self::upgrade(&weak) {
                this.publish();
                this.sync_first_goal();
            }
        });
        Some(interview)
    }

    /// The first-goal beat heard `text`; `saved` is the goal its field shows. `ClearSaved` asks
    /// the shell to empty that field.
    pub fn hear_first_goal(&self, text: &str, saved: &str) -> FirstGoalHeard {
        let heard = first_goal_heard(text, saved);
        if let FirstGoalHeard::Start(words) = &heard {
            self.begin_first_task(words.as_deref(), saved);
        }
        heard
    }

    /// Starts the first task from `words`, or from `saved` when there are none. Empty `words` with
    /// no `saved` goal start nothing and stop the first-goal beat from listening instead.
    pub fn begin_first_task(&self, words: Option<&str>, saved: &str) {
        if words.is_some_and(|words| words.trim().is_empty()) && saved.trim().is_empty() {
            return self.stop_first_goal_listening();
        }
        let services = &self.inner.services;
        let installed = (services.installed_apps)();
        let saved = saved.trim();
        let (route, text) = match words.map(str::trim).filter(|words| !words.is_empty()) {
            Some(words) => (FirstGoal::route(words, &installed), words.to_owned()),
            None if !saved.is_empty() => {
                let route = FirstGoal::route(saved, &installed);
                let text = FirstGoal::request(saved, &route);
                (route, text)
            }
            None => return,
        };
        self.stop_first_goal_listening();
        let goal = words.map(str::to_owned).unwrap_or_else(|| saved.to_owned());
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let Some(this) = Self::upgrade(&weak) else { return };
            let services = &this.inner.services;
            if route.needs_screen()
                && !(services.screen_recording_usable)()
                && (services.guide_permission)(PrivacyPane::ScreenRecording).await == GrantStatus::NeedsRelaunch
            {
                (services.save_profile_field)("Learning goal", &goal);
                (services.relaunch)();
                return;
            }
            (services.start_conversation)(&text, route.mode());
            if let Some(director) = this.director() {
                director.begin_first_task();
            }
        });
    }

    /// The person chose to type or to leave: stop listening and keep the beat from listening again.
    pub fn stop_first_goal_listening(&self) {
        self.inner.listening_stopped.set(true);
        self.leave_first_goal();
    }

    fn saved_goal(&self) -> String {
        self.director()
            .and_then(|director| director.interview())
            .map(|interview| interview.facts().goal.trim().to_owned())
            .unwrap_or_default()
    }

    fn set_heard(&self, text: &str) {
        if *self.inner.heard.borrow() == text {
            return;
        }
        *self.inner.heard.borrow_mut() = text.to_owned();
        self.publish();
    }

    fn sync_first_goal(&self) {
        if !self.director().is_some_and(|director| director.beat() == Some(Beat::FirstGoal)) {
            self.inner.listening_stopped.set(false);
            return self.leave_first_goal();
        }
        // Only an explicitly opened interview uses hands-free follow-up.
        if self.inner.listening_stopped.get() || self.director().and_then(|director| director.interview()).is_none() {
            return;
        }
        let saved = self.saved_goal();
        if self.inner.listening_for.borrow().as_deref() != Some(saved.as_str()) {
            self.listen_for_first_goal(saved);
        }
    }

    fn leave_first_goal(&self) {
        self.inner.generation.set(self.inner.generation.get() + 1);
        let was_listening = self.inner.listening_for.borrow_mut().take().is_some();
        if was_listening || self.inner.services.listener.is_listening() {
            self.inner.services.listener.stop();
        }
        self.set_heard("");
    }

    fn listen_for_first_goal(&self, saved: String) {
        self.leave_first_goal();
        let generation = self.inner.generation.get();
        let title = first_goal_title(&saved);
        *self.inner.listening_for.borrow_mut() = Some(saved);
        let speak = self.inner.services.speak_and_wait.clone();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            if weak.upgrade().is_none_or(|inner| inner.generation.get() != generation) {
                return;
            }
            speak(&title).await;
            let Some(this) = Self::upgrade(&weak) else { return };
            if this.inner.generation.get() != generation {
                return;
            }
            let (partial, done) = (weak.clone(), weak.clone());
            this.inner.services.listener.start(
                Rc::new(move |text| {
                    if let Some(this) = Self::upgrade(&partial) {
                        this.set_heard(text);
                    }
                }),
                Rc::new(move |text| {
                    if let Some(this) = Self::upgrade(&done)
                        && this.inner.generation.get() == generation
                    {
                        this.hear(text);
                    }
                }),
            );
        });
    }

    fn hear(&self, text: &str) {
        self.set_heard(text);
        let saved = self.saved_goal();
        if self.hear_first_goal(text, &saved) != FirstGoalHeard::ClearSaved {
            return;
        }
        if let Some(interview) = self.director().and_then(|director| director.interview()) {
            interview.set_facts(perry_contract::state::onboarding::Facts { goal: String::new(), ..interview.facts() });
        }
        self.sync_first_goal();
    }
}
