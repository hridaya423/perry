//! `NotchGeometry` (`App/Notch/NotchGeometry.swift`): the hover zone, click
//! rectangle and panel frame of a screen, in top-left coordinates.
//!
//! Windows and Linux screens have no notch (`Display::has_notch` is false),
//! so the Mac's no-notch rules apply: a 120-point zone, as tall as the top
//! reserved strip (at least 24 points), centred on the top edge.

use perry_platform::displays::Display;
use perry_platform::geometry::{Rect, Size};

pub const EAR: f64 = 26.0;
pub const ZONE_PADDING: f64 = 6.0;

pub struct NotchGeometry<'a> {
    pub screen: &'a Display,
}

impl<'a> NotchGeometry<'a> {
    pub fn new(screen: &'a Display) -> Self {
        Self { screen }
    }

    /// `max(24, safeAreaInsets.top)`, and no screen here has a top inset.
    pub fn camera_inset(&self) -> f64 {
        24.0
    }

    fn top_strip(&self) -> f64 {
        (self.screen.visible_frame.min_y() - self.screen.frame.min_y()).max(24.0)
    }

    pub fn zone(&self) -> Rect {
        let frame = self.screen.frame;
        Rect::new(frame.mid_x() - 60.0, frame.min_y(), 120.0, self.top_strip())
    }

    pub fn click_rect(&self) -> Rect {
        self.zone()
    }

    pub fn center_x(&self) -> f64 {
        self.zone().mid_x()
    }
}

/// `NotchGeometry.panelFrame`: a panel of `size` hanging from the top edge of
/// `screen`, centred on `center_x` and kept inside the screen. Top-left origin,
/// so the panel's top is the screen's top.
pub fn panel_frame(size: Size, screen: Rect, center_x: f64) -> Rect {
    let width = size.width.min(screen.width);
    let height = size.height.min(screen.height);
    let x = (center_x - width / 2.0).max(screen.min_x()).min(screen.max_x() - width);
    Rect::new(x, screen.min_y(), width, height)
}
