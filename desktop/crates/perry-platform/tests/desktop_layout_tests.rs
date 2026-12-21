//! `displays::layout`: system pixels to Perry's logical points across monitors
//! with different scales and negative origins.

use perry_platform::displays::layout::{DesktopLayout, Monitor, x11_scale};
use perry_platform::geometry::{Point, Rect};
use proptest::prelude::*;

fn monitor(id: &str, frame: Rect, scale: f64, primary: bool) -> Monitor {
    Monitor { id: id.into(), frame, work_area: frame, scale, primary }
}

fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.min_x() < b.max_x() - 1e-6
        && b.min_x() < a.max_x() - 1e-6
        && a.min_y() < b.max_y() - 1e-6
        && b.min_y() < a.max_y() - 1e-6
}

#[test]
fn test_single_monitor_divides_by_its_scale() {
    let mut primary = monitor("\\\\.\\DISPLAY1", Rect::new(0.0, 0.0, 3840.0, 2160.0), 2.0, true);
    primary.work_area = Rect::new(0.0, 0.0, 3840.0, 2064.0);
    let displays = DesktopLayout::new(vec![primary]).displays();
    assert_eq!(displays.len(), 1);
    assert_eq!(displays[0].frame, Rect::new(0.0, 0.0, 1920.0, 1080.0));
    assert_eq!(displays[0].visible_frame, Rect::new(0.0, 0.0, 1920.0, 1032.0));
    assert_eq!(displays[0].scale, 2.0);
    assert!(!displays[0].has_notch);
}

#[test]
fn test_primary_comes_first_whatever_the_order() {
    let layout = DesktopLayout::new(vec![
        monitor("left", Rect::new(-1920.0, 0.0, 1920.0, 1080.0), 1.0, false),
        monitor("main", Rect::new(0.0, 0.0, 2560.0, 1440.0), 1.0, true),
    ]);
    let ids: Vec<String> = layout.displays().into_iter().map(|display| display.id).collect();
    assert_eq!(ids, ["main", "left"]);
}

#[test]
fn test_mixed_scales_keep_the_shared_edge() {
    let layout = DesktopLayout::new(vec![
        monitor("main", Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0, true),
        monitor("right", Rect::new(1920.0, 0.0, 3840.0, 2160.0), 2.0, false),
    ]);
    let displays = layout.displays();
    assert_eq!(displays[1].frame, Rect::new(1920.0, 0.0, 1920.0, 1080.0));
    let physical = Point::new(1920.0 + 200.0, 400.0);
    assert_eq!(layout.to_logical_point(physical), Point::new(2020.0, 200.0));
    assert_eq!(layout.to_physical_point(Point::new(2020.0, 200.0)), physical);
}

#[test]
fn test_a_high_scale_monitor_left_of_the_primary_ends_at_zero() {
    let layout = DesktopLayout::new(vec![
        monitor("main", Rect::new(0.0, 0.0, 2560.0, 1440.0), 1.0, true),
        monitor("left", Rect::new(-3000.0, -500.0, 3000.0, 2000.0), 1.5, false),
    ]);
    let left = &layout.displays()[1];
    assert_eq!(left.frame, Rect::new(-2000.0, -500.0, 2000.0, 1333.3333333333333));
    assert_eq!(left.scale, 1.5);
}

#[test]
fn test_a_window_straddling_two_monitors_converts_through_the_larger_part() {
    let layout = DesktopLayout::new(vec![
        monitor("main", Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0, true),
        monitor("right", Rect::new(1920.0, 0.0, 3840.0, 2160.0), 2.0, false),
    ]);
    let mostly_right = Rect::new(1820.0, 100.0, 1000.0, 400.0);
    assert_eq!(layout.to_logical_rect(mostly_right), Rect::new(1870.0, 50.0, 500.0, 200.0));
    let mostly_main = Rect::new(1000.0, 100.0, 1000.0, 400.0);
    assert_eq!(layout.to_logical_rect(mostly_main), mostly_main);
}

#[test]
fn test_display_at_finds_the_display_in_points() {
    let layout = DesktopLayout::new(vec![
        monitor("main", Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.0, true),
        monitor("right", Rect::new(1920.0, 0.0, 3840.0, 2160.0), 2.0, false),
    ]);
    assert_eq!(layout.display_at(Point::new(3000.0, 500.0)).map(|display| display.id), Some("right".into()));
    assert_eq!(layout.display_at(Point::new(5000.0, 500.0)), None);
}

#[test]
fn test_no_monitors_is_an_empty_layout() {
    let layout = DesktopLayout::new(Vec::new());
    assert!(layout.displays().is_empty());
    assert_eq!(layout.to_logical_point(Point::new(5.0, 6.0)), Point::new(5.0, 6.0));
}

#[test]
fn test_x11_scale_reads_xft_dpi_then_gdk_scale() {
    assert_eq!(x11_scale(Some("Xft.antialias:\t1\nXft.dpi:\t144\n"), Some("2")), 1.5);
    assert_eq!(x11_scale(Some("Xft.antialias:\t1\n"), Some("2")), 2.0);
    assert_eq!(x11_scale(None, None), 1.0);
    assert_eq!(x11_scale(Some("Xft.dpi: 0"), Some("zero")), 1.0);
    assert_eq!(x11_scale(Some("Xft.dpi:\t96"), None), 1.0);
}

