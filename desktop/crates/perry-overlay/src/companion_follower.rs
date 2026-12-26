//! The overlay surface of one screen (`PerryOverlaySurface`, `OverlayPointer`,
//! `PointerRiders`, `CompanionFollower`, in
//! `Packages/PerryOverlay/Sources/PerryOverlay/CompanionFollower.swift`), and
//! `PerryOverlaySpace` (`OverlayHost.swift:4-24`).
//!
//! `OverlayScene::frame` builds the screen's display list from the overlay
//! state at a given time. It returns a list only when the picture changed,
//! and says when it next needs to run; `None` means not until the state or
//! the pointer changes. The cursor watchdog and 30 Hz polling fallback
//! (`CompanionFollower.swift:82-127`) belong to the input monitor.

use std::collections::HashMap;

use perry_platform::displays::Display;
use perry_platform::geometry::{Point, Rect, Size};
use perry_platform::overlay::{DisplayList, LineCap};
use uuid::Uuid;

use crate::caption_layer::{self, MeasureText};
use crate::character::{self, Mood, Motion, Rig};
use crate::eyes::ANIMATION_FRAME;
use crate::ghost_cursor;
use crate::ink_layer;
use crate::state::OverlayState;
use crate::theme::motion::{AMBIENT_PULSE, Animated, Animation, FEEDBACK, TRAVEL, TRAVEL_FAST, repeat_autoreverse};
use crate::theme::paint::{Canvas, FrameGate, Join, Path};
use crate::theme::{DEFAULT_CAPTION_OPACITY, colors, rect, with_opacity};

/// `PerryOverlaySpace`, for top-left coordinates: local points are global
/// points less the screen's origin.
pub mod space {
    use super::*;

    pub fn beside_cursor(local: Point) -> Point {
        Point::new(local.x + 20.0, local.y + 24.0)
    }

    pub fn character_center(pointing_at: Point, size: f64) -> Point {
        Point::new(pointing_at.x - character::body::TIP.x * size, pointing_at.y - character::body::TIP.y * size)
    }

    pub fn local_point(point: Point, frame: Rect) -> Point {
        Point::new(point.x - frame.x, point.y - frame.y)
    }

    pub fn local_rect(r: Rect, frame: Rect) -> Rect {
        let r = rect::standardized(r);
        Rect::new(r.x - frame.x, r.y - frame.y, r.width, r.height)
    }
}

/// `OverlayPointer`: where the companion sits for this screen. `changes`
/// counts published changes, the `objectWillChange` count.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayPointer {
    pub frame: Rect,
    pub position: Point,
    pub on_screen: bool,
    pub changes: u64,
}

impl OverlayPointer {
    pub fn new(frame: Rect, location: Point) -> Self {
        Self {
            frame,
            position: space::beside_cursor(space::local_point(location, frame)),
            on_screen: frame.contains(location),
            changes: 0,
        }
    }

    pub fn snap(&mut self, location: Point) {
        self.on_screen = self.frame.contains(location);
        self.position = space::beside_cursor(space::local_point(location, self.frame));
        self.changes += 2;
    }

    /// A pointer on another screen, or one that moved under half a point,
    /// changes nothing.
    pub fn follow(&mut self, location: Point) {
        let inside = self.frame.contains(location);
        if inside != self.on_screen {
            self.on_screen = inside;
            self.changes += 1;
        }
        if !inside {
            return;
        }
        let next = space::beside_cursor(space::local_point(location, self.frame));
        if (next.x - self.position.x).abs() < 0.5 && (next.y - self.position.y).abs() < 0.5 {
            return;
        }
        self.position = next;
        self.changes += 1;
    }
}

/// `OverlayPerfProbe` (`PerryTypes.swift:158-201`): frame intervals while
/// enabled, and a hook that fires when cursor tracking degrades.
#[derive(Default)]
pub struct OverlayPerfProbe {
    pub enabled: bool,
    pub on_cursor_tracking_degraded: Option<Box<dyn FnMut() + Send>>,
    cursor_tracking_degraded: bool,
    last_tick: Option<f64>,
    intervals: Vec<f64>,
}

impl OverlayPerfProbe {
    pub fn tick(&mut self, now: f64) {
        if !self.enabled {
            return;
        }
        if let Some(last) = self.last_tick {
            self.intervals.push((now - last) * 1000.0);
        }
        self.last_tick = Some(now);
    }

