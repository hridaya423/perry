//! The notch's resting eyes (`App/Notch/NotchEyes.swift`): the blink and
//! glance scheduler, the eyes model with its timers, and the plate drawing.
//!
//! The model is driven by the caller's clock: `advance(now)` runs what is
//! due, `next_wake(now)` says when to call again, and `None` means nothing
//! will change until an input arrives.

use perry_platform::geometry::{Point, Rect, Size};
use perry_platform::overlay::{DisplayList, Rgba};

use crate::character::SLEEP_AFTER;
use crate::ink_stroke::SplitMix64;
use crate::notch_shape::NotchShape;
use crate::state::{EyeMood, Eyes};
use crate::theme::motion::{Animated, Animation};
use crate::theme::paint::{Canvas, FrameGate, Path};
use crate::theme::{colors, rect, with_opacity};

pub const BLINK_RANGE: (f64, f64) = (3.2, 7.5);
pub const GLANCE_RANGE: (f64, f64) = (8.0, 20.0);
pub const WORKING_GLANCE_RANGE: (f64, f64) = (2.5, 4.0);
pub const DOUBLE_BLINK_CHANCE: f64 = 0.15;

pub const WING: f64 = 38.0;

/// The resting tab's width on a screen without a notch (plan section 8
/// decision 2): the Mac draws nothing there at rest.
pub const RESTING_TAB_WIDTH: f64 = 120.0;
const NO_NOTCH_BODY: f64 = 150.0;
pub const PADDING: f64 = 10.0;

/// How often a running animation is sampled: SwiftUI animates at the
/// display's refresh rate; 60 Hz is the floor the overlay assumes.
pub const ANIMATION_FRAME: f64 = 1.0 / 60.0;

