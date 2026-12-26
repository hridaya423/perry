//! The Perry character: moods, the pose rig, the motion sampler and its
//! drawing (`Packages/PerryOverlay/Sources/PerryOverlay/PerryCharacter.swift`).

use std::f64::consts::PI;

use perry_platform::geometry::Point;
use perry_platform::overlay::{LineCap, Rgba};

use crate::state::{BuddyState, VoicePhase};
use crate::theme::colors;
use crate::theme::paint::{Affine, Canvas, Join, Path};

/// `PerryMood` (`PerryCharacter.swift:3-29`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mood {
    Resting,
    Listening,
    Thinking,
    Speaking,
    Working,
    Celebrating,
    NeedsYou,
    Sleeping,
}

impl Mood {
    pub const ALL: [Mood; 8] = [
        Mood::Resting,
        Mood::Listening,
        Mood::Thinking,
        Mood::Speaking,
        Mood::Working,
        Mood::Celebrating,
        Mood::NeedsYou,
        Mood::Sleeping,
    ];

    /// Voice state outranks task state.
    pub fn new(voice: VoicePhase, buddy: BuddyState) -> Self {
        match voice {
            VoicePhase::Listening => return Self::Listening,
            VoicePhase::Processing => return Self::Thinking,
            VoicePhase::Responding => return Self::Speaking,
            VoicePhase::Idle => {}
        }
        match buddy {
            BuddyState::Idle | BuddyState::Guiding => Self::Resting,
            BuddyState::Listening => Self::Listening,
            BuddyState::Thinking => Self::Thinking,
            BuddyState::Acting => Self::Working,
            BuddyState::Success => Self::Celebrating,
            BuddyState::AwaitingApproval | BuddyState::Blocked => Self::NeedsYou,
        }
    }
}

/// `PerryStroke`: a quadratic stroke in unit space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    pub start: Point,
    pub control: Point,
    pub end: Point,
    pub width: f64,
}

impl Stroke {
    pub const fn vertical(length: f64, width: f64) -> Self {
        Self {
            start: Point::new(0.0, -length / 2.0),
            control: Point::new(0.0, 0.0),
            end: Point::new(0.0, length / 2.0),
            width,
        }
    }

    pub const fn horizontal(length: f64, width: f64) -> Self {
        Self {
            start: Point::new(-length / 2.0, 0.0),
            control: Point::new(0.0, 0.0),
            end: Point::new(length / 2.0, 0.0),
            width,
        }
    }

    pub const fn arc(length: f64, bend: f64, width: f64) -> Self {
        Self {
            start: Point::new(-length / 2.0, bend / 2.0),
            control: Point::new(0.0, -bend * 1.5),
            end: Point::new(length / 2.0, bend / 2.0),
            width,
        }
    }

    pub const HIDDEN: Self =
        Self { start: Point::new(0.0, 0.0), control: Point::new(0.0, 0.0), end: Point::new(0.0, 0.0), width: 0.0 };

    pub fn mixed(&self, other: &Self, t: f64) -> Self {
        Self {
            start: mix(self.start, other.start, t),
            control: mix(self.control, other.control, t),
            end: mix(self.end, other.end, t),
            width: self.width + (other.width - self.width) * t,
        }
    }
}

fn mix(a: Point, b: Point, t: f64) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

/// `PerryCharacterPose.Face`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Open,
    Wide,
    Focused,
    Speaking,
    Worried,
    Happy,
    Asleep,
}

impl Face {
    pub const fn eye(self) -> Stroke {
        match self {
            Self::Open => Stroke::vertical(0.085, 0.072),
            Self::Wide => Stroke::vertical(0.12, 0.085),
            Self::Focused => Stroke::vertical(0.035, 0.072),
            Self::Speaking => Stroke::vertical(0.07, 0.072),
            Self::Worried => Stroke::vertical(0.035, 0.115),
            Self::Happy => Stroke::arc(0.085, 0.04, 0.055),
            Self::Asleep => Stroke::arc(0.1, -0.04, 0.065),
        }
    }

