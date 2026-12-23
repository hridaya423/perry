//! SwiftUI's animation curves, so native drawing moves as the Mac does.
//!
//! Timing curves are SwiftUI's cubic Béziers: `easeIn` (0.42, 0, 1, 1),
//! `easeOut` (0, 0, 0.58, 1), `easeInOut` (0.42, 0, 0.58, 1). Springs are
//! `spring(response:dampingFraction:)`: a unit mass with stiffness
//! `(2π / response)²` and damping `4π · dampingFraction / response`, solved in
//! closed form (`docs/port/ui-spec.md` 6.1). A spring that is retargeted keeps
//! its position and velocity, as SwiftUI merges springs. Timing curves that
//! are retargeted add up, as SwiftUI's additive animations do.

use std::f64::consts::PI;

/// A spring's motion counts as finished once it is within this distance of
/// its target in the property's own unit (points, a scale or an opacity).
pub const SETTLE_EPSILON: f64 = 1e-3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    Linear,
    Bezier { x1: f64, y1: f64, x2: f64, y2: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Animation {
    Timing { curve: Curve, duration: f64, delay: f64 },
    Spring { response: f64, damping_fraction: f64 },
}

impl Animation {
    pub const fn ease_in(duration: f64) -> Self {
        Self::bezier(0.42, 0.0, 1.0, 1.0, duration)
    }

    pub const fn ease_out(duration: f64) -> Self {
        Self::bezier(0.0, 0.0, 0.58, 1.0, duration)
    }

    pub const fn ease_in_out(duration: f64) -> Self {
        Self::bezier(0.42, 0.0, 0.58, 1.0, duration)
    }

    pub const fn linear(duration: f64) -> Self {
        Self::Timing { curve: Curve::Linear, duration, delay: 0.0 }
    }

    pub const fn bezier(x1: f64, y1: f64, x2: f64, y2: f64, duration: f64) -> Self {
        Self::Timing { curve: Curve::Bezier { x1, y1, x2, y2 }, duration, delay: 0.0 }
    }

    pub const fn spring(response: f64, damping_fraction: f64) -> Self {
        Self::Spring { response, damping_fraction }
    }

    pub const fn delay(self, seconds: f64) -> Self {
        match self {
            Self::Timing { curve, duration, .. } => Self::Timing { curve, duration, delay: seconds },
            spring => spring,
        }
    }
}

/// `PerryOverlayTheme.Motion` (`PerryTypes.swift:21-26`).
pub const FEEDBACK: Animation = Animation::ease_out(0.14);
pub const TRAVEL: Animation = Animation::spring(0.2, 0.6);
pub const TRAVEL_FAST: Animation = Animation::spring(0.16, 0.72);
pub const AMBIENT_PULSE: Animation = Animation::ease_in_out(0.82);

impl Curve {
    /// The eased fraction at `fraction` of the duration, for `fraction` in 0...1.
    pub fn value(self, fraction: f64) -> f64 {
        let t = fraction.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::Bezier { x1, y1, x2, y2 } => {
                let s = solve_bezier_x(x1, x2, t);
                bezier(y1, y2, s)
            }
        }
    }
}

fn bezier(p1: f64, p2: f64, s: f64) -> f64 {
    let u = 1.0 - s;
    3.0 * u * u * s * p1 + 3.0 * u * s * s * p2 + s * s * s
}

fn bezier_derivative(p1: f64, p2: f64, s: f64) -> f64 {
    let u = 1.0 - s;
    3.0 * u * u * p1 + 6.0 * u * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2)
}