    pub fn reset(&mut self) {
        self.last_tick = None;
        self.intervals.clear();
    }

    pub fn drain(&mut self) -> Vec<f64> {
        self.last_tick = None;
        std::mem::take(&mut self.intervals)
    }

    pub fn cursor_tracking_degraded(&self) -> bool {
        self.cursor_tracking_degraded
    }

    pub fn mark_cursor_tracking_degraded(&mut self, degraded: bool) {
        if degraded == self.cursor_tracking_degraded {
            return;
        }
        self.cursor_tracking_degraded = degraded;
        if degraded && let Some(hook) = self.on_cursor_tracking_degraded.as_mut() {
            hook();
        }
    }
}

/// What one call of `OverlayScene::frame` produced.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// The new picture, or `None` when it is the same as the last one.
    pub list: Option<DisplayList>,
    /// When to call `frame` again; `None` until the state or pointer changes.
    pub next_wake: Option<f64>,
}

#[derive(Debug, Clone)]
struct Ghost {
    target: Point,
    x: Animated,
    y: Animated,
    motion: Motion,
}

#[derive(Debug, Clone)]
struct Mark {
    appeared: f64,
    motion: Motion,
}

#[derive(Debug, Clone)]
struct AnimatedRect {
    x: Animated,
    y: Animated,
    width: Animated,
    height: Animated,
}

impl AnimatedRect {
    fn new(r: Rect) -> Self {
        Self {
            x: Animated::new(r.x),
            y: Animated::new(r.y),
            width: Animated::new(r.width),
            height: Animated::new(r.height),
        }
    }

    fn set(&mut self, r: Rect, now: f64, animation: Option<Animation>) {
        self.x.set(r.x, now, animation);
        self.y.set(r.y, now, animation);
        self.width.set(r.width, now, animation);
        self.height.set(r.height, now, animation);
    }

    fn value(&self, now: f64) -> Rect {
        Rect::new(self.x.value(now), self.y.value(now), self.width.value(now), self.height.value(now))
    }

    fn busy(&self, now: f64) -> bool {
        [&self.x, &self.y, &self.width, &self.height].iter().any(|a| a.busy_until(now).is_some())
    }
}

/// One screen's overlay: the guide glow, ghost cursors, ink marks, the
/// circle-to-ask selection, the task bubble and the companion.
pub struct OverlayScene {
    pub display: Display,
    pub pointer: OverlayPointer,
    pub reduce_motion: bool,
    /// The caption opacity preference (`perry.captionOpacity.default`).
    pub caption_opacity: f64,
    mouse: Point,
    visible: bool,
    cursor_opacity: f64,
    glow_since: Option<f64>,
    ghosts: HashMap<Uuid, Ghost>,
    marks: HashMap<Uuid, Mark>,
    snapped: Option<AnimatedRect>,
    bubble: Option<(String, AnimatedRect)>,
    bubble_presence: Animated,
    pointer_over_panel: bool,
    follower: Option<(Point, Animated, Animated)>,
    companion: Option<Motion>,
    calibration_since: Option<f64>,
    gate: FrameGate,
}

impl OverlayScene {
    pub fn new(display: Display, mouse: Point) -> Self {
        Self {
            pointer: OverlayPointer::new(display.frame, mouse),
            display,
            reduce_motion: false,
            caption_opacity: DEFAULT_CAPTION_OPACITY,
            mouse,
            visible: false,
            cursor_opacity: 0.0,
            glow_since: None,
            ghosts: HashMap::new(),
            marks: HashMap::new(),
            snapped: None,
            bubble: None,
            bubble_presence: Animated::new(0.0),
            pointer_over_panel: false,
            follower: None,
            companion: None,
            calibration_since: None,
            gate: FrameGate::new(),
        }
    }

    /// A pointer move anywhere on the desktop, global coordinates.
    pub fn pointer_moved(&mut self, location: Point) {
        self.mouse = location;
        if self.visible {
            self.pointer.follow(location);
        }
    }

    /// `PointerRiders.followerPosition` (`CompanionFollower.swift:197-208`):
    /// parked beside a guide target on this screen, else beside the pointer.
    pub fn follower_position(&self, state: &OverlayState) -> Point {
        let frame = self.display.frame;
        if let Some(location) = state.detected_element_location
            && (state.detected_element_frame.is_some_and(|f| rect::intersects(f, frame)) || frame.contains(location))
        {
            let local = space::local_point(location, frame);
            if !self.calibration_box_active(state) {
                return space::character_center(local, 24.0);
            }
            return Point::new(
                (local.x + 8.0).min(frame.width - 20.0).max(20.0),
                (local.y + 12.0).min(frame.height - 20.0).max(20.0),
            );
        }
        self.pointer.position
    }