    pub const fn mouth(self) -> Stroke {
        match self {
            Self::Happy => Stroke::arc(0.1, -0.04, 0.045),
            Self::Worried => Stroke::vertical(0.012, 0.055),
            Self::Speaking => Stroke::horizontal(0.04, 0.065),
            Self::Open | Self::Wide | Self::Focused | Self::Asleep => Stroke::HIDDEN,
        }
    }
}

/// `PerryCharacterPose.Status`: the chip beside the character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    None,
    Listening { level: f64, phase: f64 },
    Thinking { phase: f64 },
    Speaking { level: f64 },
    Working { phase: f64 },
    Done { progress: f64 },
    NeedsYou { pulse: f64 },
    Asleep { phase: f64 },
}

impl Status {
    pub fn kind(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Listening { .. } => 1,
            Self::Thinking { .. } => 2,
            Self::Working { .. } => 3,
            Self::Done { .. } => 4,
            Self::NeedsYou { .. } => 5,
            Self::Asleep { .. } => 6,
            Self::Speaking { .. } => 7,
        }
    }
}

/// `PerryCharacterPose`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub pointing: bool,
    pub wing: Wing,
    pub face: Face,
    pub gaze: Point,
    pub lean: f64,
    pub stretch: f64,
    pub stretch_angle: f64,
    pub hop: f64,
    pub eye: Stroke,
    pub mouth: Stroke,
    pub eye_open: f64,
    pub trail: Point,
    pub status: Status,
    pub status_presence: f64,
    pub status_scale: f64,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            pointing: false,
            wing: Wing::for_face(Face::Open),
            face: Face::Open,
            gaze: Point::default(),
            lean: 0.0,
            stretch: 1.0,
            stretch_angle: PI / 2.0,
            hop: 0.0,
            eye: Face::Open.eye(),
            mouth: Face::Open.mouth(),
            eye_open: 1.0,
            trail: Point::default(),
            status: Status::None,
            status_presence: 1.0,
            status_scale: 1.0,
        }
    }
}

impl Pose {
    /// Setting `face` also sets the eye and mouth strokes, as its `didSet` does.
    pub fn set_face(&mut self, face: Face) {
        self.face = face;
        self.wing = Wing::for_face(face);
        self.eye = face.eye();
        self.mouth = face.mouth();
    }
}

pub const SLEEP_AFTER: f64 = 45.0;
pub const CELEBRATION_LENGTH: f64 = 0.9;
pub const BLEND_LENGTH: f64 = 0.28;
pub const MAX_LEAN: f64 = 0.18;
pub const BLINK_LENGTH: f64 = 0.14;
const BLINK_CYCLE: f64 = 3.9;

/// `PerryCharacterRig`: the pose at one instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rig {
    pub mood: Mood,
    pub previous_mood: Option<Mood>,
    pub mood_age: f64,
    pub time: f64,
    pub velocity: Point,
    pub acceleration: Point,
    pub mic_level: f64,
    pub still_for: f64,
    pub reduce_motion: bool,
}

impl Rig {
    pub fn new(mood: Mood, mood_age: f64, time: f64) -> Self {
        Self {
            mood,
            previous_mood: None,
            mood_age,
            time,
            velocity: Point::default(),
            acceleration: Point::default(),
            mic_level: 0.0,
            still_for: 0.0,
            reduce_motion: false,
        }
    }

    pub fn effective_mood(&self) -> Mood {
        if self.mood == Mood::Resting && self.still_for >= SLEEP_AFTER { Mood::Sleeping } else { self.mood }
    }

    fn blend_source(&self) -> (Option<Mood>, f64) {
        if self.mood == Mood::Resting && self.effective_mood() == Mood::Sleeping {
            (Some(Mood::Resting), self.still_for - SLEEP_AFTER)
        } else {
            (self.previous_mood, self.mood_age)
        }
    }

