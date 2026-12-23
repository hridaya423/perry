mod talk_support;

use std::cell::Cell;
use std::rc::Rc;

use perry_brain::geometry::{CgPoint, CgRect};
use perry_engine::talk::pointer_trace::{
    PerryWindow, PointerTraceOptions, PointerTraceRecorder, perry_interactive_frames,
};
use talk_support::main_actor;

#[test]
fn test_records_samples_with_window_and_perry_flags() {
    main_actor(async {
        let point = Rc::new(Cell::new(CgPoint::new(100.0, 100.0)));
        let current = point.clone();
        let recorder = PointerTraceRecorder::new(
            Box::new(move || current.get()),
            PointerTraceOptions {
                perry_frames: Box::new(|| vec![CgRect::new(0.0, 0.0, 50.0, 50.0)]),
                window_under: Box::new(|_| Some(42)),
                now: Box::new(|| 10.0),
                ..PointerTraceOptions::default()
            },
        );
        recorder.start();
        let first = recorder.record();
        assert_eq!(first.window_id, Some(42));
        assert!(!first.over_perry);
        point.set(CgPoint::new(10.0, 10.0));
        let second = recorder.record();
        assert!(second.over_perry);
        let samples = recorder.stop();
        assert_eq!(samples.len(), 2);
    });
}

#[test]
fn test_ring_buffer_drops_oldest_beyond_capacity() {
    let recorder = PointerTraceRecorder::new(
        Box::new(|| CgPoint::ZERO),
        PointerTraceOptions { capacity: 3, now: Box::new(|| 0.0), ..PointerTraceOptions::default() },
    );
    for _ in 0..5 {
        recorder.record();
    }
    assert_eq!(recorder.samples().len(), 3);
}

fn window(x: f64, y: f64, width: f64, height: f64) -> PerryWindow {
    PerryWindow { frame: CgRect::new(x, y, width, height), is_visible: true, ignores_mouse_events: false, alpha: 1.0 }
}

#[test]
fn test_click_through_and_invisible_windows_do_not_count_as_perry() {
    let screen = CgRect::new(0.0, 0.0, 1512.0, 982.0);
    let click_through = PerryWindow { ignores_mouse_events: true, ..window(0.0, 0.0, screen.width(), screen.height()) };
    let invisible = PerryWindow { is_visible: false, ..window(50.0, 50.0, 100.0, 100.0) };
    let panel = window(100.0, 100.0, 200.0, 100.0);

    let frames = perry_interactive_frames(&[click_through, invisible, panel]);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames.first().map(CgRect::width), Some(200.0));
}

#[test]
fn test_live_overlay_windows_are_not_counted_as_perry() {
    let screens = [CgRect::new(0.0, 0.0, 1512.0, 982.0), CgRect::new(1512.0, -200.0, 2560.0, 1440.0)];
    let overlays: Vec<PerryWindow> = screens
        .iter()
        .map(|screen| PerryWindow {
            ignores_mouse_events: true,
            ..window(screen.min_x(), screen.min_y(), screen.width(), screen.height())
        })
        .collect();
    let flagged = perry_interactive_frames(&overlays);
    for overlay in overlays.iter().filter(|window| window.ignores_mouse_events) {
        assert!(!flagged.contains(&overlay.frame), "click-through Perry window leaked into the deixis frame set");
    }
}