    /// `PointerRiders.followerIsVisibleOnThisScreen`.
    pub fn follower_visible(&self, state: &OverlayState) -> bool {
        let frame = self.display.frame;
        match state.detected_element_location {
            Some(location) => {
                state.detected_element_frame.is_some_and(|f| rect::intersects(f, frame)) || frame.contains(location)
            }
            None => self.pointer.on_screen,
        }
    }

    fn calibration_box_active(&self, state: &OverlayState) -> bool {
        state.guidance_overlays.iter().any(|overlay| {
            overlay.screen_bounds().is_some_and(|b| rect::intersects(b, self.display.frame))
                && overlay.style.caption.as_deref().is_some_and(|caption| {
                    let folded = caption.to_lowercase();
                    folded.contains("calibration") || folded.contains("calibrate") || folded.contains("anchor")
                })
        })
    }

    pub fn frame(&mut self, state: &OverlayState, now: f64, measure: MeasureText) -> Frame {
        if state.overlay_visible && !self.visible {
            self.pointer.snap(self.mouse);
            self.cursor_opacity = 1.0;
        }
        self.visible = state.overlay_visible;
        let mut wakes: Vec<f64> = Vec::new();
        let mut canvas = Canvas::new();
        let layout = caption_layer::caption_layout(state, &self.display);
        self.draw_glow(&mut canvas, state, &layout, now, &mut wakes, measure);
        self.draw_ghosts(&mut canvas, state, &layout, now, &mut wakes, measure);
        self.draw_ink(&mut canvas, state, &layout, now, &mut wakes, measure);
        self.draw_riders(&mut canvas, state, &layout, now, &mut wakes, measure);
        Frame { list: self.gate.offer(canvas.into_list()), next_wake: wakes.into_iter().reduce(f64::min) }
    }

    fn draw_glow(
        &mut self,
        canvas: &mut Canvas,
        state: &OverlayState,
        layout: &caption_layer::CaptionLayout,
        now: f64,
        wakes: &mut Vec<f64>,
        measure: MeasureText,
    ) {
        let frame = self.display.frame;
        let Some(glow) = state.control_glow_rect.filter(|g| rect::intersects(*g, frame)) else {
            self.glow_since = None;
            return;
        };
        let since = *self.glow_since.get_or_insert(now);
        let (pulse, running) = ink_layer::glow_pulse(now - since, self.reduce_motion);
        if running {
            wakes.push(now + ANIMATION_FRAME);
        }
        ink_layer::draw_control_glow(canvas, space::local_rect(glow, frame), colors::ACCENT, pulse, self.reduce_motion);
        if let (Some(label), Some(placed)) = (state.control_glow_label.as_deref(), layout.step_label) {
            caption_layer::draw_caption_bubble(canvas, label, rect::center(placed), self.caption_opacity, measure);
        }
    }

    fn draw_ghosts(
        &mut self,
        canvas: &mut Canvas,
        state: &OverlayState,
        layout: &caption_layer::CaptionLayout,
        now: f64,
        wakes: &mut Vec<f64>,
        measure: MeasureText,
    ) {
        let frame = self.display.frame;
        let on_screen: Vec<_> = state.external_cursors.iter().filter(|c| frame.contains(c.location)).collect();
        self.ghosts.retain(|id, _| on_screen.iter().any(|c| c.id == *id));
        for cursor in on_screen {
            let target = ghost_cursor::target(cursor, frame);
            let ghost = self.ghosts.entry(cursor.id).or_insert_with(|| Ghost {
                target,
                x: Animated::new(target.x),
                y: Animated::new(target.y),
                motion: Motion::new(),
            });
            if ghost.target != target {
                ghost.target = target;
                ghost.x.set(target.x, now, Some(TRAVEL_FAST));
                ghost.y.set(target.y, now, Some(TRAVEL_FAST));
            }
            let position = Point::new(ghost.x.value(now), ghost.y.value(now));
            let rig = ghost.motion.rig(now, Point::default(), Mood::Working, 0.0, self.reduce_motion);
            schedule_character(&rig, &ghost.motion, now, wakes);
            ghost_cursor::draw(
                canvas,
                cursor,
                position,
                &rig,
                &layout.obstacles,
                &self.display,
                self.caption_opacity,
                measure,
            );
        }
    }

