use perry_overlay::ink_stroke::{self, DEFAULT_JITTER, DEFAULT_STEP};
use perry_platform::geometry::Point;

fn line() -> Vec<Point> {
    vec![Point::new(0.0, 0.0), Point::new(60.0, 4.0), Point::new(120.0, 0.0)]
}

#[test]
fn test_sampled_is_deterministic_per_seed() {
    let a = ink_stroke::sampled(&line(), DEFAULT_STEP, DEFAULT_JITTER, 42);
    let b = ink_stroke::sampled(&line(), DEFAULT_STEP, DEFAULT_JITTER, 42);
    assert_eq!(a, b);
    let c = ink_stroke::sampled(&line(), DEFAULT_STEP, DEFAULT_JITTER, 43);
    assert_ne!(a, c);
}

#[test]
fn test_sampled_densifies_and_preserves_endpoints() {
    let out = ink_stroke::sampled(&line(), 2.5, 0.6, 1);
    assert!(out.len() > line().len());
    assert_eq!(out.first(), line().first());
    assert_eq!(out.last(), line().last());
}

#[test]
fn test_zero_jitter_stays_on_the_spline() {
    let out = ink_stroke::sampled(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0)], DEFAULT_STEP, 0.0, 9);
    for p in out {
        assert!(p.y.abs() <= 0.001);
        assert!(p.x >= -0.001);
        assert!(p.x <= 100.001);
    }
}

#[test]
fn test_jitter_is_bounded() {
    let jitter = 0.6;
    let out = ink_stroke::sampled(&[Point::new(0.0, 0.0), Point::new(200.0, 0.0)], DEFAULT_STEP, jitter, 7);
    for p in &out[1..out.len() - 1] {
        assert!(p.y.abs() <= jitter + 0.001);
    }
}

#[test]
fn test_widths_match_sample_count_and_taper_ends() {
    let widths = ink_stroke::widths(20, 5.0, 3);
    assert_eq!(widths.len(), 20);
    assert!(widths[0] < widths[10]);
    assert!(widths[19] < widths[10]);
    for w in widths {
        assert!(w >= 0.5);
        assert!(w <= 5.9);
    }
}

#[test]
fn test_point_on_samples_tracks_arc_length() {
    let samples = [Point::new(0.0, 0.0), Point::new(50.0, 0.0), Point::new(100.0, 0.0)];
    assert!((ink_stroke::point_on(&samples, 0.0).map_or(-1.0, |p| p.x) - 0.0).abs() < 0.01);
    assert!((ink_stroke::point_on(&samples, 0.5).map_or(-1.0, |p| p.x) - 50.0).abs() < 0.01);
    assert!((ink_stroke::point_on(&samples, 1.0).map_or(-1.0, |p| p.x) - 100.0).abs() < 0.01);
    assert!(ink_stroke::point_on(&[], 0.5).is_none());
}

#[test]
fn test_stroke_shape_draw_on_progress_grows() {
    let samples = ink_stroke::sampled(&line(), DEFAULT_STEP, 0.0, 1);
    let widths = ink_stroke::widths(samples.len(), 4.0, 1);
    let half = ink_stroke::stroke_shape(&samples, &widths, 0.4).bounds();
    let full = ink_stroke::stroke_shape(&samples, &widths, 1.0).bounds();
    assert!(half.is_some());
    assert!(full.unwrap().width > half.unwrap().width);
}

#[test]
fn test_stroke_shape_rejects_mismatched_widths() {
    let path = ink_stroke::stroke_shape(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0)], &[4.0], 1.0);
    assert!(path.is_empty());
}