const SCALES: [f64; 6] = [1.0, 1.25, 1.5, 1.75, 2.0, 3.0];

/// A row or column of monitors attached edge to edge, with offsets along the
/// edge, any scale, and the primary anywhere, so origins go negative.
fn arbitrary_layout() -> impl Strategy<Value = Vec<Monitor>> {
    (prop::collection::vec((640u32..4000, 480u32..3000, 0usize..SCALES.len(), -600i32..600), 1..5), any::<bool>())
        .prop_flat_map(|(specs, vertical)| {
            let count = specs.len();
            (Just(specs), Just(vertical), 0..count)
        })
        .prop_map(|(specs, vertical, primary)| {
            let mut monitors = Vec::new();
            let mut cursor = 0.0;
            for (index, (width, height, scale, offset)) in specs.iter().enumerate() {
                let (width, height) = (f64::from(*width), f64::from(*height));
                let frame = if vertical {
                    Rect::new(f64::from(*offset), cursor, width, height)
                } else {
                    Rect::new(cursor, f64::from(*offset), width, height)
                };
                cursor += if vertical { height } else { width };
                monitors.push(Monitor {
                    id: format!("m{index}"),
                    frame,
                    work_area: frame,
                    scale: SCALES[*scale],
                    primary: index == primary,
                });
            }
            let shift = monitors[primary].frame;
            for monitor in &mut monitors {
                monitor.frame.x -= shift.x;
                monitor.frame.y -= shift.y;
                monitor.work_area = monitor.frame;
            }
            monitors
        })
}

proptest! {
    #[test]
    fn test_logical_monitors_never_overlap_and_keep_their_size(monitors in arbitrary_layout()) {
        let layout = DesktopLayout::new(monitors.clone());
        let placed: Vec<(Monitor, Rect)> = layout.monitors().map(|(monitor, rect)| (monitor.clone(), rect)).collect();
        prop_assert_eq!(placed.len(), monitors.len());
        for (index, (monitor, rect)) in placed.iter().enumerate() {
            prop_assert!((rect.width - monitor.frame.width / monitor.scale).abs() < 1e-6);
            prop_assert!((rect.height - monitor.frame.height / monitor.scale).abs() < 1e-6);
            for (_, other) in &placed[index + 1..] {
                prop_assert!(!overlaps(rect, other), "{rect:?} overlaps {other:?}");
            }
        }
        let primary = &placed[0];
        prop_assert!(primary.0.primary);
        prop_assert_eq!(primary.1.x, primary.0.frame.x / primary.0.scale);
        prop_assert_eq!(primary.1.y, primary.0.frame.y / primary.0.scale);
    }

    #[test]
    fn test_points_inside_a_monitor_round_trip(monitors in arbitrary_layout(), fx in 0.0f64..1.0, fy in 0.0f64..1.0, pick in 0usize..5) {
        let layout = DesktopLayout::new(monitors.clone());
        let monitor = &monitors[pick % monitors.len()];
        let physical = Point::new(monitor.frame.x + fx * (monitor.frame.width - 1.0), monitor.frame.y + fy * (monitor.frame.height - 1.0));
        let logical = layout.to_logical_point(physical);
        let display = layout.display_at(logical);
        prop_assert_eq!(display.map(|display| display.id), Some(monitor.id.clone()));
        let back = layout.to_physical_point(logical);
        prop_assert!((back.x - physical.x).abs() < 1e-6 && (back.y - physical.y).abs() < 1e-6, "{physical:?} came back as {back:?}");
    }

    #[test]
    fn test_rectangles_inside_a_monitor_round_trip(monitors in arbitrary_layout(), fx in 0.0f64..0.5, fy in 0.0f64..0.5, fw in 0.05f64..0.5, fh in 0.05f64..0.5, pick in 0usize..5) {
        let layout = DesktopLayout::new(monitors.clone());
        let monitor = &monitors[pick % monitors.len()];
        let frame = monitor.frame;
        let physical = Rect::new(frame.x + fx * frame.width, frame.y + fy * frame.height, fw * frame.width, fh * frame.height);
        let logical = layout.to_logical_rect(physical);
        prop_assert!((logical.width - physical.width / monitor.scale).abs() < 1e-6);
        let back = layout.to_physical_rect(logical);
        prop_assert!((back.x - physical.x).abs() < 1e-6 && (back.y - physical.y).abs() < 1e-6);
        prop_assert!((back.width - physical.width).abs() < 1e-6 && (back.height - physical.height).abs() < 1e-6);
    }

    #[test]
    fn test_equal_scales_are_a_plain_division(monitors in arbitrary_layout(), scale in 0usize..SCALES.len()) {
        let scale = SCALES[scale];
        let monitors: Vec<Monitor> = monitors.into_iter().map(|monitor| Monitor { scale, ..monitor }).collect();
        let layout = DesktopLayout::new(monitors);
        for (monitor, rect) in layout.monitors() {
            prop_assert!((rect.x - monitor.frame.x / scale).abs() < 1e-6, "{rect:?} for {:?}", monitor.frame);
            prop_assert!((rect.y - monitor.frame.y / scale).abs() < 1e-6);
        }
    }
}