fn solve_bezier_x(x1: f64, x2: f64, x: f64) -> f64 {
    let mut s = x;
    for _ in 0..8 {
        let error = bezier(x1, x2, s) - x;
        if error.abs() < 1e-9 {
            return s;
        }
        let slope = bezier_derivative(x1, x2, s);
        if slope.abs() < 1e-9 {
            break;
        }
        s -= error / slope;
    }
    let (mut low, mut high) = (0.0, 1.0);
    s = x;
    for _ in 0..64 {
        let value = bezier(x1, x2, s);
        if (value - x).abs() < 1e-9 {
            break;
        }
        if value < x {
            low = s;
        } else {
            high = s;
        }
        s = (low + high) / 2.0;
    }
    s
}

/// A spring's offset from its target over time: `e'' + c e' + k e = 0` with
/// `e(0) = offset`, `e'(0) = velocity`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringMotion {
    pub omega: f64,
    pub zeta: f64,
    pub offset: f64,
    pub velocity: f64,
}

impl SpringMotion {
    pub fn new(response: f64, damping_fraction: f64, offset: f64, velocity: f64) -> Self {
        Self { omega: 2.0 * PI / response, zeta: damping_fraction, offset, velocity }
    }

    pub fn stiffness(&self) -> f64 {
        self.omega * self.omega
    }

    pub fn damping(&self) -> f64 {
        2.0 * self.zeta * self.omega
    }