    pub fn is_blending(&self) -> bool {
        let (from, age) = self.blend_source();
        from.is_some_and(|from| from != self.effective_mood()) && age < BLEND_LENGTH
    }

    pub fn pose(&self) -> Pose {
        let (from, age) = self.blend_source();
        let effective = self.effective_mood();
        let mut pose = self.expression(effective, age);
        if let Some(from) = from
            && from != effective
            && age < BLEND_LENGTH
        {
            let progress = age / BLEND_LENGTH;
            pose = blend(&self.expression(from, age + BLEND_LENGTH), &pose, progress, self.reduce_motion);
            if !self.reduce_motion && pose.hop == 0.0 {
                pose.stretch -= 0.09 * (PI * progress).sin();
            }
        }
        self.apply_travel(&mut pose);
        pose
    }

    fn expression(&self, mood: Mood, age: f64) -> Pose {
        let mut pose = Pose::default();
        let level = self.mic_level.clamp(0.0, 1.0);
        let t = if self.reduce_motion { 0.0 } else { self.time };
        pose.eye_open = if self.reduce_motion { 1.0 } else { blink_openness(self.time) };
        match mood {
            Mood::Resting => pose.gaze = Point::new(-0.5, -0.4),
            Mood::Sleeping => {
                pose.set_face(Face::Asleep);
                pose.eye_open = 1.0;
                pose.status = Status::Asleep { phase: (t / 2.6) % 1.0 };
                pose.stretch = 0.9 + 0.04 * (t * 2.0 * PI / 3.2).sin();
            }
            Mood::Listening => {
                pose.set_face(Face::Wide);
                pose.status = Status::Listening { level, phase: t };
                pose.stretch = 1.07 + 0.1 * level;
            }
            Mood::Thinking => {
                pose.gaze = Point::new(0.7 + 0.3 * (t * 1.3).sin(), -0.75);
                pose.status = Status::Thinking { phase: (t / 1.1) % 1.0 };
                pose.lean = -0.12 + 0.05 * (t * 2.0 * PI / 1.6).sin();
            }
            Mood::Speaking => {
                let chatter =
                    if self.reduce_motion { 0.5 } else { 0.2 + 0.8 * (t * 10.5).sin().abs() * level.max(0.45) };
                pose.set_face(Face::Speaking);
                pose.status = Status::Speaking { level: chatter };
                pose.wing.spread += 0.22 * (chatter - 0.5);
                pose.mouth.width = 0.03 + 0.07 * chatter;
                pose.hop = 0.18 * chatter;
            }
            Mood::Working => {
                pose.set_face(Face::Focused);
                pose.gaze = Point::new(-0.6, -0.8);
                pose.status = Status::Working { phase: (t / 0.85) % 1.0 };
                pose.hop = 0.1 * (t * PI * 2.4).sin().abs();
                pose.lean = 0.08;
                pose.stretch = 0.94;
            }
            Mood::Celebrating => {
                pose.set_face(Face::Happy);
                pose.eye_open = 1.0;
                pose.status = Status::Done {
                    progress: if self.reduce_motion { 1.0 } else { (age / CELEBRATION_LENGTH).min(1.0) },
                };
            }
            Mood::NeedsYou => {
                pose.set_face(Face::Worried);
                pose.status = Status::NeedsYou { pulse: 0.5 + 0.5 * (t * 2.0 * PI / 1.4).sin() };
                let beat = (t / 1.4) % 1.0;
                pose.lean = if beat < 0.35 { 0.16 * (beat / 0.35 * 6.0 * PI).sin() * (1.0 - beat / 0.35) } else { 0.0 };
                pose.stretch = 1.06;
            }
        }
        if !self.reduce_motion && !matches!(mood, Mood::Resting | Mood::Sleeping | Mood::Celebrating) {
            let local = t - blink_start_in_cycle((t / BLINK_CYCLE).floor());
            let beat = (local / 0.24 * 2.0 - 1.0).abs().clamp(0.3, 1.0);
            pose.wing.spread *= 0.4 + 0.6 * beat;
        }
        if mood == Mood::Celebrating && !self.reduce_motion {
            let p = (age / CELEBRATION_LENGTH).min(1.0);
            let crouch = if p < 0.18 { (p / 0.18 * PI).sin() } else { 0.0 };
            let air = if p >= 0.18 { ((p - 0.18) / 0.82 * PI).sin() } else { 0.0 };
            pose.hop = air;
            pose.stretch = 1.0 - 0.12 * crouch + 0.1 * air * (1.0 - p);
        }
        if self.reduce_motion {
            (pose.lean, pose.stretch, pose.hop) = (0.0, 1.0, 0.0);
        }
        pose
    }