    fn draw_ink(
        &mut self,
        canvas: &mut Canvas,
        state: &OverlayState,
        layout: &caption_layer::CaptionLayout,
        now: f64,
        wakes: &mut Vec<f64>,
        measure: MeasureText,
    ) {
        let frame = self.display.frame;
        let overlays: Vec<_> = state
            .guidance_overlays
            .iter()
            .filter(|o| o.screen_bounds().is_some_and(|b| rect::intersects(b, frame)))
            .collect();
        for overlay in &overlays {
            let mark = self.marks.entry(overlay.id).or_insert_with(|| Mark { appeared: now, motion: Motion::new() });
            let (progress, drawing) = ink_layer::draw_progress(overlay, now - mark.appeared, self.reduce_motion);
            let pen = drawing.then(|| mark.motion.rig(now, Point::default(), Mood::Working, 0.0, self.reduce_motion));
            if drawing {
                wakes.push(now + ANIMATION_FRAME);
            }
            ink_layer::draw_mark(canvas, overlay, frame, progress, pen.as_ref(), self.reduce_motion);
            if let Some(caption) = overlay.style.caption.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
                let position = layout
                    .mark_captions
                    .get(&overlay.id)
                    .copied()
                    .flatten()
                    .map_or(self.pointer.position, rect::center);
                caption_layer::draw_caption_bubble(canvas, caption, position, self.caption_opacity, measure);
            }
        }
        self.marks.retain(|id, _| overlays.iter().any(|o| o.id == *id));
        let trail: Vec<Point> = state
            .circle_live_points
            .iter()
            .filter(|p| rect::inset(frame, -40.0, -40.0).contains(**p))
            .map(|p| space::local_point(*p, frame))
            .collect();
        ink_layer::draw_selection_trail(canvas, &trail, state.circle_snapped_rect.is_some(), self.reduce_motion);
        match state.circle_snapped_rect.filter(|r| rect::intersects(*r, frame)) {
            Some(snapped) => {
                let local = space::local_rect(snapped, frame);
                let animation = (!self.reduce_motion).then_some(Animation::ease_out(0.16));
                let shown = self.snapped.get_or_insert_with(|| AnimatedRect::new(local));
                shown.set(local, now, animation);
                if shown.busy(now) {
                    wakes.push(now + ANIMATION_FRAME);
                }
                ink_layer::draw_snapped_highlight(
                    canvas,
                    shown.value(now),
                    state.circle_snap_label.as_deref(),
                    measure,
                );
            }
            None => self.snapped = None,
        }
    }

    fn draw_riders(
        &mut self,
        canvas: &mut Canvas,
        state: &OverlayState,
        layout: &caption_layer::CaptionLayout,
        now: f64,
        wakes: &mut Vec<f64>,
        measure: MeasureText,
    ) {
        let over_panel = state.panel_screen_frame.is_some_and(|f| f.contains(self.mouse));
        let panel_changed = over_panel != self.pointer_over_panel;
        self.pointer_over_panel = over_panel;
        let follower_visible = self.follower_visible(state);
        let text = caption_layer::task_bubble_text(state).filter(|_| {
            !matches!(state.voice_state, crate::state::VoicePhase::Listening | crate::state::VoicePhase::Processing)
        });
        let shows_bubble = follower_visible && !over_panel && text.is_some();
        self.bubble_presence.set(if shows_bubble { 1.0 } else { 0.0 }, now, panel_changed.then_some(FEEDBACK));
        if let Some(text) = text.or_else(|| self.bubble.as_ref().map(|(t, _)| t.clone())) {
            let (block, size) = caption_layer::task_bubble_size(&text, measure);
            let anchor = Rect::new(self.pointer.position.x, self.pointer.position.y, 20.0, 24.0);
            let placed = caption_layer::caption_rect(size, anchor, &layout.obstacles, &[], &self.display);
            let animation = (!self.reduce_motion).then_some(Animation::ease_out(0.16));
            match self.bubble.as_mut() {
                Some((shown, r)) => {
                    r.set(placed, now, if *shown != text { animation } else { None });
                    *shown = text;
                }
                None => self.bubble = Some((text, AnimatedRect::new(placed))),
            }
            let presence = self.bubble_presence.value(now).clamp(0.0, 1.0);
            if let Some((_, r)) = &self.bubble {
                if r.busy(now) {
                    wakes.push(now + ANIMATION_FRAME);
                }
                if presence > 0.0 {
                    let bubble = r.value(now);
                    canvas.with_opacity(presence * self.cursor_opacity, |canvas| {
                        caption_layer::draw_task_bubble(
                            canvas,
                            &block,
                            Rect::new(bubble.x, bubble.y, size.width, size.height),
                        )
                    });
                }
            }
            if presence <= 0.0 && !shows_bubble {
                self.bubble = None;
            }
        }
        if self.bubble_presence.busy_until(now).is_some() {
            wakes.push(now + ANIMATION_FRAME);
        }

        let target = self.follower_position(state);
        let parked = state.detected_element_location.is_some();
        let visible = follower_visible && (parked || !over_panel);
        let (_, x, y) = self.follower.get_or_insert_with(|| (target, Animated::new(target.x), Animated::new(target.y)));
        x.set(target.x, now, Some(TRAVEL));
        y.set(target.y, now, Some(TRAVEL));
        let position = Point::new(x.value(now), y.value(now));
        if x.busy_until(now).is_some() || y.busy_until(now).is_some() {
            wakes.push(now + ANIMATION_FRAME);
        }
        let opacity = if visible { self.cursor_opacity } else { 0.0 };
        if self.calibration_box_active(state) {
            self.companion = None;
            let since = *self.calibration_since.get_or_insert(now);
            let (pulse, running) =
                if self.reduce_motion { (1.0, false) } else { repeat_autoreverse(AMBIENT_PULSE, 4, now - since) };
            if running {
                wakes.push(now + ANIMATION_FRAME);
            }
            canvas.with_opacity(opacity, |canvas| draw_calibration_box(canvas, position, pulse, self.reduce_motion));
            return;
        }
        self.calibration_since = None;
        if !(state.overlay_visible && visible) || opacity <= 0.0 {
            self.companion = None;
            return;
        }
        let mood = Mood::new(state.voice_state, state.buddy_state);
        let motion = self.companion.get_or_insert_with(Motion::new);
        let rig = motion.rig(now, target, mood, state.audio_power_level, self.reduce_motion);
        schedule_character(&rig, motion, now, wakes);
        let mut pose = rig.pose();
        pose.pointing = true;
        canvas.with_opacity(opacity, |canvas| character::draw(canvas, &pose, position, 24.0, character::SAGE));
    }
}

