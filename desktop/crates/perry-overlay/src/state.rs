//! The overlay slice: what the native overlay and the notch's eyes draw.
//! `perry-contract` re-exports these types.

use perry_platform::geometry::{Point, Rect, Size};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

/// `PerryBuddyState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BuddyState {
    #[default]
    Idle,
    Listening,
    Thinking,
    Guiding,
    Acting,
    AwaitingApproval,
    Success,
    Blocked,
}

impl BuddyState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Ready",
            Self::Listening => "Listening",
            Self::Thinking => "Thinking",
            Self::Guiding => "Guiding",
            Self::Acting => "Acting",
            Self::AwaitingApproval => "Waiting for approval",
            Self::Success => "Done",
            Self::Blocked => "Blocked",
        }
    }
}

/// `PerryVoicePhase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum VoicePhase {
    #[default]
    Idle,
    Listening,
    Processing,
    Responding,
}

/// `PerryExternalCursor`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ExternalCursor {
    pub id: Uuid,
    pub location: Point,
    pub caption: Option<String>,
    pub accent_hex: Option<String>,
}

/// `PerryGuidanceOverlayKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum GuidanceKind {
    Scribble,
    Rectangle,
    Ellipse,
}

/// `PerryGuidanceStyle`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct GuidanceStyle {
    pub accent_hex: Option<String>,
    pub line_width: f64,
    pub fill_opacity: f64,
    pub caption: Option<String>,
}

/// `PerryGuidanceOverlay`. `created_at` is Unix seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct GuidanceOverlay {
    pub id: Uuid,
    pub kind: GuidanceKind,
    pub points: Vec<Point>,
    pub rect: Option<Rect>,
    pub style: GuidanceStyle,
    pub duration: f64,
    pub created_at: f64,
    pub nearby_controls: Option<Vec<Rect>>,
}

/// `NotchEyeMood`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EyeMood {
    #[default]
    Resting,
    Listening,
    Working,
    NeedsYou,
    Asleep,
}

impl EyeMood {
    pub const ALL: [EyeMood; 5] =
        [EyeMood::Resting, EyeMood::Listening, EyeMood::Working, EyeMood::NeedsYou, EyeMood::Asleep];

    /// `NotchEyeMood.init(_:)` (`App/Notch/NotchEyes.swift:8-16`).
    pub fn from_mood(mood: crate::character::Mood) -> Self {
        use crate::character::Mood;
        match mood {
            Mood::Listening => Self::Listening,
            Mood::Thinking | Mood::Speaking | Mood::Working => Self::Working,
            Mood::NeedsYou => Self::NeedsYou,
            Mood::Sleeping => Self::Asleep,
            Mood::Resting | Mood::Celebrating => Self::Resting,
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Listening | Self::Working | Self::NeedsYou)
    }
}

/// `NotchEyesModel`'s published values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Eyes {
    pub mood: EyeMood,
    pub lid: f64,
    pub look: Size,
    pub swollen: bool,
}

impl Default for Eyes {
    fn default() -> Self {
        Self { mood: EyeMood::Resting, lid: 1.0, look: Size::default(), swollen: false }
    }
}

/// `PerryCursorState` plus `OverlayPointer` and the notch eyes.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
pub struct OverlayState {
    pub buddy_state: BuddyState,
    pub task_bubble_text: Option<String>,
    pub voice_state: VoicePhase,
    pub audio_power_level: f64,
    pub detected_element_location: Option<Point>,
    pub detected_element_frame: Option<Rect>,
    pub agent_task_bubble_text: Option<String>,
    pub external_cursors: Vec<ExternalCursor>,
    pub guidance_overlays: Vec<GuidanceOverlay>,
    pub circle_live_points: Vec<Point>,
    pub circle_snapped_rect: Option<Rect>,
    pub circle_snap_label: Option<String>,
    pub control_glow_rect: Option<Rect>,
    pub control_glow_label: Option<String>,
    pub overlay_visible: bool,
    pub panel_screen_frame: Option<Rect>,
    pub pointer_position: Point,
    pub pointer_on_screen: bool,
    pub eyes: Eyes,
    /// `expireTaskBubble(after:)`'s pending deadline (Unix seconds) and the
    /// text it clears. Engine-side only.
    #[serde(skip)]
    #[ts(skip)]
    pub task_bubble_expiry: Option<(f64, Option<String>)>,
}

impl OverlayState {
    /// Sets `task_bubble_text` and cancels a pending expiry, as the Swift
    /// property's `didSet` does (`PerryTypes.swift:89-91`).
    pub fn set_task_bubble_text(&mut self, text: Option<String>) {
        self.task_bubble_text = text;
        self.task_bubble_expiry = None;
    }

    /// `expireTaskBubble(after:)` (`PerryTypes.swift:113-122`): clear the
    /// bubble `seconds` from `now` unless its text changed meanwhile.
    pub fn expire_task_bubble(&mut self, seconds: f64, now: f64) {
        self.task_bubble_expiry = Some((now + seconds, self.task_bubble_text.clone()));
    }

    /// `dismissMarks(at:)` (`PerryTypes.swift:124-129`): a click within 24
    /// points sideways and 48 points vertically of a mark removes it.
    pub fn dismiss_marks(&mut self, point: Point) {
        self.guidance_overlays.retain(|overlay| {
            !overlay
                .screen_bounds()
                .is_some_and(|bounds| crate::theme::rect::inset(bounds, -24.0, -48.0).contains(point))
        });
    }

    /// Applies every expiry due at `now`: marks whose `created_at + duration`
    /// has passed (`PerryTypes.swift:131-141`) and the task bubble. Returns
    /// whether anything changed.
    pub fn expire(&mut self, now: f64) -> bool {
        let before = self.guidance_overlays.len();
        self.guidance_overlays.retain(|overlay| overlay.created_at + overlay.duration > now);
        let mut changed = before != self.guidance_overlays.len();
        if let Some((deadline, text)) = self.task_bubble_expiry.take() {
            if deadline > now {
                self.task_bubble_expiry = Some((deadline, text));
            } else if self.task_bubble_text == text {
                changed |= self.task_bubble_text.is_some();
                self.task_bubble_text = None;
            }
        }
        changed
    }

    /// The next time `expire` has work to do.
    pub fn next_expiry(&self) -> Option<f64> {
        self.guidance_overlays
            .iter()
            .map(|overlay| overlay.created_at + overlay.duration)
            .chain(self.task_bubble_expiry.as_ref().map(|(deadline, _)| *deadline))
            .reduce(f64::min)
    }
}