    fn apply_travel(&self, pose: &mut Pose) {
        let (vx, vy) = (self.velocity.x, self.velocity.y);
        let speed = vx.hypot(vy);
        if speed > 40.0 {
            let look = (speed / 600.0).min(1.0);
            let dir = Point::new(vx / speed, vy / speed);
            pose.gaze =
                Point::new(pose.gaze.x + (dir.x - pose.gaze.x) * look, pose.gaze.y + (dir.y - pose.gaze.y) * look);
        }
        if self.reduce_motion {
            return;
        }
        let sway = vx / 3500.0 - self.acceleration.x / 90000.0;
        pose.lean = (pose.lean + sway).clamp(-MAX_LEAN, MAX_LEAN);
        if speed > 60.0 && pose.hop < 0.1 {
            pose.stretch = 1.0 + (speed / 8000.0).min(0.14);
            pose.stretch_angle = vy.atan2(vx);
        }
        let lag = speed.min(1600.0) / 1600.0 * 0.09;
        if speed > 1.0 {
            pose.trail = Point::new(-vx / speed * lag, -vy / speed * lag);
        }
    }

    /// When the pose will next differ from now, if it holds still until
    /// then; `None` while it animates continuously.
    pub fn still_until(&self) -> Option<f64> {
        let speed = self.velocity.x.hypot(self.velocity.y);
        if speed > 0.5 {
            return None;
        }
        let blend_end = self.is_blending().then(|| self.time + BLEND_LENGTH - self.blend_source().1);
        if self.reduce_motion {
            return if blend_end.is_some() { None } else { Some(f64::INFINITY) };
        }
        if blend_end.is_some() {
            return None;
        }
        match self.effective_mood() {
            Mood::Resting => {
                let sleep = self.time + (SLEEP_AFTER - self.still_for);
                if blink_openness(self.time) < 1.0 { None } else { Some(next_blink_start(self.time).min(sleep)) }
            }
            Mood::Celebrating if self.mood_age >= CELEBRATION_LENGTH => Some(f64::INFINITY),
            _ => None,
        }
    }
}

/// `PerryCharacterRig.blend`: ease-out cubic between two poses; the status
/// chip swaps at 40%, the old one shrinking out and the new one popping in.
pub fn blend(a: &Pose, b: &Pose, progress: f64, reduce_motion: bool) -> Pose {
    let u = 1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3);
    let mut pose = *b;
    pose.wing = Wing {
        spread: a.wing.spread + (b.wing.spread - a.wing.spread) * u,
        sweep: a.wing.sweep + (b.wing.sweep - a.wing.sweep) * u,
        tilt: a.wing.tilt + (b.wing.tilt - a.wing.tilt) * u,
        opacity: a.wing.opacity + (b.wing.opacity - a.wing.opacity) * u,
    };
    pose.eye = a.eye.mixed(&b.eye, u);
    pose.mouth = a.mouth.mixed(&b.mouth, u);
    pose.gaze = Point::new(a.gaze.x + (b.gaze.x - a.gaze.x) * u, a.gaze.y + (b.gaze.y - a.gaze.y) * u);
    pose.eye_open = b.eye_open;
    pose.lean = a.lean + (b.lean - a.lean) * u;
    pose.stretch = a.stretch + (b.stretch - a.stretch) * u;
    if a.status.kind() != b.status.kind() {
        let outgoing = progress < 0.4;
        pose.status = if outgoing { a.status } else { b.status };
        let local = if outgoing { 1.0 - progress / 0.4 } else { (progress - 0.4) / 0.6 };
        pose.status_presence = local.clamp(0.0, 1.0);
        pose.status_scale = if reduce_motion {
            1.0
        } else if outgoing {
            0.6 + 0.4 * local
        } else {
            back_out(local)
        };
    }
    pose
}

