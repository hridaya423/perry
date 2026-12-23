//! `AppState`: everything the shell renders, as one struct per slice.
//! A package adds fields only in its own slice file.

pub mod activity;
pub mod background_tasks;
pub mod brain;
pub mod connectors;
pub mod guide_controls;
pub mod home;
pub mod notch;
pub mod onboarding;
pub mod overlay;
pub mod permission_guide;
pub mod routine_review;
pub mod session;
pub mod settings;
pub mod talk;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SliceId {
    Session,
    Notch,
    Activity,
    GuideControls,
    RoutineReview,
    Talk,
    Overlay,
    Home,
    BackgroundTasks,
    Brain,
    Onboarding,
    PermissionGuide,
    Connectors,
    Settings,
}

impl SliceId {
    pub const ALL: [SliceId; 14] = [
        Self::Session,
        Self::Notch,
        Self::Activity,
        Self::GuideControls,
        Self::RoutineReview,
        Self::Talk,
        Self::Overlay,
        Self::Home,
        Self::BackgroundTasks,
        Self::Brain,
        Self::Onboarding,
        Self::PermissionGuide,
        Self::Connectors,
        Self::Settings,
    ];
}

/// One slice's value, tagged with its ID.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "slice", content = "value", rename_all = "snake_case")]
pub enum SliceValue {
    Session(Box<session::SessionSlice>),
    Notch(Box<notch::NotchSlice>),
    Activity(Box<activity::ActivitySlice>),
    GuideControls(Box<guide_controls::GuideControlsSlice>),
    RoutineReview(Box<routine_review::RoutineReviewSlice>),
    Talk(Box<talk::TalkSlice>),
    Overlay(Box<overlay::OverlayState>),
    Home(Box<home::HomeSlice>),
    BackgroundTasks(Box<background_tasks::BackgroundTasksSlice>),
    Brain(Box<brain::BrainSlice>),
    Onboarding(Box<onboarding::OnboardingSlice>),
    PermissionGuide(Box<permission_guide::PermissionGuideSlice>),
    Connectors(Box<connectors::ConnectorsSlice>),
    Settings(Box<settings::SettingsSlice>),
}

impl SliceValue {
    pub fn id(&self) -> SliceId {
        match self {
            Self::Session(_) => SliceId::Session,
            Self::Notch(_) => SliceId::Notch,
            Self::Activity(_) => SliceId::Activity,
            Self::GuideControls(_) => SliceId::GuideControls,
            Self::RoutineReview(_) => SliceId::RoutineReview,
            Self::Talk(_) => SliceId::Talk,
            Self::Overlay(_) => SliceId::Overlay,
            Self::Home(_) => SliceId::Home,
            Self::BackgroundTasks(_) => SliceId::BackgroundTasks,
            Self::Brain(_) => SliceId::Brain,
            Self::Onboarding(_) => SliceId::Onboarding,
            Self::PermissionGuide(_) => SliceId::PermissionGuide,
            Self::Connectors(_) => SliceId::Connectors,
            Self::Settings(_) => SliceId::Settings,
        }
    }
}

/// Every slice at once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AppState {
    pub session: session::SessionSlice,
    pub notch: notch::NotchSlice,
    pub activity: activity::ActivitySlice,
    pub guide_controls: guide_controls::GuideControlsSlice,
    pub routine_review: routine_review::RoutineReviewSlice,
    pub talk: talk::TalkSlice,
    pub overlay: overlay::OverlayState,
    pub home: home::HomeSlice,
    pub background_tasks: background_tasks::BackgroundTasksSlice,
    pub brain: brain::BrainSlice,
    pub onboarding: onboarding::OnboardingSlice,
    pub permission_guide: permission_guide::PermissionGuideSlice,
    pub connectors: connectors::ConnectorsSlice,
    pub settings: settings::SettingsSlice,
}

impl AppState {
    /// A fresh state: every slice at its default, with `settings` as given.
    pub fn new(settings: settings::SettingsSlice) -> Self {
        Self {
            session: Default::default(),
            notch: Default::default(),
            activity: Default::default(),
            guide_controls: Default::default(),
            routine_review: Default::default(),
            talk: Default::default(),
            overlay: Default::default(),
            home: Default::default(),
            background_tasks: Default::default(),
            brain: Default::default(),
            onboarding: Default::default(),
            permission_guide: Default::default(),
            connectors: Default::default(),
            settings,
        }
    }

    pub fn slice(&self, id: SliceId) -> SliceValue {
        match id {
            SliceId::Session => SliceValue::Session(Box::new(self.session.clone())),
            SliceId::Notch => SliceValue::Notch(Box::new(self.notch.clone())),
            SliceId::Activity => SliceValue::Activity(Box::new(self.activity.clone())),
            SliceId::GuideControls => SliceValue::GuideControls(Box::new(self.guide_controls.clone())),
            SliceId::RoutineReview => SliceValue::RoutineReview(Box::new(self.routine_review.clone())),
            SliceId::Talk => SliceValue::Talk(Box::new(self.talk.clone())),
            SliceId::Overlay => SliceValue::Overlay(Box::new(self.overlay.clone())),
            SliceId::Home => SliceValue::Home(Box::new(self.home.clone())),
            SliceId::BackgroundTasks => SliceValue::BackgroundTasks(Box::new(self.background_tasks.clone())),
            SliceId::Brain => SliceValue::Brain(Box::new(self.brain.clone())),
            SliceId::Onboarding => SliceValue::Onboarding(Box::new(self.onboarding.clone())),
            SliceId::PermissionGuide => SliceValue::PermissionGuide(Box::new(self.permission_guide.clone())),
            SliceId::Connectors => SliceValue::Connectors(Box::new(self.connectors.clone())),
            SliceId::Settings => SliceValue::Settings(Box::new(self.settings.clone())),
        }
    }

    /// Replaces one slice. The shell applies `perry:state` events with this.
    pub fn apply(&mut self, value: SliceValue) {
        match value {
            SliceValue::Session(value) => self.session = *value,
            SliceValue::Notch(value) => self.notch = *value,
            SliceValue::Activity(value) => self.activity = *value,
            SliceValue::GuideControls(value) => self.guide_controls = *value,
            SliceValue::RoutineReview(value) => self.routine_review = *value,
            SliceValue::Talk(value) => self.talk = *value,
            SliceValue::Overlay(value) => self.overlay = *value,
            SliceValue::Home(value) => self.home = *value,
            SliceValue::BackgroundTasks(value) => self.background_tasks = *value,
            SliceValue::Brain(value) => self.brain = *value,
            SliceValue::Onboarding(value) => self.onboarding = *value,
            SliceValue::PermissionGuide(value) => self.permission_guide = *value,
            SliceValue::Connectors(value) => self.connectors = *value,
            SliceValue::Settings(value) => self.settings = *value,
        }
    }
}
