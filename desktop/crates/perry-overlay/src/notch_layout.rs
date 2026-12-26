//! `NotchLayout` (`App/Notch/NotchLayout.swift`): the notch's mode and size.

use perry_platform::displays::Display;
use perry_platform::geometry::{Rect, Size};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::notch_geometry::{self, NotchGeometry};

/// `NotchLayout.Mode`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(rename = "LayoutMode")]
pub enum Mode {
    Peek { content: Option<f64> },
    Focused { content: Option<f64> },
    Onboarding { content: Option<f64> },
    Workspace,
}

/// `NotchLayout.Metrics`. With no camera housing, `closed` is the hover zone's size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub camera_inset: f64,
    pub screen: Size,
    pub closed: Size,
}

impl Metrics {
    /// `PERRY_LAB_NOTCH_INSET` (debug builds) fakes a 200-point notch of that height.
    pub fn new(display: Option<&Display>, lab_notch_inset: Option<f64>) -> Self {
        let geometry = display.map(NotchGeometry::new);
        let mut metrics = Self {
            camera_inset: geometry.as_ref().map_or(24.0, NotchGeometry::camera_inset),
            screen: display.map_or(Size::default(), |d| d.frame.size()),
            closed: geometry.as_ref().map_or(Size::new(120.0, 24.0), |g| g.zone().size()),
        };
        if let Some(inset) = lab_notch_inset {
            metrics.camera_inset = inset;
            metrics.closed = Size::new(200.0, inset);
        }
        metrics
    }
}

pub const SHADOW_PADDING: f64 = 48.0;
pub const TOP_INSET: f64 = 12.0;
pub const BOTTOM_INSET: f64 = 16.0;
pub const CONTENT_INSET: f64 = 18.0;
pub const PEEK_INSET: f64 = 24.0;
pub const PEEK_WIDTH: f64 = 480.0;
pub const INTERACTION_BAR: f64 = 30.0;
pub const ONBOARDING_WIDTH: f64 = 560.0;

/// What `NotchLayout.mode` reads from `NotchPresentation` and `NotchExpansion`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ModeInputs {
    pub shows_interaction: bool,
    /// The current entry: whether its priority is `.activity`, and its measured height.
    pub current: Option<CurrentEntry>,
    pub onboarding_height: Option<f64>,
    pub peek_height: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurrentEntry {
    pub is_activity: bool,
    pub content_height: Option<f64>,
}

/// `NotchLayout.mode(_:expansion:showsPeek:)`.
pub fn mode(inputs: &ModeInputs, shows_peek: bool) -> Mode {
    if inputs.shows_interaction
        && let Some(entry) = inputs.current
        && !(shows_peek && entry.is_activity)
    {
        return Mode::Focused { content: entry.content_height };
    }
    if let Some(height) = inputs.onboarding_height {
        return Mode::Onboarding { content: Some(height) };
    }
    if shows_peek { Mode::Peek { content: inputs.peek_height } } else { Mode::Workspace }
}

pub fn cap(screen: Size) -> Size {
    Size::new(800f64.min(screen.width - 64.0), (screen.height * 0.62).min(540.0))
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Workspace {
    Home(f64),
    Settings(f64),
    #[default]
    Other,
}

pub fn size(mode: Mode, camera_inset: f64, screen: Size) -> Size {
    size_with_workspace(mode, camera_inset, screen, Workspace::Other)
}

pub fn size_with_workspace(mode: Mode, camera_inset: f64, screen: Size, workspace: Workspace) -> Size {
    let cap = cap(screen);
    let (width, height) = match mode {
        Mode::Peek { content } => {
            (PEEK_WIDTH, content.map_or(320.0, |c| (camera_inset + TOP_INSET + c + BOTTOM_INSET).clamp(120.0, 440.0)))
        }
        Mode::Focused { content } => {
            (440.0, content.map_or(340.0, |c| (camera_inset + INTERACTION_BAR + c + BOTTOM_INSET).clamp(120.0, 340.0)))
        }
        Mode::Onboarding { content } => {
            (ONBOARDING_WIDTH, content.map_or(520.0, |c| (camera_inset + c + BOTTOM_INSET).max(120.0)))
        }
        Mode::Workspace => match workspace {
            Workspace::Home(content) => (560.0, (camera_inset + content).max(120.0)),
            Workspace::Settings(content) => (620.0, (camera_inset + content).clamp(220.0, 520.0)),
            Workspace::Other => (780.0, 520.0),
        },
    };
    Size::new(width.min(cap.width), height.min(cap.height))
}

/// `NotchLayout.windowFrame(screen:centerX:)`: the fixed panel, the cap plus
/// shadow padding, hanging from the screen's top edge.
pub fn window_frame(screen: Rect, center_x: f64) -> Rect {
    let cap = cap(screen.size());
    notch_geometry::panel_frame(
        Size::new(cap.width + SHADOW_PADDING * 2.0, cap.height + SHADOW_PADDING),
        screen,
        center_x,
    )
}

/// `NotchLayout.visibleFrame(_:in:)`: the drawn notch, top-centred in the
/// window. Top-left coordinates, so it starts at the window's top.
pub fn visible_frame(size: Size, window: Rect) -> Rect {
    Rect::new(window.mid_x() - size.width / 2.0, window.min_y(), size.width, size.height)
}
