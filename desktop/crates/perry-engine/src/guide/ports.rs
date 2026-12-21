//! `GuideSessionPorts`: what the guide coordinator asks of the rest of the app.

use std::rc::Rc;

use perry_contract::ui::Cue;
use perry_drivers::models::screen::ScreenTargetHint;
use perry_guide::guide_engine::GuidePresentation;
use perry_guide::guide_support::EverythingViewPlan;
use perry_overlay::state::BuddyState;
use perry_platform::geometry::Rect;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideSpeechIdentity {
    pub guide_id: Uuid,
    pub scope_id: Uuid,
    pub step_id: Option<Uuid>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GuideHandoff {
    pub thread_id: Uuid,
    pub goal: String,
    pub target: ScreenTargetHint,
}

pub type Speak = Rc<dyn Fn(&str, &GuideSpeechIdentity)>;

/// `GuideSessionOutput` and `GuideSessionContext`, as closures the app fills in.
#[derive(Clone)]
pub struct GuideOutput {
    pub show_overlay: Rc<dyn Fn()>,
    pub stop_spatial_input: Rc<dyn Fn()>,
    pub set_status: Rc<dyn Fn(&str)>,
    pub speak: Speak,
    pub play: Rc<dyn Fn(Cue)>,
    pub present: Rc<dyn Fn(&GuidePresentation)>,
    pub set_buddy_state: Rc<dyn Fn(BuddyState)>,
    pub interactive_frames: Rc<dyn Fn() -> Vec<Rect>>,
    pub show_full_path: Rc<dyn Fn(&EverythingViewPlan)>,
    pub clear_presentation: Rc<dyn Fn()>,
    pub clear_full_path: Rc<dyn Fn()>,
    pub request_take_over: Rc<dyn Fn(GuideHandoff)>,
    pub is_speaking: Rc<dyn Fn() -> bool>,
    pub target_hint: Rc<dyn Fn() -> ScreenTargetHint>,
    pub app_bundle_id: crate::talk::capture::BundleIdLookup,
    pub spatial_region_description: Rc<dyn Fn() -> Option<String>>,
}

impl Default for GuideOutput {
    fn default() -> Self {
        Self {
            show_overlay: Rc::new(|| {}),
            stop_spatial_input: Rc::new(|| {}),
            set_status: Rc::new(|_| {}),
            speak: Rc::new(|_, _| {}),
            play: Rc::new(|_| {}),
            present: Rc::new(|_| {}),
            set_buddy_state: Rc::new(|_| {}),
            interactive_frames: Rc::new(Vec::new),
            show_full_path: Rc::new(|_| {}),
            clear_presentation: Rc::new(|| {}),
            clear_full_path: Rc::new(|| {}),
            request_take_over: Rc::new(|_| {}),
            is_speaking: Rc::new(|| false),
            target_hint: Rc::new(ScreenTargetHint::default),
            app_bundle_id: Rc::new(|hint| hint.bundle_id.clone()),
            spatial_region_description: Rc::new(|| None),
        }
    }
}
