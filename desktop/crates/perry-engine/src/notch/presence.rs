//! `NotchPresence`: hovering the notch peeks, clicking it opens the conversation, and Escape
//! closes what is open. The shell reports the pointer, clicks and keys; this decides.

use perry_overlay::notch_geometry::NotchGeometry;
use perry_platform::displays::Display;
use perry_platform::geometry::{Point, Rect};

use crate::home::hover_intent::{HomeHoverIntent, HoverAction};

/// `NotchPresence.Surface`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Surface {
    #[default]
    Resting,
    Peeking,
    Open,
}

/// What the engine does after an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceEffect {
    ShowPeek,
    EndPeek,
    FocusPeek,
    OpenConversation,
    CloseHome,
    OpenHome,
    DismissConversation,
}

#[derive(Debug, Default)]
pub struct NotchPresence {
    pub surface: Surface,
    accepting: bool,
    resume_monitoring: bool,
    monitoring: bool,
    inside_zone: bool,
    intent: HomeHoverIntent,
}

impl NotchPresence {
    pub fn new() -> Self {
        Self { accepting: true, ..Self::default() }
    }

    /// `start()`: begin following the pointer.
    pub fn start(&mut self) {
        self.monitoring = true;
    }

    /// `stop()`.
    pub fn stop(&mut self) {
        self.monitoring = false;
        self.inside_zone = false;
        self.intent = HomeHoverIntent::default();
    }

    /// `suspend()`, during maintenance.
    pub fn suspend(&mut self) {
        self.accepting = false;
        self.resume_monitoring = self.monitoring;
        self.stop();
    }

    /// `resume()`.
    pub fn resume(&mut self) {
        self.accepting = true;
        if self.resume_monitoring {
            self.start();
        }
        self.resume_monitoring = false;
    }

    /// The pending hover deadline, in the caller's monotonic seconds.
    pub fn pending_deadline(&self) -> Option<f64> {
        self.intent.pending_deadline()
    }

    /// `showRestingDotIfNeeded`: whether the resting eyes show.
    pub fn shows_resting_eyes(&self, enabled: bool) -> bool {
        enabled && self.monitoring && self.surface == Surface::Resting
    }

    fn zones(&self, displays: &[Display]) -> Option<Vec<Rect>> {
        self.accepting.then(|| displays.iter().map(|display| NotchGeometry::new(display).zone()).collect())
    }

    fn apply(&mut self, action: HoverAction, hover_peek: bool) -> Vec<PresenceEffect> {
        match action {
            HoverAction::ShowPeek if self.accepting && self.surface == Surface::Resting && hover_peek => {
                self.surface = Surface::Peeking;
                vec![PresenceEffect::ShowPeek]
            }
            HoverAction::HidePeek if self.surface == Surface::Peeking => vec![PresenceEffect::EndPeek],
            _ => Vec::new(),
        }
    }

    /// `pointerMoved()`. `peek_frame` is the panel's frame while it peeks.
    pub fn pointer_moved(
        &mut self,
        point: Point,
        displays: &[Display],
        peek_frame: Option<Rect>,
        hover_peek: bool,
        now: f64,
    ) -> Vec<PresenceEffect> {
        if !self.monitoring {
            return Vec::new();
        }
        let Some(zones) = self.zones(displays) else {
            if self.inside_zone {
                self.inside_zone = false;
                let action = self.intent.exited(now);
                return self.apply(action, hover_peek);
            }
            return Vec::new();
        };
        let over_peek = self.surface == Surface::Peeking && peek_frame.is_some_and(|frame| frame.contains(point));
        let inside = zones.iter().any(|zone| zone.contains(point)) || over_peek;
        let mut effects = if over_peek { vec![PresenceEffect::FocusPeek] } else { Vec::new() };
        if inside && !self.inside_zone {
            self.inside_zone = true;
            let action = self.intent.entered(now);
            effects.extend(self.apply(action, hover_peek));
        } else if !inside && self.inside_zone {
            self.inside_zone = false;
            let action = self.intent.exited(now);
            effects.extend(self.apply(action, hover_peek));
        }
        effects
    }

    /// The hover deadline passed.
    pub fn deadline_reached(&mut self, hover_peek: bool, now: f64) -> Vec<PresenceEffect> {
        let action = self.intent.deadline_reached(now);
        self.apply(action, hover_peek)
    }

    /// `mouseDown()`: a click in the notch's click rect opens the conversation.
    pub fn mouse_down(&mut self, point: Point, displays: &[Display]) -> Vec<PresenceEffect> {
        if !self.monitoring || self.zones(displays).is_none() {
            return Vec::new();
        }
        let Some(display) = displays.iter().find(|display| display.frame.contains(point)) else { return Vec::new() };
        if !NotchGeometry::new(display).click_rect().contains(point) || self.surface == Surface::Open {
            return Vec::new();
        }
        self.open_conversation()
    }

    fn open_conversation(&mut self) -> Vec<PresenceEffect> {
        if !self.accepting {
            return Vec::new();
        }
        if self.surface == Surface::Peeking {
            self.surface = Surface::Open;
        }
        self.intent.escape();
        vec![PresenceEffect::OpenConversation]
    }

    /// `engaged()`: a click or a key inside the peeking panel opens it for good.
    pub fn engaged(&mut self) {
        if self.surface == Surface::Peeking {
            self.surface = Surface::Open;
            self.intent.escape();
        }
    }

    /// `endPreview()`, after the engine agreed to end the peek.
    pub fn preview_ended(&mut self) {
        if self.surface == Surface::Peeking {
            self.surface = Surface::Open;
        }
    }

    /// Escape in another app: only cancels a pending hover.
    pub fn escape_elsewhere(&mut self) {
        if self.surface == Surface::Resting {
            self.intent.escape();
        }
    }

    /// Escape in Perry's notch: dismiss the visible conversation, else close Home.
    pub fn escape(&mut self, panel_visible: bool) -> Option<PresenceEffect> {
        if panel_visible {
            return Some(PresenceEffect::DismissConversation);
        }
        if self.surface != Surface::Resting {
            return Some(PresenceEffect::CloseHome);
        }
        self.intent.escape();
        None
    }

    /// Control-Command-Space: toggles Home.
    pub fn toggle_home(&self) -> PresenceEffect {
        if self.surface != Surface::Resting { PresenceEffect::CloseHome } else { PresenceEffect::OpenHome }
    }

    /// `setConversationVisible(_:)`.
    pub fn set_conversation_visible(&mut self, visible: bool) {
        if visible {
            if self.surface != Surface::Peeking {
                self.surface = Surface::Open;
                self.intent.escape();
            }
        } else {
            self.surface = Surface::Resting;
        }
    }

    /// `screenLayoutChanged()`.
    pub fn screen_layout_changed(&mut self) {
        if !self.accepting || !self.monitoring {
            return;
        }
        self.intent.escape();
        self.inside_zone = false;
    }
}
