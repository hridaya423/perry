//! `SessionPanelPresenter`: where the notch panel sits and how far it is open.

use perry_contract::card::{NotchEntry, NotchPriority};
use perry_overlay::notch_geometry::NotchGeometry;
use perry_overlay::notch_layout::{self, CurrentEntry, Mode, ModeInputs};
use perry_platform::displays::Display;
use perry_platform::geometry::Rect;
use perry_platform::workspace::AppRef;

use crate::notch::expansion::NotchExpansion;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub window: Rect,
    pub visible: Rect,
    pub mode: Mode,
}

/// `notchLayout()`: the fixed window and the drawn notch inside it on `display`.
pub fn layout(
    display: &Display,
    current: Option<&NotchEntry>,
    shows_interaction: bool,
    expansion: &NotchExpansion,
    onboarding_active: bool,
) -> Layout {
    let geometry = NotchGeometry::new(display);
    let window = notch_layout::window_frame(display.frame, geometry.center_x());
    let inputs = ModeInputs {
        shows_interaction,
        current: current.map(|entry| CurrentEntry {
            is_activity: entry.priority == NotchPriority::Activity,
            content_height: entry.content_height,
        }),
        onboarding_height: expansion.onboarding_height.filter(|_| onboarding_active),
        peek_height: expansion.peek_height,
    };
    let shows_peek = expansion.peeking && !onboarding_active;
    let mode = notch_layout::mode(&inputs, shows_peek);
    let size =
        notch_layout::size_with_workspace(mode, geometry.camera_inset(), display.frame.size(), expansion.workspace);
    Layout { window, visible: notch_layout::visible_frame(size, window), mode }
}

/// The panel's own state: its expansion, its screen, and the app to give focus back to.
#[derive(Debug, Clone, Default)]
pub struct SessionPanel {
    pub expansion: NotchExpansion,
    pub screen: Option<String>,
    pub layout: Option<Layout>,
    pub previous_frontmost: Option<AppRef>,
    pub voice_opened_notch: bool,
}

impl SessionPanel {
    /// `isVisible`: shown and its content drawn.
    pub fn is_visible(&self) -> bool {
        self.expansion.content_shown
    }

    /// `frame`: the drawn notch while it is visible.
    pub fn frame(&self) -> Option<Rect> {
        self.is_visible().then(|| self.layout.map(|layout| layout.visible)).flatten()
    }

    /// `show(window:visible:activate:)` and `expand()`: the shell animates; the state is open at once.
    pub fn show(&mut self, layout: Layout) {
        self.layout = Some(layout);
        self.expansion.open = true;
        self.expansion.content_shown = true;
    }

    /// `hide`: closes, forgets the peeked conversation, and returns the app to reactivate.
    pub fn hide(&mut self) -> Option<AppRef> {
        self.expansion.content_shown = false;
        self.expansion.open = false;
        self.expansion.peek_thread = None;
        self.previous_frontmost.take()
    }
}
