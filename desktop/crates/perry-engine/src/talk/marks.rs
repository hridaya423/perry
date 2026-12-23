//! `App/Talk/TalkMarks.swift`: the ink a spoken answer draws on the window,
//! kept on the window while it moves. Marks go into the `overlay` slice in
//! global top-left screen points, the space element frames already use, so
//! nothing is flipped as AppKit needed.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use perry_brain::geometry::{CgPoint, CgRect};
use perry_brain::talk::inline_markup_parser::{DrawCommand, DrawVerb};
use perry_brain::talk::talk_prompt::ElementIndex;
use perry_guide::guide_plan::GuideObservation;
use perry_overlay::state::GuidanceOverlay;
use perry_platform::geometry::{Point, Rect};
use perry_platform::image_codec::ImageCodec;
use tokio::task::AbortHandle;
use uuid::Uuid;

use crate::agent::observations::rect;
use crate::agent::tools::draw::control_frames;
use crate::talk::ink_accent;

/// The ink when the screenshot cannot be sampled.
pub const DEFAULT_ACCENT: &str = "#9CCBB6";
pub const MARK_DURATION: f64 = 15.0;
pub const REANCHOR_INTERVAL: Duration = Duration::from_millis(100);

/// A window's current frame by its id, `None` once it is gone.
pub type WindowFrame = Rc<dyn Fn(i64) -> Option<Rect>>;

struct Anchor {
    window_id: i64,
    frame: Option<Rect>,
    timer: AbortHandle,
}

struct State {
    index: ElementIndex,
    overlay_ids: HashSet<Uuid>,
    anchor: Option<Anchor>,
}

struct Inner {
    overlay: Rc<crate::overlay_cell::SharedOverlay>,
    codec: Arc<dyn ImageCodec>,
    window_frame: WindowFrame,
    state: RefCell<State>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(anchor) = self.state.get_mut().anchor.take() {
            anchor.timer.abort();
        }
    }
}

/// `TalkMarks`. Main actor only.
#[derive(Clone)]
pub struct TalkMarks {
    inner: Rc<Inner>,
}

fn to_rect(frame: &CgRect) -> Rect {
    Rect::new(frame.min_x(), frame.min_y(), frame.width(), frame.height())
}

