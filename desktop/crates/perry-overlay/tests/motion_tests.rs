//! The animation curves against independently computed values: spring
//! offsets and velocities from a 20,000-step RK4 integration of
//! `e'' + (4π ζ / r) e' + (2π / r)² e = 0`, Bézier values from bisection.

use perry_overlay::theme::motion::{Animated, Animation, Curve, SpringMotion, repeat_autoreverse};

const SPRING_SAMPLES: [(f64, f64, f64, f64, f64, f64, f64); 20] = [
    (0.2, 0.6, 1.0, 0.0, 0.05, 0.398354236382, -14.553025994998),
    (0.2, 0.6, 1.0, 0.0, 0.1, -0.055902610276, -3.504715414443),
    (0.2, 0.6, 1.0, 0.0, 0.2, -0.009320209685, 0.861022670844),
    (0.2, 0.6, 1.0, 0.0, 0.4, -0.000664288459, 0.012268043911),
    (0.26, 0.95, -3.0, 40.0, 0.05, -1.332257670999, 24.714660496646),
    (0.26, 0.95, -3.0, 40.0, 0.1, -0.483951580348, 10.553744874347),
    (0.26, 0.95, -3.0, 40.0, 0.2, -0.040587500021, 1.142816711686),
    (0.26, 0.95, -3.0, 40.0, 0.4, 0.000257602422, -0.002683490212),
    (0.5, 1.0, 1.0, 0.0, 0.05, 0.868688544641, -4.212253129409),
    (0.5, 1.0, 1.0, 0.0, 0.1, 0.642260443530, -4.494373762402),
    (0.5, 1.0, 1.0, 0.0, 0.2, 0.284584310914, -2.558283328197),
    (0.5, 1.0, 1.0, 0.0, 0.4, 0.039542713807, -0.414455162117),
    (0.4, 1.3, 2.0, -5.0, 0.05, 1.571614375317, -9.758325606494),
    (0.4, 1.3, 2.0, -5.0, 0.1, 1.122384010415, -7.931625407000),
    (0.4, 1.3, 2.0, -5.0, 0.2, 0.542813707807, -3.989735157059),
    (0.4, 1.3, 2.0, -5.0, 0.4, 0.124355669617, -0.916777075590),
    (0.16, 0.72, 10.0, 0.0, 0.05, 2.971833594317, -134.668944824220),
    (0.16, 0.72, 10.0, 0.0, 0.1, -0.292841688176, -13.540307909550),
    (0.16, 0.72, 10.0, 0.0, 0.2, -0.003313155082, 1.465328024846),
    (0.16, 0.72, 10.0, 0.0, 0.4, -0.000138137788, 0.006902609530),
];

#[test]
fn spring_matches_the_integrated_equation_of_motion() {
    for (response, zeta, offset, velocity, t, e, v) in SPRING_SAMPLES {
        let (got_e, got_v) = SpringMotion::new(response, zeta, offset, velocity).state(t);
        assert!((got_e - e).abs() < 1e-7, "offset {response}/{zeta} at {t}: {got_e} vs {e}");
        assert!((got_v - v).abs() < 1e-6, "velocity {response}/{zeta} at {t}: {got_v} vs {v}");
    }
}

#[test]
fn spring_uses_swiftui_stiffness_and_damping() {
    let open = SpringMotion::new(0.36, 0.78, 1.0, 0.0);
    assert!((open.stiffness() - 304.6).abs() < 0.1);
    assert!((open.damping() - 27.2).abs() < 0.1);
    let close = SpringMotion::new(0.30, 0.95, 1.0, 0.0);
    assert!((close.stiffness() - 438.6).abs() < 0.1);
    assert!((close.damping() - 39.8).abs() < 0.1);
}

#[test]
fn spring_settles_within_its_envelope() {
    for (response, zeta, offset, velocity, ..) in SPRING_SAMPLES {
        let motion = SpringMotion::new(response, zeta, offset, velocity);
        let settle = motion.settle_time();
        assert!(settle > 0.0 && settle < 3.0, "{settle}");
        for i in 0..100 {
            let t = settle + f64::from(i) * 0.01;
            assert!(motion.state(t).0.abs() <= 1e-3, "{response}/{zeta} at {t}");
        }
    }
}

#[test]
fn bezier_curves_match_swiftui_timing_curves() {
    let ease_in_out = Curve::Bezier { x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 };
    let ease_out = Curve::Bezier { x1: 0.0, y1: 0.0, x2: 0.58, y2: 1.0 };
    for (x, io, out) in [
        (0.1, 0.019722453548311196, 0.16057215423753346),
        (0.25, 0.1291619310473198, 0.37813813082510966),
        (0.5, 0.5, 0.6846431874274606),
        (0.8, 0.9183401437341024, 0.9377179998632676),
    ] {
        assert!((ease_in_out.value(x) - io).abs() < 1e-7, "ease-in-out at {x}");
        assert!((ease_out.value(x) - out).abs() < 1e-7, "ease-out at {x}");
    }
    assert_eq!(Animation::ease_in_out(0.2), Animation::Timing { curve: ease_in_out, duration: 0.2, delay: 0.0 });
}

#[test]
fn a_retargeted_spring_keeps_its_position_and_velocity() {
    let mut value = Animated::new(0.0);
    value.set(100.0, 0.0, Some(Animation::spring(0.2, 0.6)));
    let (before, speed) = (value.value(0.05), value.velocity(0.05));
    value.set(-50.0, 0.05, Some(Animation::spring(0.2, 0.6)));
    assert!((value.value(0.05) - before).abs() < 1e-9);
    assert!((value.velocity(0.05) - speed).abs() < 1e-6);
    assert!((value.value(5.0) - -50.0).abs() < 1e-9);
    assert!(value.busy_until(5.0).is_none());
}

#[test]
fn retargeted_timing_curves_add_up_without_a_jump() {
    let mut value = Animated::new(0.0);
    value.set(1.0, 0.0, Some(Animation::ease_in_out(0.2)));
    let before = value.value(0.1);
    value.set(0.0, 0.1, Some(Animation::ease_in_out(0.2)));
    assert!((value.value(0.1) - before).abs() < 1e-9);
    assert_eq!(value.value(0.3), 0.0);
}

#[test]
fn an_autoreversing_pulse_runs_four_legs_then_shows_the_model_value() {
    let pulse = Animation::ease_in_out(0.82);
    assert_eq!(repeat_autoreverse(pulse, 4, 0.0), (0.0, true));
    assert!((repeat_autoreverse(pulse, 4, 0.82 - 1e-9).0 - 1.0).abs() < 1e-6);
    assert!((repeat_autoreverse(pulse, 4, 0.82 * 1.5).0 - 0.5).abs() < 1e-9);
    assert!(repeat_autoreverse(pulse, 4, 0.82 * 3.99).1);
    assert_eq!(repeat_autoreverse(pulse, 4, 0.82 * 4.0), (1.0, false));
}