pub fn back_out(t: f64) -> f64 {
    let x = t.clamp(0.0, 1.0) - 1.0;
    0.6 + 0.4 * (1.0 + 2.7 * x * x * x + 1.7 * x * x)
}

fn blink_start_in_cycle(index: f64) -> f64 {
    let jitter = ((index * 12.9898).sin() * 43758.5453) % 1.0;
    index * BLINK_CYCLE + jitter.abs() * (BLINK_CYCLE - 0.6)
}

/// `PerryCharacterRig.blinkOpenness(at:)`: one 0.14 s blink per 3.9 s cycle.
pub fn blink_openness(time: f64) -> f64 {
    let index = (time / BLINK_CYCLE).floor();
    let local = time - blink_start_in_cycle(index);
    if !(0.0..BLINK_LENGTH).contains(&local) {
        return 1.0;
    }
    (local / BLINK_LENGTH * 2.0 - 1.0).abs().max(0.3)
}

/// The start of the first blink after `time`.
pub fn next_blink_start(time: f64) -> f64 {
    let index = (time / BLINK_CYCLE).floor();
    let start = blink_start_in_cycle(index);
    if start > time { start } else { blink_start_in_cycle(index + 1.0) }
}

/// `PerryCharacterMotion`: turns positions sampled over time into a rig,
/// smoothing velocity and acceleration.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Motion {
    last_position: Option<Point>,
    last_sample_time: f64,
    last_move_time: f64,
    velocity: Point,
    acceleration: Point,
    mood: Option<Mood>,
    previous_mood: Option<Mood>,
    mood_since: f64,
}

impl Motion {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn rig(&mut self, time: f64, position: Point, mood: Mood, mic_level: f64, reduce_motion: bool) -> Rig {
        if Some(mood) != self.mood {
            self.previous_mood = self.mood;
            self.mood = Some(mood);
            self.mood_since = time;
        }
        if let Some(last) = self.last_position {
            let dt = (time - self.last_sample_time).max(1.0 / 240.0);
            let raw = Point::new((position.x - last.x) / dt, (position.y - last.y) / dt);
            let blend = (dt * 14.0).min(1.0);
            let next = Point::new(
                self.velocity.x + (raw.x - self.velocity.x) * blend,
                self.velocity.y + (raw.y - self.velocity.y) * blend,
            );
            let raw_acceleration = Point::new((next.x - self.velocity.x) / dt, (next.y - self.velocity.y) / dt);
            self.acceleration = Point::new(
                self.acceleration.x + (raw_acceleration.x - self.acceleration.x) * blend,
                self.acceleration.y + (raw_acceleration.y - self.acceleration.y) * blend,
            );
            self.velocity = next;
            if position != last {
                self.last_move_time = time;
            }
        } else {
            self.last_move_time = time;
        }
        self.last_position = Some(position);
        self.last_sample_time = time;
        Rig {
            mood,
            previous_mood: self.previous_mood,
            mood_age: time - self.mood_since,
            time,
            velocity: self.velocity,
            acceleration: self.acceleration,
            mic_level,
            still_for: time - self.last_move_time,
            reduce_motion,
        }
    }

    pub fn is_moving(&self) -> bool {
        self.velocity.x.hypot(self.velocity.y) > 4.0
    }
}