impl TalkMarks {
    pub fn new(
        overlay: Rc<crate::overlay_cell::SharedOverlay>,
        codec: Arc<dyn ImageCodec>,
        window_frame: WindowFrame,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                overlay,
                codec,
                window_frame,
                state: RefCell::new(State {
                    index: ElementIndex::new(&[], "e"),
                    overlay_ids: HashSet::new(),
                    anchor: None,
                }),
            }),
        }
    }

    pub fn set_index(&self, index: ElementIndex) {
        self.inner.state.borrow_mut().index = index;
    }

    pub fn clear(&self) {
        self.inner.overlay.borrow_mut().guidance_overlays.clear();
        self.inner.state.borrow_mut().overlay_ids.clear();
        self.stop_reanchor();
    }

    /// A fresh look at the screen: element ids from the last look no longer
    /// name anything, and the marks drawn on them go.
    pub fn clear_for_new_observation(&self) {
        let ids = {
            let mut state = self.inner.state.borrow_mut();
            state.index = ElementIndex::new(&[], "e");
            std::mem::take(&mut state.overlay_ids)
        };
        self.inner.overlay.borrow_mut().guidance_overlays.retain(|overlay| !ids.contains(&overlay.id));
        self.stop_reanchor();
    }

    pub fn draw(&self, command: &DrawCommand, observation: &GuideObservation) {
        if command.verb == DrawVerb::Clear {
            self.clear();
            return;
        }
        let (frame, nearby) = {
            let state = self.inner.state.borrow();
            let Some(frame) = command
                .frame
                .or_else(|| state.index.element(command.element_id.as_deref().unwrap_or_default()).map(|e| e.frame))
            else {
                return;
            };
            let nearby = if command.nearby_frames.is_empty() {
                control_frames(&state.index, frame)
            } else {
                command.nearby_frames.clone()
            };
            (frame, nearby)
        };
        let target = to_rect(&frame);
        let center = rect::mid(&frame);
        let accent = observation
            .screenshot_data
            .as_deref()
            .and_then(|data| {
                let bounds = observation
                    .window_bounds
                    .map_or(CgRect::default(), |bounds| CgRect::new(bounds.x, bounds.y, bounds.width, bounds.height));
                ink_accent::accent_hex(self.inner.codec.as_ref(), data, CgPoint::new(center.x, center.y), bounds)
            })
            .unwrap_or_else(|| DEFAULT_ACCENT.to_owned());
        let caption = command.label.as_deref();
        let mut overlay = match command.verb {
            DrawVerb::Point => {
                GuidanceOverlay::point_mark(Point::new(center.x, center.y), Some(&accent), caption, MARK_DURATION)
            }
            DrawVerb::Arrow => GuidanceOverlay::arrow_mark(target, Some(&accent), caption, MARK_DURATION),
            DrawVerb::Underline => GuidanceOverlay::underline_mark(target, Some(&accent), caption, MARK_DURATION),
            DrawVerb::Ring | DrawVerb::Caption => {
                GuidanceOverlay::ring_mark(target, 8.0, Some(&accent), caption, MARK_DURATION)
            }
            DrawVerb::Clear => return,
        };
        overlay.nearby_controls = Some(nearby.iter().map(to_rect).collect());
        let id = overlay.id;
        self.inner.overlay.borrow_mut().guidance_overlays.push(overlay);
        let anchored = {
            let mut state = self.inner.state.borrow_mut();
            state.overlay_ids.insert(id);
            state.anchor.is_some()
        };
        if !anchored {
            self.start_reanchor(observation);
        }
    }

    fn start_reanchor(&self, observation: &GuideObservation) {
        let Some(window_id) = observation.window_id else { return };
        let frame = observation.window_bounds.map(|bounds| Rect::new(bounds.x, bounds.y, bounds.width, bounds.height));
        let marks: Weak<Inner> = Rc::downgrade(&self.inner);
        let timer = tokio::task::spawn_local(async move {
            loop {
                tokio::time::sleep(REANCHOR_INTERVAL).await;
                let Some(inner) = marks.upgrade() else { return };
                TalkMarks { inner }.reanchor();
            }
        });
        if let Some(previous) =
            self.inner.state.borrow_mut().anchor.replace(Anchor { window_id, frame, timer: timer.abort_handle() })
        {
            previous.timer.abort();
        }
    }

    fn stop_reanchor(&self) {
        if let Some(anchor) = self.inner.state.borrow_mut().anchor.take() {
            anchor.timer.abort();
        }
    }

    fn reanchor(&self) {
        let live: HashSet<Uuid> =
            self.inner.overlay.borrow().guidance_overlays.iter().map(|overlay| overlay.id).collect();
        let (window_id, known, ids) = {
            let mut state = self.inner.state.borrow_mut();
            state.overlay_ids.retain(|id| live.contains(id));
            if state.overlay_ids.is_empty() {
                drop(state);
                self.stop_reanchor();
                return;
            }
            let Some(anchor) = &state.anchor else { return };
            (anchor.window_id, anchor.frame, state.overlay_ids.clone())
        };
        let Some(current) = (self.inner.window_frame)(window_id) else { return };
        let Some(known) = known.filter(|known| *known != Rect::default()) else {
            if let Some(anchor) = self.inner.state.borrow_mut().anchor.as_mut() {
                anchor.frame = Some(current);
            }
            return;
        };
        let delta = Point::new(current.x - known.x, current.y - known.y);
        if delta == Point::new(0.0, 0.0) {
            return;
        }
        if let Some(anchor) = self.inner.state.borrow_mut().anchor.as_mut() {
            anchor.frame = Some(current);
        }
        let mut overlay = self.inner.overlay.borrow_mut();
        for mark in overlay.guidance_overlays.iter_mut().filter(|mark| ids.contains(&mark.id)) {
            *mark = mark.translated(delta);
        }
    }
}