    /// Offset and velocity after `t` seconds.
    pub fn state(&self, t: f64) -> (f64, f64) {
        let (w, z, e0, v0) = (self.omega, self.zeta, self.offset, self.velocity);
        if t <= 0.0 {
            return (e0, v0);
        }
        if (z - 1.0).abs() < 1e-9 {
            let b = v0 + w * e0;
            let decay = (-w * t).exp();
            let e = decay * (e0 + b * t);
            let v = decay * (b - w * (e0 + b * t));
            (e, v)
        } else if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let b = (v0 + z * w * e0) / wd;
            let decay = (-z * w * t).exp();
            let (sin, cos) = (wd * t).sin_cos();
            let e = decay * (e0 * cos + b * sin);
            let v = decay * ((b * wd - z * w * e0) * cos - (e0 * wd + z * w * b) * sin);
            (e, v)
        } else {
            let root = w * (z * z - 1.0).sqrt();
            let (r1, r2) = (-z * w + root, -z * w - root);
            let c2 = (v0 - r1 * e0) / (r2 - r1);
            let c1 = e0 - c2;
            let (a, b) = ((r1 * t).exp(), (r2 * t).exp());
            (c1 * a + c2 * b, c1 * r1 * a + c2 * r2 * b)
        }
    }

    /// When the motion's envelope is within `SETTLE_EPSILON` of rest.
    pub fn settle_time(&self) -> f64 {
        let (w, z, e0, v0) = (self.omega, self.zeta, self.offset, self.velocity);
        let (amplitude, rate) = if z < 1.0 - 1e-9 {
            let wd = w * (1.0 - z * z).sqrt();
            (e0.abs() + ((v0 + z * w * e0) / wd).abs(), z * w)
        } else if z <= 1.0 + 1e-9 {
            (e0.abs() + (v0 + w * e0).abs() / w * 2.0, w / 2.0)
        } else {
            let root = w * (z * z - 1.0).sqrt();
            let (r1, r2) = (-z * w + root, -z * w - root);
            let c2 = (v0 - r1 * e0) / (r2 - r1);
            ((e0 - c2).abs() + c2.abs(), -r1)
        };
        if amplitude <= SETTLE_EPSILON {
            return 0.0;
        }
        (amplitude / SETTLE_EPSILON).ln() / rate
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Segment {
    Timing { delta: f64, start: f64, curve: Curve, duration: f64 },
    Spring { motion: SpringMotion, start: f64, response: f64, damping_fraction: f64 },
}

impl Segment {
    fn remaining(&self, now: f64) -> f64 {
        match self {
            Self::Timing { delta, start, curve, duration } => {
                let fraction = if *duration <= 0.0 { 1.0 } else { (now - start) / duration };
                if fraction < 0.0 { *delta } else { delta * (1.0 - curve.value(fraction)) }
            }
            Self::Spring { motion, start, .. } => motion.state(now - start).0,
        }
    }

    fn velocity(&self, now: f64) -> f64 {
        match self {
            Self::Timing { delta, start, curve, duration } => {
                let h = 1e-4;
                let at = |t: f64| {
                    let fraction = if *duration <= 0.0 { 1.0 } else { (t - start) / duration };
                    if fraction < 0.0 { 0.0 } else { delta * curve.value(fraction) }
                };
                if now < *start || now > start + duration { 0.0 } else { -(at(now + h) - at(now - h)) / (2.0 * h) }
            }
            Self::Spring { motion, start, .. } => motion.state(now - start).1,
        }
    }

    fn end(&self) -> f64 {
        match self {
            Self::Timing { start, duration, .. } => start + duration,
            Self::Spring { motion, start, .. } => start + motion.settle_time(),
        }
    }
}

/// One animatable number, as SwiftUI animates a view property: `set` changes
/// the model value at once and the shown value follows the animation.
#[derive(Debug, Clone, PartialEq)]
pub struct Animated {
    target: f64,
    segments: Vec<Segment>,
}

impl Animated {
    pub fn new(value: f64) -> Self {
        Self { target: value, segments: Vec::new() }
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    pub fn set(&mut self, target: f64, now: f64, animation: Option<Animation>) {
        if target == self.target {
            return;
        }
        self.prune(now);
        match animation {
            None => self.segments.clear(),
            Some(Animation::Timing { curve, duration, delay }) => {
                self.segments.push(Segment::Timing {
                    delta: self.target - target,
                    start: now + delay,
                    curve,
                    duration,
                });
            }
            Some(Animation::Spring { response, damping_fraction }) => {
                let offset = self.value(now) - target;
                let velocity = self.velocity(now);
                self.segments.clear();
                self.segments.push(Segment::Spring {
                    motion: SpringMotion::new(response, damping_fraction, offset, velocity),
                    start: now,
                    response,
                    damping_fraction,
                });
            }
        }
        self.target = target;
    }

    pub fn value(&self, now: f64) -> f64 {
        self.target + self.segments.iter().map(|s| if now >= s.end() { 0.0 } else { s.remaining(now) }).sum::<f64>()
    }

    pub fn velocity(&self, now: f64) -> f64 {
        self.segments.iter().filter(|s| now < s.end()).map(|s| s.velocity(now)).sum()
    }

    /// When the shown value stops changing; `None` once it has.
    pub fn busy_until(&self, now: f64) -> Option<f64> {
        self.segments.iter().map(Segment::end).filter(|end| *end > now).reduce(f64::max)
    }

    pub fn prune(&mut self, now: f64) {
        self.segments.retain(|s| s.end() > now);
    }

    /// The spring parameters of the running spring, if one runs.
    pub fn spring(&self) -> Option<(f64, f64)> {
        self.segments.iter().find_map(|s| match s {
            Segment::Spring { response, damping_fraction, .. } => Some((*response, *damping_fraction)),
            Segment::Timing { .. } => None,
        })
    }
}

/// `animation.repeatCount(count, autoreverses: true)` of a 0-to-1 change:
/// the fraction shown `elapsed` seconds after it started, and whether it is
/// still running. With an even count SwiftUI ends on the start value and then
/// shows the model value, 1.
pub fn repeat_autoreverse(animation: Animation, count: u32, elapsed: f64) -> (f64, bool) {
    let (curve, duration) = match animation {
        Animation::Timing { curve, duration, .. } => (curve, duration),
        Animation::Spring { response, .. } => (Curve::Linear, response),
    };
    let total = duration * f64::from(count);
    if elapsed >= total {
        return (1.0, false);
    }
    let leg = (elapsed / duration).floor();
    let local = curve.value(elapsed / duration - leg);
    let value = if (leg as u32).is_multiple_of(2) { local } else { 1.0 - local };
    (value, true)
}