fn random_in(rng: &mut SplitMix64, range: (f64, f64)) -> f64 {
    range.0 + rng.unit() * (range.1 - range.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blink {
    pub delay: f64,
    pub double: bool,
}

/// `EyeScheduler` (`NotchEyes.swift:21-44`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EyeScheduler {
    pub paused: bool,
}

impl EyeScheduler {
    pub fn next_blink(&self, mood: EyeMood, rng: &mut SplitMix64) -> Option<Blink> {
        if self.paused || mood == EyeMood::NeedsYou || mood == EyeMood::Asleep {
            return None;
        }
        Some(Blink { delay: random_in(rng, BLINK_RANGE), double: rng.unit() < DOUBLE_BLINK_CHANCE })
    }

    pub fn next_glance(&self, mood: EyeMood, rng: &mut SplitMix64) -> Option<f64> {
        if self.paused || mood == EyeMood::NeedsYou || mood == EyeMood::Asleep {
            return None;
        }
        Some(random_in(rng, if mood == EyeMood::Working { WORKING_GLANCE_RANGE } else { GLANCE_RANGE }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Timer {
    Blink { at: f64, double: bool },
    Glance { at: f64 },
    GlanceBack { at: f64 },
    Sleep { at: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Completion {
    BlinkClosed { at: f64, double: bool },
    BlinkOpened { at: f64, double: bool },
    GlanceOut { at: f64 },
}

/// The animated values the plate draws from.
#[derive(Debug, Clone, PartialEq)]
struct Presentation {
    lid: Animated,
    look_x: Animated,
    look_y: Animated,
    swollen: Animated,
    eye_width: Animated,
    eye_height: Animated,
    fill: [Animated; 4],
    glow: Animated,
    asleep: Animated,
    body_extra: Animated,
    body_offset: Animated,
    presence: Animated,
}

/// `NotchEyesModel` plus `NotchEyesView`'s animation state.
#[derive(Debug, Clone)]
pub struct NotchEyes {
    mood: EyeMood,
    lid: f64,
    look: Size,
    swollen: bool,
    source: EyeMood,
    scheduler: EyeScheduler,
    rng: SplitMix64,
    blink_timer: Option<Timer>,
    glance_timer: Option<Timer>,
    sleep_timer: Option<Timer>,
    completions: Vec<Completion>,
    screens_asleep: bool,
    locked: bool,
    low_power: bool,
    reduce_motion: bool,
    started: bool,
    notch: Option<Size>,
    resting_tab: bool,
    presentation: Presentation,
    gate: FrameGate,
}

fn eye_size(mood: EyeMood) -> Size {
    match mood {
        EyeMood::Listening => Size::new(8.0, 14.0),
        EyeMood::NeedsYou => Size::new(7.0, 14.0),
        EyeMood::Asleep => Size::new(7.0, 2.5),
        EyeMood::Resting | EyeMood::Working => Size::new(7.0, 12.0),
    }
}

fn eye_fill(mood: EyeMood) -> Rgba {
    match mood {
        EyeMood::Listening => colors::THEME_ACCENT,
        EyeMood::NeedsYou => colors::CAUTION,
        EyeMood::Asleep => with_opacity(colors::EYE, 0.6),
        EyeMood::Resting | EyeMood::Working => colors::EYE,
    }
}

fn glow_opacity(mood: EyeMood) -> f64 {
    match mood {
        EyeMood::Asleep => 0.0,
        EyeMood::Listening => 0.55,
        _ => 0.3,
    }
}

impl NotchEyes {
    /// `notch` is the hardware notch's size, `None` on a screen without one
    /// (every Windows and Linux screen). `seed` stands in for
    /// `SystemRandomNumberGenerator`.
    pub fn new(notch: Option<Size>, seed: u64) -> Self {
        let mood = EyeMood::Resting;
        let size = eye_size(mood);
        let fill = eye_fill(mood);
        let active = mood.is_active();
        Self {
            mood,
            lid: 1.0,
            look: Size::default(),
            swollen: false,
            source: mood,
            scheduler: EyeScheduler::default(),
            rng: SplitMix64::new(seed),
            blink_timer: None,
            glance_timer: None,
            sleep_timer: None,
            completions: Vec::new(),
            screens_asleep: false,
            locked: false,
            low_power: false,
            reduce_motion: false,
            started: false,
            notch,
            resting_tab: false,
            presentation: Presentation {
                lid: Animated::new(1.0),
                look_x: Animated::new(0.0),
                look_y: Animated::new(0.0),
                swollen: Animated::new(0.0),
                eye_width: Animated::new(size.width),
                eye_height: Animated::new(size.height),
                fill: [
                    Animated::new(f64::from(fill.red)),
                    Animated::new(f64::from(fill.green)),
                    Animated::new(f64::from(fill.blue)),
                    Animated::new(f64::from(fill.alpha)),
                ],
                glow: Animated::new(glow_opacity(mood)),
                asleep: Animated::new(0.0),
                body_extra: Animated::new(if active { WING } else { 0.0 }),
                body_offset: Animated::new(Self::offset_for(notch, active)),
                presence: Animated::new(if notch.is_some() || active { 1.0 } else { 0.0 }),
            },
            gate: FrameGate::new(),
        }
    }

    /// On a screen without a notch, keep a `RESTING_TAB_WIDTH` tab with eyes
    /// at rest instead of drawing nothing; it widens to the Mac's 150-point
    /// plate when the mood turns active.
    pub fn with_resting_tab(mut self) -> Self {
        self.resting_tab = self.notch.is_none();
        if self.resting_tab {
            self.presentation.presence = Animated::new(1.0);
        }
        self
    }

    fn offset_for(notch: Option<Size>, active: bool) -> f64 {
        if notch.is_none() || active { 0.0 } else { WING / 2.0 }
    }

    pub fn snapshot(&self) -> Eyes {
        Eyes { mood: self.mood, lid: self.lid, look: self.look, swollen: self.swollen }
    }

    pub fn mood(&self) -> EyeMood {
        self.mood
    }

    /// `start()`: begins blinking, glancing and the sleep countdown.
    pub fn start(&mut self, now: f64) {
        if self.started {
            return;
        }
        self.started = true;
        self.reschedule(now);
    }

    /// `stop()`: cancels every timer.
    pub fn stop(&mut self) {
        self.started = false;
        self.blink_timer = None;
        self.glance_timer = None;
        self.sleep_timer = None;
    }

    pub fn set_mood(&mut self, mood: EyeMood, now: f64) {
        if mood == self.source {
            return;
        }
        self.source = mood;
        self.wake(now);
    }

    /// `hover(_:)`: the plate swells and the eyes look towards the pointer.
    pub fn hover(&mut self, inside: bool, now: f64) {
        let reduced = self.reduce_motion;
        let animation = if reduced {
            None
        } else if inside {
            Some(Animation::spring(0.30, 0.72))
        } else {
            Some(Animation::spring(0.26, 0.95))
        };
        self.swollen = inside;
        self.look = if inside && !reduced { Size::new(-2.0, 1.0) } else { Size::default() };
        self.present_swollen(now, animation);
        self.present_look(now, animation);
        if inside {
            self.wake(now);
        }
    }

    pub fn set_screens_asleep(&mut self, asleep: bool, now: f64) {
        self.screens_asleep = asleep;
        self.observed(now);
    }

    pub fn set_locked(&mut self, locked: bool, now: f64) {
        self.locked = locked;
        self.observed(now);
    }

    pub fn set_low_power(&mut self, low_power: bool, now: f64) {
        self.low_power = low_power;
        self.observed(now);
    }

    pub fn set_reduce_motion(&mut self, reduce_motion: bool, now: f64) {
        self.reduce_motion = reduce_motion;
        self.observed(now);
    }

    fn observed(&mut self, now: f64) {
        if self.started {
            self.reschedule(now);
        }
    }

    fn wake(&mut self, now: f64) {
        if self.mood != self.source {
            let source = self.source;
            self.change_mood(source, now, Animation::ease_in_out(0.2));
        }
        self.reschedule(now);
    }

    fn change_mood(&mut self, mood: EyeMood, now: f64, animation: Animation) {
        let was_active = self.mood.is_active();
        self.mood = mood;
        let active = mood.is_active();
        let animation = Some(if active != was_active { Animation::spring(0.30, 0.82) } else { animation });
        let p = &mut self.presentation;
        let size = eye_size(mood);
        let fill = eye_fill(mood);
        p.eye_width.set(size.width, now, animation);
        p.eye_height.set(size.height, now, animation);
        for (channel, value) in p.fill.iter_mut().zip([fill.red, fill.green, fill.blue, fill.alpha]) {
            channel.set(f64::from(value), now, animation);
        }
        p.glow.set(glow_opacity(mood), now, animation);
        p.asleep.set(if mood == EyeMood::Asleep { 1.0 } else { 0.0 }, now, animation);
        p.body_extra.set(if active { WING } else { 0.0 }, now, animation);
        p.body_offset.set(Self::offset_for(self.notch, active), now, animation);
        p.presence.set(if self.notch.is_some() || active || self.resting_tab { 1.0 } else { 0.0 }, now, animation);
    }

    fn present_swollen(&mut self, now: f64, animation: Option<Animation>) {
        let value = if self.swollen { 1.0 } else { 0.0 };
        self.presentation.swollen.set(value, now, animation);
    }

    fn present_look(&mut self, now: f64, animation: Option<Animation>) {
        let look = self.look;
        self.presentation.look_x.set(look.width, now, animation);
        self.presentation.look_y.set(look.height, now, animation);
    }

    fn set_lid(&mut self, lid: f64, now: f64) {
        self.lid = lid;
        self.presentation.lid.set(lid, now, Some(Animation::ease_in_out(0.075)));
    }

    fn reschedule(&mut self, now: f64) {
        self.scheduler.paused = self.screens_asleep || self.locked || self.low_power || self.reduce_motion;
        self.blink_timer = None;
        self.glance_timer = None;
        self.sleep_timer = None;
        if let Some(blink) = self.scheduler.next_blink(self.mood, &mut self.rng) {
            self.blink_timer = Some(Timer::Blink { at: now + blink.delay, double: blink.double });
        }
        if let Some(glance) = self.scheduler.next_glance(self.mood, &mut self.rng) {
            self.glance_timer = Some(Timer::Glance { at: now + glance });
        }
        if self.mood == EyeMood::Resting && !self.scheduler.paused {
            self.sleep_timer = Some(Timer::Sleep { at: now + SLEEP_AFTER });
        }
    }

    fn blink(&mut self, twice: bool, now: f64) {
        self.set_lid(0.08, now);
        self.completions.push(Completion::BlinkClosed { at: now + 0.075, double: twice });
    }

    fn glance(&mut self, now: f64) {
        let side = if self.rng.next() & 1 == 1 { 2.0 } else { -2.0 };
        self.look = Size::new(side, 1.0);
        self.present_look(now, Some(Animation::ease_in_out(0.22)));
        self.completions.push(Completion::GlanceOut { at: now + 0.22 });
    }

    fn due(&self) -> Option<f64> {
        let timers = [self.blink_timer, self.glance_timer, self.sleep_timer].into_iter().flatten().map(|t| match t {
            Timer::Blink { at, .. } | Timer::Glance { at } | Timer::GlanceBack { at } | Timer::Sleep { at } => at,
        });
        let completions = self.completions.iter().map(|c| match c {
            Completion::BlinkClosed { at, .. } | Completion::BlinkOpened { at, .. } | Completion::GlanceOut { at } => {
                *at
            }
        });
        timers.chain(completions).reduce(f64::min)
    }

    /// Runs every timer and animation completion due by `now`, in time order.
    pub fn advance(&mut self, now: f64) {
        while let Some(at) = self.due().filter(|at| *at <= now) {
            if let Some(index) = self.completions.iter().position(|c| match c {
                Completion::BlinkClosed { at: t, .. }
                | Completion::BlinkOpened { at: t, .. }
                | Completion::GlanceOut { at: t } => *t == at,
            }) {
                match self.completions.remove(index) {
                    Completion::BlinkClosed { double, .. } => {
                        self.set_lid(1.0, at);
                        self.completions.push(Completion::BlinkOpened { at: at + 0.075, double });
                    }
                    Completion::BlinkOpened { double, .. } => {
                        if double {
                            self.blink_timer = Some(Timer::Blink { at: at + 0.03, double: false });
                        } else {
                            self.reschedule(at);
                        }
                    }
                    Completion::GlanceOut { .. } => self.glance_timer = Some(Timer::GlanceBack { at: at + 0.9 }),
                }
                continue;
            }
            if let Some(Timer::Blink { at: t, double }) = self.blink_timer
                && t == at
            {
                self.blink_timer = None;
                self.blink(double, at);
            } else if let Some(timer) = self
                .glance_timer
                .filter(|t| matches!(t, Timer::Glance { at: g } | Timer::GlanceBack { at: g } if *g == at))
            {
                self.glance_timer = None;
                if matches!(timer, Timer::Glance { .. }) {
                    self.glance(at);
                } else {
                    self.look = Size::default();
                    self.present_look(at, Some(Animation::ease_in_out(0.22)));
                    self.reschedule(at);
                }
            } else if self.sleep_timer.is_some() {
                self.sleep_timer = None;
                self.change_mood(EyeMood::Asleep, at, Animation::ease_in_out(0.4));
                self.reschedule(at);
            }
        }
    }

    fn animating_until(&self, now: f64) -> Option<f64> {
        let p = &self.presentation;
        [
            &p.lid,
            &p.look_x,
            &p.look_y,
            &p.swollen,
            &p.eye_width,
            &p.eye_height,
            &p.glow,
            &p.asleep,
            &p.body_extra,
            &p.body_offset,
            &p.presence,
        ]
        .into_iter()
        .chain(p.fill.iter())
        .filter_map(|a| a.busy_until(now))
        .reduce(f64::max)
    }

    /// When to call `advance` and `frame` next: the next animation frame
    /// while something moves, else the next timer; `None` when nothing is
    /// scheduled and nothing moves.
    pub fn next_wake(&self, now: f64) -> Option<f64> {
        let animating = self.animating_until(now).map(|_| now + ANIMATION_FRAME);
        [animating, self.due()].into_iter().flatten().reduce(f64::min)
    }

    /// The panel's size: `makeEyesPanel` (`App/Notch/NotchPresence.swift:244-257`).
    pub fn panel_size(&self, height: f64) -> Size {
        let notch_width = self.notch.map_or(NO_NOTCH_BODY, |n| n.width);
        Size::new(
            notch_width + 4.0 + WING * 2.0 + NotchShape::CLOSED.top_radius * 2.0 + PADDING * 2.0,
            height + PADDING,
        )
    }

    /// The plate and eyes at `now`, in a canvas `width` points wide whose
    /// top edge is the screen's (`NotchEyesView.body`, `NotchEyes.swift:191-239`).
    pub fn draw(&self, canvas: &mut Canvas, width: f64, height: f64, now: f64) {
        let p = &self.presentation;
        let presence = p.presence.value(now).clamp(0.0, 1.0);
        if presence <= 0.0 {
            return;
        }
        let swollen = p.swollen.value(now);
        let top = NotchShape::CLOSED.top_radius;
        let widen = if self.resting_tab { (p.body_extra.value(now) / WING).clamp(0.0, 1.0) } else { 1.0 };
        let body_width = match self.notch {
            Some(notch) => notch.width + 4.0 + WING + p.body_extra.value(now),
            None => {
                let tab = RESTING_TAB_WIDTH - top * 2.0;
                tab + (NO_NOTCH_BODY - tab) * widen
            }
        };
        let frame_width = body_width + top * 2.0 + 6.0 * swollen;
        let frame_height = height + 4.0 * swollen;
        let left = width / 2.0 - frame_width / 2.0 + p.body_offset.value(now);
        let body = Rect::new(left, 0.0, frame_width, frame_height);
        canvas.with_opacity(presence, |canvas| {
            let plate = NotchShape::CLOSED.path(body);
            canvas.shadow(&plate, with_opacity(colors::BLACK, (0.3 * swollen).clamp(0.0, 1.0)), 6.0, Point::default());
            canvas.fill(plate, colors::CROWN);
            let wing = left + frame_width - top - WING / 2.0;
            let centered = left + frame_width / 2.0;
            let center = Point::new(centered + (wing - centered) * widen, (frame_height - height) / 2.0 + height / 2.0);
            let scale = 1.0 + 0.12 * swollen;
            let asleep = p.asleep.value(now).clamp(0.0, 1.0);
            let y_scale = asleep + (1.0 - asleep) * p.lid.value(now);
            let (w, h) = (p.eye_width.value(now), p.eye_height.value(now));
            let fill = Rgba {
                red: p.fill[0].value(now) as f32,
                green: p.fill[1].value(now) as f32,
                blue: p.fill[2].value(now) as f32,
                alpha: p.fill[3].value(now).clamp(0.0, 1.0) as f32,
            };
            let look = Point::new(p.look_x.value(now), p.look_y.value(now));
            let capsules: Vec<Path> = [-1.0, 1.0]
                .into_iter()
                .map(|side| {
                    let c = Point::new(center.x + side * (w / 2.0 + 4.0) * scale + look.x, center.y + look.y);
                    Path::capsule(rect::from_center(c, Size::new(w * scale, h * y_scale * scale)))
                })
                .collect();
            let glow = with_opacity(colors::THEME_ACCENT, p.glow.value(now).clamp(0.0, 1.0));
            for capsule in &capsules {
                canvas.shadow(capsule, Rgba { alpha: glow.alpha * fill.alpha, ..glow }, 6.0, Point::default());
            }
            for capsule in capsules {
                canvas.fill(capsule, fill);
            }
        });
    }

    /// The display list at `now` if it differs from the last one returned.
    pub fn frame(&mut self, width: f64, height: f64, now: f64) -> Option<DisplayList> {
        self.advance(now);
        for animated in self.animated_mut() {
            animated.prune(now);
        }
        let mut canvas = Canvas::new();
        self.draw(&mut canvas, width, height, now);
        self.gate.offer(canvas.into_list())
    }

    fn animated_mut(&mut self) -> impl Iterator<Item = &mut Animated> {
        let p = &mut self.presentation;
        [
            &mut p.lid,
            &mut p.look_x,
            &mut p.look_y,
            &mut p.swollen,
            &mut p.eye_width,
            &mut p.eye_height,
            &mut p.glow,
            &mut p.asleep,
            &mut p.body_extra,
            &mut p.body_offset,
            &mut p.presence,
        ]
        .into_iter()
        .chain(p.fill.iter_mut())
    }
}