/// `PerryCharacter.frameInterval` (`PerryCharacter.swift:571-577`).
pub fn frame_interval(mood: Mood, moving: bool, reduce_motion: bool) -> f64 {
    if reduce_motion {
        return 1.0 / 8.0;
    }
    match mood {
        Mood::Resting | Mood::Sleeping => {
            if moving {
                1.0 / 60.0
            } else {
                1.0 / 15.0
            }
        }
        _ => 1.0 / 60.0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wing {
    spread: f64,
    sweep: f64,
    tilt: f64,
    opacity: f64,
}

impl Wing {
    fn for_face(face: Face) -> Self {
        let (spread, sweep, tilt, opacity) = match face {
            Face::Open => (1.0, 0.0, 0.0, 1.0),
            Face::Wide => (1.25, 0.36, -0.06, 1.0),
            Face::Focused => (0.74, -0.3, 0.12, 1.0),
            Face::Speaking => (1.08, 0.1, -0.16, 1.0),
            Face::Worried => (1.3, 0.7, -0.22, 1.0),
            Face::Happy => (1.1, 0.06, -0.3, 1.0),
            Face::Asleep => (0.55, -0.05, 0.2, 0.5),
        };
        Self { spread, sweep, tilt, opacity }
    }

    fn point(self, x: f64, y: f64) -> Point {
        let reach = y - 55.0;
        Point::new((x + reach.abs() * self.sweep - 79.5) / 157.0, (6.5 + reach * self.spread) / 157.0)
    }
}

pub mod body {
    use super::*;
    pub const TIP: Point = Point::new(-0.3, -0.4);

    // The two endpoints of PerryBodyShape. The desktop has no intermediate fold frames.
    pub fn unit_path() -> Path {
        let angle = (-0.524_f64).atan2(-0.401) + 327_f64.atan2(363.0);
        let place = Affine::scale(0.0021, 0.0021).then(Affine::rotate(angle)).then(Affine::translate(TIP.x, TIP.y));
        let corners = [
            (0., 0.),
            (-84., 25.),
            (-354., 106.),
            (-247., 133.),
            (-363., 327.),
            (-181., 207.),
            (-154., 291.),
            (-41., 77.),
        ];
        let mut path = Path::polyline(&corners.map(|(x, y)| place.apply(Point::new(x, y))));
        path.close();
        path
    }

    pub(super) fn swift(wing: Wing) -> Path {
        let p = |x, y| wing.point(x, y);
        let mut path = Path::new();
        path.move_to(p(158., 55.));
        path.quad_to(p(143., 42.), p(123., 47.));
        path.cubic_to(p(96., 18.), p(58., 1.), p(4., 3.));
        path.cubic_to(p(40., 16.), p(65., 36.), p(73., 54.));
        path.cubic_to(p(63., 67.), p(40., 82.), p(1., 94.));
        path.cubic_to(p(46., 94.), p(86., 86.), p(118., 67.));
        path.quad_to(p(139., 55.), p(158., 55.));
        path.close();
        path.move_to(p(65., 16.));
        path.quad_to(p(92., 27.), p(112., 49.));
        path.line_to(p(65., 16.));
        path.close();
        path
    }
}

pub const SAGE: Rgba = colors::CARBON;
/// How finely outlines are computed: the device pixels per point the list
/// may be drawn at.
const DEVICE_SCALE: f64 = 3.0;

/// `PerryCharacterView` (`PerryCharacter.swift:318-453`): draws `pose` at
/// `size` points, its unit square centred on `center`.
pub fn draw(canvas: &mut Canvas, pose: &Pose, center: Point, size: f64, tint: Rgba) {
    let device = Affine::scale(size, size)
        .then(Affine::translate(center.x, center.y - if pose.pointing { 0.0 } else { pose.hop * size * 0.32 }));
    draw_body(canvas, pose, &device, size, tint);
    draw_status(canvas, pose, &device, tint);
}

fn body_transform(pose: &Pose) -> Affine {
    let a = pose.stretch_angle;
    let k = pose.stretch;
    let (pivot, flight) =
        if pose.pointing { (body::TIP, 0.0) } else { (Point::default(), pose.wing.tilt + pose.gaze.y * 0.08) };
    Affine::translate(-pivot.x, -pivot.y)
        .then(Affine::rotate(-a))
        .then(Affine::scale(k, 1.0 / k))
        .then(Affine::rotate(a + pose.lean + flight))
        .then(Affine::translate(pivot.x, pivot.y))
}

fn stroke_into(canvas: &mut Canvas, path: &Path, local: &Affine, width: f64, cap: LineCap, join: Join, color: Rgba) {
    let outline = path.stroked(width, cap, join, local.max_scale() * DEVICE_SCALE);
    canvas.fill(outline.transformed(local), color);
}

fn draw_body(canvas: &mut Canvas, pose: &Pose, device: &Affine, size: f64, tint: Rgba) {
    let transform = body_transform(pose).then(*device);
    if pose.pointing {
        let shape = body::unit_path().transformed(&transform);
        let rim = shape.stroked(0.07 * size, LineCap::Butt, Join::Round, DEVICE_SCALE);
        canvas.shadow(&rim, Rgba { alpha: 0.4, ..colors::BLACK }, 0.05 * size, Point::new(0., 0.03 * size));
        canvas.fill(rim, colors::CARBON);
        canvas.fill(shape, colors::ACCENT);
        return;
    }
    if matches!(pose.status, Status::Working { .. }) {
        for (x, y, length, width) in [(34., 7., 0.62, 0.03), (74., 54., 0.72, 0.05), (34., 88., 0.52, 0.03)] {
            let p = pose.wing.point(x, y);
            let mut streak = Path::polyline(&[
                Point::new(p.x, p.y - width / 2.),
                Point::new(p.x - length, p.y),
                Point::new(p.x, p.y + width / 2.),
            ]);
            streak.close();
            canvas.fill(streak.transformed(&transform), colors::ACCENT);
        }
    }
    let color = if matches!(pose.status, Status::Listening { .. }) { colors::ACCENT } else { tint };
    canvas.with_opacity(pose.wing.opacity, |canvas| canvas.fill(body::swift(pose.wing).transformed(&transform), color));
}

fn plate(canvas: &mut Canvas, chip: &Affine, width: f64, height: f64, fill: Rgba) {
    let r = perry_platform::geometry::Rect::new(-width / 2.0, -height / 2.0, width, height);
    let shape = Path::capsule(r);
    stroke_into(canvas, &shape, chip, 0.08, LineCap::Butt, Join::Miter, colors::CARBON);
    if fill == colors::CARBON {
        stroke_into(canvas, &shape, chip, 0.035, LineCap::Butt, Join::Miter, Rgba { alpha: 0.28, ..colors::EYE });
    }
    canvas.fill(shape.transformed(chip), fill);
}

fn draw_status(canvas: &mut Canvas, pose: &Pose, device: &Affine, tint: Rgba) {
    if pose.status == Status::None || pose.status_presence <= 0.01 {
        return;
    }
    let chip = Affine::scale(pose.status_scale * 1.2, pose.status_scale * 1.2)
        .then(Affine::translate(0.47 + pose.trail.x, (if pose.pointing { -0.36 } else { -0.50 }) + pose.trail.y))
        .then(*device);
    let rect = perry_platform::geometry::Rect::new;
    canvas.with_opacity(pose.status_presence, |canvas| match pose.status {
        Status::None => {}
        Status::Listening { level, phase } => {
            plate(canvas, &chip, 0.5, 0.36, colors::ACCENT);
            for i in 0..3 {
                let wave = 0.5 + 0.5 * (phase * 9.0 + f64::from(i) * 2.1).sin();
                let h = 0.08 + (0.06 + 0.12 * level) * if i == 1 { 1.0 } else { 0.7 } * (0.45 + 0.55 * wave);
                let x = f64::from(i - 1) * 0.115;
                canvas.fill(
                    Path::rounded_rect(rect(x - 0.04, -h / 2.0, 0.08, h), 0.04).transformed(&chip),
                    colors::CARBON,
                );
            }
        }
        Status::Thinking { phase } => {
            plate(canvas, &chip, 0.5, 0.3, colors::CARBON);
            for i in 0..3 {
                let pulse = ((phase - f64::from(i) * 0.22) * 2.0 * PI).sin().max(0.0);
                let d = 0.075 * (1.0 + 0.35 * pulse);
                let x = f64::from(i - 1) * 0.125;
                canvas.fill(Path::ellipse(rect(x - d / 2., -d / 2., d, d)).transformed(&chip), colors::EYE);
            }
        }
        Status::Speaking { level } => {
            for i in 0..2 {
                let arc = Path::arc(
                    Point::new(-0.16, 0.16),
                    0.17 + f64::from(i) * 0.15,
                    (-78_f64).to_radians(),
                    (-12_f64).to_radians(),
                );
                canvas.with_opacity(if i == 0 { 1.0 } else { 0.35 + 0.65 * level }, |canvas| {
                    stroke_into(canvas, &arc, &chip, 0.07, LineCap::Round, Join::Miter, colors::ACCENT)
                });
            }
        }
        Status::Working { phase } => {
            plate(canvas, &chip, 0.42, 0.42, colors::CARBON);
            let arc = Path::arc(Point::default(), 0.105, phase * 2.0 * PI, phase * 2.0 * PI + 4.2);
            stroke_into(canvas, &arc, &chip, 0.065, LineCap::Round, Join::Miter, colors::ACCENT);
        }
        Status::Done { progress } => {
            plate(canvas, &chip, 0.42, 0.42, crate::theme::srgb(0.19, 0.82, 0.35));
            let tick = Path::trimmed_polyline(
                &[Point::new(-0.09, 0.0), Point::new(-0.025, 0.065), Point::new(0.095, -0.075)],
                (progress * 2.6).min(1.0),
            );
            stroke_into(canvas, &tick, &chip, 0.075, LineCap::Round, Join::Round, colors::CARBON);
        }
        Status::NeedsYou { pulse } => {
            let k = 1.0 + 0.07 * pulse;
            let pulsed = Affine::scale(k, k).then(chip);
            plate(canvas, &pulsed, 0.42, 0.42, colors::CAUTION);
            canvas
                .fill(Path::rounded_rect(rect(-0.035, -0.13, 0.07, 0.15), 0.035).transformed(&pulsed), colors::CARBON);
            canvas.fill(Path::ellipse(rect(-0.038, 0.06, 0.076, 0.076)).transformed(&pulsed), colors::CARBON);
        }
        Status::Asleep { phase } => {
            for i in 0..2 {
                let p = (phase + f64::from(i) * 0.5) % 1.0;
                let k = 0.12 + 0.08 * p;
                let z = Path::polyline(&[
                    Point::new(-k / 2.0, -k / 2.0),
                    Point::new(k / 2.0, -k / 2.0),
                    Point::new(-k / 2.0, k / 2.0),
                    Point::new(k / 2.0, k / 2.0),
                ]);
                let placed = Affine::translate(-0.1 + 0.3 * p, 0.1 - 0.46 * p).then(chip);
                canvas.with_opacity((p * PI).sin(), |canvas| {
                    if pose.pointing {
                        stroke_into(canvas, &z, &placed, 0.13, LineCap::Round, Join::Round, colors::CARBON);
                    }
                    stroke_into(
                        canvas,
                        &z,
                        &placed,
                        0.06,
                        LineCap::Square,
                        Join::Miter,
                        if pose.pointing { colors::EYE } else { tint },
                    );
                });
            }
        }
    });
}