/// The next time a character needs drawing: at its frame rate while it
/// animates, else when its pose next changes (a blink, falling asleep).
fn schedule_character(rig: &Rig, motion: &Motion, now: f64, wakes: &mut Vec<f64>) {
    match rig.still_until() {
        Some(at) if at.is_finite() => wakes.push(at.max(now + ANIMATION_FRAME)),
        Some(_) => {}
        None => {
            wakes.push(now + character::frame_interval(rig.effective_mood(), motion.is_moving(), rig.reduce_motion))
        }
    }
}

/// `PerryCalibrationBoxView` (`CompanionFollower.swift:263-292`): a 38-point
/// rounded box that pulses four times.
fn draw_calibration_box(canvas: &mut Canvas, center: Point, pulse: f64, reduce_motion: bool) {
    let scale = if reduce_motion { 1.0 } else { 0.98 + (1.04 - 0.98) * pulse };
    let size = 38.0 * scale;
    let frame = rect::from_center(center, Size::new(size, size));
    let color = colors::ACCENT;
    let shape = Path::continuous_rounded_rect(frame, 6.0 * scale);
    let outline = shape.stroked(2.8 * scale, LineCap::Round, Join::Round, 3.0);
    let (glow, radius) = if reduce_motion { (0.32, 4.0) } else { (0.76, 10.0) };
    let mut silhouette = shape.clone();
    silhouette.append(&outline);
    canvas.shadow(&silhouette, with_opacity(color, glow), radius * scale, Point::default());
    canvas.fill(shape, with_opacity(color, 0.08));
    canvas.fill(outline, color);
    let halo = Path::continuous_rounded_rect(frame, 8.0 * scale).stroked(7.0 * scale, LineCap::Butt, Join::Miter, 3.0);
    canvas.shadow(&halo, with_opacity(color, 0.32), 1.5 * scale, Point::default());
}
