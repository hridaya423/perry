//! The overlay on real screens: one full-screen surface per display for the
//! companion, guide glow, ink, captions and ghost cursors, plus one small
//! panel per display for the resting eyes. The shell owns the clock: it calls
//! `render` when state changes and again at the returned wake time, never on a
//! fixed tick, so nothing is drawn while nothing moves.

use perry_platform::displays::Display;
use perry_platform::geometry::{Point, Rect, Size};
use perry_platform::overlay::{OverlaySurface, OverlaySurfaces, font};
use perry_platform::service::ServiceResult;

use crate::caption_layer::estimated_width;
use crate::companion_follower::OverlayScene;
use crate::eyes::NotchEyes;
use crate::state::{EyeMood, OverlayState};

/// The height of the eyes plate on a screen without a notch: the Mac's menu
/// bar fallback (`App/Notch/NotchGeometry.swift:30-31`).
pub const PLATE_HEIGHT: f64 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostOptions {
    /// Plan section 8 decision 2: a 120 x 24 tab with eyes at rest.
    pub resting_tab: bool,
    /// The preference "Show Perry's eyes in the notch".
    pub show_eyes: bool,
    /// `PERRY_ALLOW_SCREEN_CAPTURE`: leave the surfaces in screenshots.
    pub allow_capture: bool,
    pub seed: u64,
}

impl Default for HostOptions {
    fn default() -> Self {
        Self { resting_tab: true, show_eyes: true, allow_capture: false, seed: 0x5EED }
    }
}

/// Caption widths in the font the surfaces draw with, else the estimate.
pub fn measure(text: &str, size: f64, weight: u16) -> f64 {
    font::measure(text, size, weight).unwrap_or_else(|| estimated_width(text, size, weight))
}

struct Screen {
    display_id: String,
    scene: OverlayScene,
    overlay: Box<dyn OverlaySurface>,
    overlay_shown: bool,
    eyes: NotchEyes,
    eyes_panel: Box<dyn OverlaySurface>,
    eyes_size: Size,
}

pub struct OverlayHost {
    screens: Vec<Screen>,
    show_eyes: bool,
}

/// Where the eyes panel sits on `display`: top centre.
pub fn eyes_panel_frame(display: &Display, eyes: &NotchEyes) -> Rect {
    let size = eyes.panel_size(PLATE_HEIGHT);
    Rect::new(display.frame.x + (display.frame.width - size.width) / 2.0, display.frame.y, size.width, size.height)
}

impl OverlayHost {
    /// Surfaces for every display. Rebuild the host when the displays change.
    pub fn new(
        surfaces: &dyn OverlaySurfaces,
        displays: &[Display],
        mouse: Point,
        now: f64,
        options: HostOptions,
    ) -> ServiceResult<Self> {
        let mut screens = Vec::with_capacity(displays.len());
        for (index, display) in displays.iter().enumerate() {
            let mut eyes = NotchEyes::new(None, options.seed.wrapping_add(index as u64));
            if options.resting_tab {
                eyes = eyes.with_resting_tab();
            }
            eyes.start(now);
            let panel = eyes_panel_frame(display, &eyes);
            let mut overlay = surfaces.create(&display.id)?;
            let mut eyes_panel = surfaces.create_panel(&display.id, panel)?;
            if !options.allow_capture {
                let _ = overlay.exclude_from_capture(true);
                let _ = eyes_panel.exclude_from_capture(true);
            }
            eyes_panel.set_visible(options.show_eyes);
            screens.push(Screen {
                display_id: display.id.clone(),
                scene: OverlayScene::new(display.clone(), mouse),
                overlay,
                overlay_shown: false,
                eyes,
                eyes_panel,
                eyes_size: panel.size(),
            });
        }
        Ok(Self { screens, show_eyes: options.show_eyes })
    }

    pub fn pointer_moved(&mut self, location: Point) {
        for screen in &mut self.screens {
            screen.scene.pointer_moved(location);
        }
    }

    pub fn set_eye_mood(&mut self, mood: EyeMood, now: f64) {
        for screen in &mut self.screens {
            screen.eyes.set_mood(mood, now);
        }
    }

    /// The pointer entered or left the notch hover zone of `display_id`.
    pub fn hover_eyes(&mut self, display_id: &str, inside: bool, now: f64) {
        for screen in self.screens.iter_mut().filter(|s| s.display_id == display_id) {
            screen.eyes.hover(inside, now);
        }
    }

    /// Screens asleep, session locked, low power and reduced motion pause blinking.
    pub fn eyes_mut(&mut self) -> impl Iterator<Item = &mut NotchEyes> {
        self.screens.iter_mut().map(|s| &mut s.eyes)
    }

    pub fn show_eyes(&mut self, show: bool) {
        self.show_eyes = show;
        for screen in &mut self.screens {
            screen.eyes_panel.set_visible(show);
        }
    }

    /// Draws what changed at `now` and returns when to call again; `None`
    /// means nothing moves until the state, pointer or mood changes.
    pub fn render(&mut self, state: &OverlayState, now: f64) -> ServiceResult<Option<f64>> {
        let mut wake: Option<f64> = None;
        for screen in &mut self.screens {
            let frame = screen.scene.frame(state, now, &measure);
            if let Some(list) = frame.list {
                let empty = list.items.is_empty();
                screen.overlay.submit(list)?;
                if screen.overlay_shown == empty {
                    screen.overlay_shown = !empty;
                    screen.overlay.set_visible(!empty);
                }
            }
            if self.show_eyes
                && let Some(list) = screen.eyes.frame(screen.eyes_size.width, PLATE_HEIGHT, now)
            {
                screen.eyes_panel.submit(list)?;
            }
            let eyes_wake = if self.show_eyes { screen.eyes.next_wake(now) } else { None };
            wake = [wake, frame.next_wake, eyes_wake].into_iter().flatten().reduce(f64::min);
        }
        Ok(wake)
    }
}
