//! Renders the overlay's reference PNGs and frame strips to
//! `build/evidence/overlay/`: every eye state, the character in every mood,
//! ink marks, the guide ring, the notch shape, and at least 12 frames of
//! each animation, one strip per eye state (`strips/eye-state-*`: rest with a
//! blink, glance, gaze following a moving target, listening, thinking) and one
//! for an ink stroke drawing and then removed at once, as on the Mac (`strips/ink-draw-remove`).
//! `cargo run -p perry-overlay --example overlay_evidence`

use std::path::PathBuf;

use perry_overlay::character::{self, Mood, Motion, Rig};
use perry_overlay::companion_follower::OverlayScene;
use perry_overlay::eyes::NotchEyes;
use perry_overlay::notch_shape::NotchShape;
use perry_overlay::state::{BuddyState, ExternalCursor, EyeMood, GuidanceOverlay, OverlayState, VoicePhase};
use perry_overlay::theme::paint::Canvas;
use perry_overlay::theme::raster::rasterize;
use perry_overlay::theme::{rect, rgb, srgb, white};
use perry_platform::displays::Display;
use perry_platform::geometry::{Point, Rect, Size};
use perry_platform::overlay::{DisplayList, Rgba};
use tiny_skia::{Pixmap, PixmapPaint, Transform};
use uuid::Uuid;

fn out(name: &str) -> PathBuf {
    let dir = std::env::var_os("PERRY_EVIDENCE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../build/evidence/overlay"));
    std::fs::create_dir_all(dir.join("strips")).unwrap();
    dir.join(name)
}

fn measure(text: &str, size: f64, weight: u16) -> f64 {
    perry_overlay::host::measure(text, size, weight)
}

fn save(list: &DisplayList, size: Size, background: Option<Rgba>, name: &str) {
    for scale in [1.0, 2.0] {
        rasterize(list, size.width, size.height, scale, background)
            .save_png(out(&format!("{name}@{scale}x.png")))
            .unwrap();
    }
}

/// Frames side by side, with a 2-point gap, at 2x.
fn strip(frames: &[DisplayList], size: Size, background: Rgba, name: &str) {
    let scale = 2.0;
    let gap = 2.0;
    let mut sheet =
        Pixmap::new(((size.width + gap) * frames.len() as f64 * scale) as u32, (size.height * scale) as u32).unwrap();
    sheet.fill(tiny_skia::Color::from_rgba8(40, 40, 40, 255));
    for (i, frame) in frames.iter().enumerate() {
        let tile = rasterize(frame, size.width, size.height, scale, Some(background));
        sheet.draw_pixmap(
            ((size.width + gap) * i as f64 * scale) as i32,
            0,
            tile.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    sheet.save_png(out(&format!("strips/{name}.png"))).unwrap();
}

fn display(frame: Rect) -> Display {
    Display { id: "evidence".into(), frame, visible_frame: frame, scale: 2.0, has_notch: false }
}

const BACKDROP: Rgba = srgb(0.80, 0.83, 0.88);
const DESKTOP: Rgba = srgb(0.93, 0.92, 0.90);

fn eyes() {
    let states = [
        ("resting", EyeMood::Resting, false),
        ("hover", EyeMood::Resting, true),
        ("listening", EyeMood::Listening, false),
        ("working", EyeMood::Working, false),
        ("needs-you", EyeMood::NeedsYou, false),
        ("asleep", EyeMood::Asleep, false),
    ];
    for (name, mood, hover) in states {
        for notch in [Some(Size::new(185.0, 32.0)), None] {
            let mut model = NotchEyes::new(notch, 1);
            model.set_mood(mood, 0.0);
            if hover {
                model.hover(true, 0.0);
            }
            let mut canvas = Canvas::new();
            model.draw(&mut canvas, 340.0, notch.map_or(24.0, |n| n.height), 2.0);
            let kind = if notch.is_some() { "notch" } else { "pill" };
            save(&canvas.into_list(), Size::new(340.0, 48.0), Some(BACKDROP), &format!("eyes-{kind}-{name}"));
        }
    }
    let size = Size::new(340.0, 48.0);
    let sample = |model: &NotchEyes, t: f64, height: f64| {
        let mut canvas = Canvas::new();
        model.draw(&mut canvas, 340.0, height, t);
        canvas.into_list()
    };
    let notch = Some(Size::new(185.0, 32.0));
    let mut blink = NotchEyes::new(notch, 11);
    blink.start(0.0);
    let start = blink.next_wake(0.0).unwrap();
    blink.advance(start);
    let mut frames = Vec::new();
    for i in 0..14 {
        let t = start + f64::from(i) * 0.0125;
        blink.advance(t);
        frames.push(sample(&blink, t, 32.0));
    }
    strip(&frames, size, BACKDROP, "eyes-blink");

    let mut hover = NotchEyes::new(notch, 1);
    hover.hover(true, 0.0);
    strip(
        &(0..16).map(|i| sample(&hover, f64::from(i) * 0.03, 32.0)).collect::<Vec<_>>(),
        size,
        BACKDROP,
        "eyes-hover-swell",
    );
    hover.hover(false, 1.0);
    strip(
        &(0..14).map(|i| sample(&hover, 1.0 + f64::from(i) * 0.03, 32.0)).collect::<Vec<_>>(),
        size,
        BACKDROP,
        "eyes-hover-release",
    );

    let mut pill = NotchEyes::new(None, 1);
    pill.set_mood(EyeMood::Listening, 0.0);
    strip(
        &(0..16).map(|i| sample(&pill, f64::from(i) * 0.03, 24.0)).collect::<Vec<_>>(),
        size,
        BACKDROP,
        "eyes-pill-appears-listening",
    );

    let mut mood = NotchEyes::new(notch, 1);
    mood.set_mood(EyeMood::Working, 0.0);
    mood.set_mood(EyeMood::NeedsYou, 1.0);
    strip(
        &(0..14).map(|i| sample(&mood, 1.0 + f64::from(i) * 0.02, 32.0)).collect::<Vec<_>>(),
        size,
        BACKDROP,
        "eyes-working-to-needs-you",
    );
    let mut active = NotchEyes::new(notch, 1);
    active.set_mood(EyeMood::Listening, 0.0);
    strip(
        &(0..16).map(|i| sample(&active, f64::from(i) * 0.03, 32.0)).collect::<Vec<_>>(),
        size,
        BACKDROP,
        "eyes-wing-grows-listening",
    );

    let mut glance = NotchEyes::new(notch, 2);
    glance.set_mood(EyeMood::Working, 0.0);
    glance.start(0.0);
    let mut t = 0.0;
    while let Some(next) = glance.next_wake(t).filter(|next| *next < 600.0) {
        t = next;
        let before = glance.snapshot().look;
        glance.advance(t);
        if glance.snapshot().look != before && glance.snapshot().look.width != 0.0 {
            break;
        }
    }
    strip(
        &(0..14)
            .map(|i| {
                let at = t + f64::from(i) * 0.02;
                glance.advance(at);
                sample(&glance, at, 32.0)
            })
            .collect::<Vec<_>>(),
        size,
        BACKDROP,
        "eyes-glance",
    );
}

fn eye_state_strips() {
    let size = Size::new(340.0, 48.0);
    let notch = Some(Size::new(185.0, 32.0));
    let sample = |model: &NotchEyes, t: f64| {
        let mut canvas = Canvas::new();
        model.draw(&mut canvas, 340.0, 32.0, t);
        canvas.into_list()
    };

    let mut rest = NotchEyes::new(notch, 11);
    rest.start(0.0);
    let blink_at = rest.next_wake(0.0).unwrap();
    rest.advance(blink_at);
    let frames: Vec<DisplayList> = (0..16)
        .map(|i| {
            let t = blink_at + f64::from(i) * 0.012;
            rest.advance(t);
            sample(&rest, t)
        })
        .collect();
    strip(&frames, size, BACKDROP, "eye-state-rest-blink");

    let mut glance = NotchEyes::new(notch, 2);
    glance.start(0.0);
    let mut t = 0.0;
    while let Some(next) = glance.next_wake(t).filter(|next| *next < 600.0) {
        t = next;
        let before = glance.snapshot().look;
        glance.advance(t);
        if glance.snapshot().look != before && glance.snapshot().look.width != 0.0 {
            break;
        }
    }
    let frames: Vec<DisplayList> = (0..16)
        .map(|i| {
            let at = t + f64::from(i) * 0.09;
            glance.advance(at);
            sample(&glance, at)
        })
        .collect();
    strip(&frames, size, BACKDROP, "eye-state-glance-follow");

    for (name, mood) in [("listening", EyeMood::Listening), ("thinking", EyeMood::Working)] {
        let mut model = NotchEyes::new(notch, 1);
        model.set_mood(mood, 0.0);
        let frames: Vec<DisplayList> = (0..16).map(|i| sample(&model, f64::from(i) * 0.03)).collect();
        strip(&frames, size, BACKDROP, &format!("eye-state-{name}"));
    }

    let tile = Size::new(90.0, 90.0);
    let mut motion = Motion::new();
    let frames: Vec<DisplayList> = (0..16)
        .map(|i| {
            let t = f64::from(i) / 60.0;
            let step = f64::from(i);
            let position = if i < 8 { Point::new(step * 12.0, 0.0) } else { Point::new(84.0, (step - 7.0) * -12.0) };
            let rig = motion.rig(t, position, Mood::Resting, 0.0, false);
            let mut canvas = Canvas::new();
            character::draw(&mut canvas, &rig.pose(), Point::new(45.0, 45.0), 44.0, character::SAGE);
            canvas.into_list()
        })
        .collect();
    strip(&frames, tile, DESKTOP, "eye-state-gaze-follow");
}

fn ink_draw_remove_strip() {
    let frame = Rect::new(0.0, 0.0, 480.0, 300.0);
    let mark = GuidanceOverlay::scribble(
        &[Point::new(120.0, 200.0), Point::new(200.0, 160.0), Point::new(280.0, 210.0), Point::new(360.0, 150.0)],
        None,
        5.0,
        None,
        6.0,
    );
    let mut state = OverlayState { guidance_overlays: vec![mark], ..OverlayState::default() };
    let mut scene = OverlayScene::new(display(frame), Point::new(5_000.0, 5_000.0));
    let drawing: Vec<f64> = (0..10).map(|i| f64::from(i) * 0.1).collect();
    let mut frames = run_scene(&mut scene, &state, &drawing);
    run_scene(&mut scene, &state, &[3.0]);
    state.guidance_overlays.clear();
    let fading: Vec<f64> = (1..4).map(|i| 3.0 + f64::from(i) * 0.036).collect();
    frames.extend(run_scene(&mut scene, &state, &fading));
    strip(&frames, frame.size(), DESKTOP, "ink-draw-remove");
}

fn character_sheet() {
    let cell = 110.0;
    let rigs: Vec<(Mood, Rig)> = Mood::ALL
        .iter()
        .map(|mood| {
            let still = if *mood == Mood::Sleeping { 50.0 } else { 0.0 };
            let base = if *mood == Mood::Sleeping { Mood::Resting } else { *mood };
            (*mood, Rig { still_for: still, mic_level: 0.6, ..Rig::new(base, 0.5, 2.2) })
        })
        .collect();
    for (size, label) in [(44.0, "44"), (24.0, "24")] {
        let mut canvas = Canvas::new();
        for (i, (_, rig)) in rigs.iter().enumerate() {
            let center = Point::new(cell / 2.0 + cell * i as f64, cell / 2.0);
            character::draw(&mut canvas, &rig.pose(), center, size, character::SAGE);
        }
        save(&canvas.into_list(), Size::new(cell * 8.0, cell), Some(DESKTOP), &format!("character-moods-{label}pt"));
    }
    for (mood, rig) in &rigs {
        let mut canvas = Canvas::new();
        character::draw(&mut canvas, &rig.pose(), Point::new(60.0, 60.0), 44.0, character::SAGE);
        save(
            &canvas.into_list(),
            Size::new(120.0, 120.0),
            Some(DESKTOP),
            &format!("character-{}", format!("{mood:?}").to_lowercase()),
        );
    }
    let tile = Size::new(90.0, 90.0);
    for mood in Mood::ALL {
        let frames: Vec<DisplayList> = (0..16)
            .map(|i| {
                let t = 10.0 + f64::from(i) / 30.0;
                let base = if mood == Mood::Sleeping { Mood::Resting } else { mood };
                let rig = Rig {
                    still_for: if mood == Mood::Sleeping { 50.0 + f64::from(i) / 6.0 } else { 0.0 },
                    mic_level: 0.5 + 0.4 * (f64::from(i) * 0.9).sin(),
                    ..Rig::new(
                        base,
                        f64::from(i) / 16.0,
                        if mood == Mood::Sleeping { 10.0 + f64::from(i) / 6.0 } else { t },
                    )
                };
                let mut canvas = Canvas::new();
                character::draw(&mut canvas, &rig.pose(), Point::new(45.0, 45.0), 44.0, character::SAGE);
                canvas.into_list()
            })
            .collect();
        strip(&frames, tile, DESKTOP, &format!("character-{}", format!("{mood:?}").to_lowercase()));
    }
    let blend: Vec<DisplayList> = (0..14)
        .map(|i| {
            let rig = Rig {
                previous_mood: Some(Mood::Working),
                ..Rig::new(Mood::NeedsYou, f64::from(i) * 0.025, 3.0 + f64::from(i) * 0.025)
            };
            let mut canvas = Canvas::new();
            character::draw(&mut canvas, &rig.pose(), Point::new(45.0, 45.0), 44.0, character::SAGE);
            canvas.into_list()
        })
        .collect();
    strip(&blend, tile, DESKTOP, "character-blend-working-to-needs-you");
    let mut motion = Motion::new();
    let travel: Vec<DisplayList> = (0..16)
        .map(|i| {
            let t = f64::from(i) / 60.0;
            let rig = motion.rig(t, Point::new(f64::from(i) * 12.0, 0.0), Mood::Resting, 0.0, false);
            let mut canvas = Canvas::new();
            character::draw(&mut canvas, &rig.pose(), Point::new(45.0, 45.0), 44.0, character::SAGE);
            canvas.into_list()
        })
        .collect();
    strip(&travel, tile, DESKTOP, "character-travel-right");
}

fn run_scene(scene: &mut OverlayScene, state: &OverlayState, times: &[f64]) -> Vec<DisplayList> {
    let mut last = DisplayList::default();
    times
        .iter()
        .map(|t| {
            if let Some(list) = scene.frame(state, *t, &measure).list {
                last = list;
            }
            last.clone()
        })
        .collect()
}

fn ink() {
    let frame = Rect::new(0.0, 0.0, 480.0, 300.0);
    let size = frame.size();
    let target = Rect::new(170.0, 110.0, 120.0, 44.0);
    let marks: Vec<(&str, GuidanceOverlay)> = vec![
        ("ring", GuidanceOverlay::ring_mark(target, 8.0, None, Some("Per cent"), 6.0)),
        ("rectangle", GuidanceOverlay::rectangle(target, None, 4.0, 0.05, Some("Selection"), 6.0)),
        (
            "scribble",
            GuidanceOverlay::scribble(
                &[
                    Point::new(120.0, 200.0),
                    Point::new(200.0, 160.0),
                    Point::new(280.0, 210.0),
                    Point::new(360.0, 150.0),
                ],
                None,
                5.0,
                None,
                6.0,
            ),
        ),
        ("point", GuidanceOverlay::point_mark(Point::new(target.mid_x(), target.mid_y()), None, Some("1. Open"), 6.0)),
        ("arrow", GuidanceOverlay::arrow_mark(target, None, None, 6.0)),
        ("underline", GuidanceOverlay::underline_mark(target, None, None, 6.0)),
        ("amber-ring", GuidanceOverlay::ellipse(rect::inset(target, -6.0, -6.0), Some("#F59E0B"), 3.0, 0.0, None, 1.2)),
    ];
    for (name, mark) in marks {
        let state = OverlayState { guidance_overlays: vec![mark.clone()], ..OverlayState::default() };
        let mut scene = OverlayScene::new(display(frame), Point::new(5_000.0, 5_000.0));
        let settled = run_scene(&mut scene, &state, &[0.0, 3.0]);
        save(settled.last().unwrap(), size, Some(DESKTOP), &format!("ink-{name}"));
        let mut scene = OverlayScene::new(display(frame), Point::new(5_000.0, 5_000.0));
        let times: Vec<f64> = (0..16).map(|i| f64::from(i) * 0.075).collect();
        strip(&run_scene(&mut scene, &state, &times), size, DESKTOP, &format!("ink-{name}-draw-on"));
    }
    let trail: Vec<Point> = (0..40)
        .map(|i| {
            let a = f64::from(i) / 40.0 * 5.6;
            Point::new(240.0 + 90.0 * a.cos(), 150.0 + 60.0 * a.sin())
        })
        .collect();
    let live = OverlayState { circle_live_points: trail.clone(), ..OverlayState::default() };
    let mut scene = OverlayScene::new(display(frame), Point::new(5_000.0, 5_000.0));
    save(&run_scene(&mut scene, &live, &[0.0])[0], size, Some(DESKTOP), "selection-trail");
    let snapped = OverlayState {
        circle_live_points: trail,
        circle_snapped_rect: Some(Rect::new(170.0, 110.0, 140.0, 80.0)),
        circle_snap_label: Some("Chart".into()),
        ..OverlayState::default()
    };
    save(&run_scene(&mut scene, &snapped, &[1.0])[0], size, Some(DESKTOP), "selection-snapped");
    let moved = OverlayState { circle_snapped_rect: Some(Rect::new(120.0, 90.0, 220.0, 120.0)), ..snapped.clone() };
    let times: Vec<f64> = (0..14).map(|i| 2.0 + f64::from(i) * 0.015).collect();
    strip(&run_scene(&mut scene, &moved, &times), size, DESKTOP, "selection-snap-resize");
}

fn guide_ring() {
    let frame = Rect::new(0.0, 0.0, 480.0, 300.0);
    let tile = Rect::new(196.0, 80.0, 92.0, 66.0);
    let state = OverlayState {
        overlay_visible: true,
        control_glow_rect: Some(rect::inset(tile, -6.0, -6.0)),
        control_glow_label: Some("Dark".into()),
        detected_element_location: Some(Point::new(tile.mid_x(), tile.mid_y())),
        detected_element_frame: Some(tile),
        buddy_state: BuddyState::Guiding,
        ..OverlayState::default()
    };
    let mut scene = OverlayScene::new(display(frame), Point::new(5_000.0, 5_000.0));
    let settled = run_scene(&mut scene, &state, &[0.0, 4.0]);
    let mut list = DisplayList::default();
    let mut tile_canvas = Canvas::new();
    tile_canvas.fill(perry_overlay::theme::paint::Path::continuous_rounded_rect(tile, 10.0), rgb(0x2B3A8C));
    list.items.extend(tile_canvas.into_list().items);
    list.items.extend(settled[1].items.clone());
    save(&list, frame.size(), Some(DESKTOP), "guide-ring");
    let mut scene = OverlayScene::new(display(frame), Point::new(5_000.0, 5_000.0));
    let times: Vec<f64> = (0..24).map(|i| f64::from(i) * 0.15).collect();
    strip(&run_scene(&mut scene, &state, &times), frame.size(), DESKTOP, "guide-ring-pulse");

    let mut scene = OverlayScene::new(display(frame), Point::new(60.0, 60.0));
    let visible = OverlayState { overlay_visible: true, ..OverlayState::default() };
    run_scene(&mut scene, &visible, &[0.0]);
    scene.pointer_moved(Point::new(360.0, 200.0));
    let times: Vec<f64> = (0..16).map(|i| 0.01 + f64::from(i) * 0.03).collect();
    strip(&run_scene(&mut scene, &visible, &times), frame.size(), DESKTOP, "companion-travel");
    let parked = OverlayState {
        detected_element_location: Some(Point::new(tile.mid_x(), tile.mid_y())),
        detected_element_frame: Some(tile),
        ..visible.clone()
    };
    strip(
        &run_scene(&mut scene, &parked, &(0..16).map(|i| 1.0 + f64::from(i) * 0.03).collect::<Vec<_>>()),
        frame.size(),
        DESKTOP,
        "companion-parks-on-target",
    );

    let ghost = ExternalCursor {
        id: Uuid::new_v4(),
        location: Point::new(120.0, 120.0),
        caption: Some("Clicking Save".into()),
        accent_hex: None,
    };
    let mut state = OverlayState { external_cursors: vec![ghost.clone()], ..OverlayState::default() };
    let mut scene = OverlayScene::new(display(frame), Point::new(5_000.0, 5_000.0));
    let first = run_scene(&mut scene, &state, &[0.0]);
    save(&first[0], frame.size(), Some(DESKTOP), "ghost-cursor");
    state.external_cursors[0].location = Point::new(330.0, 190.0);
    strip(
        &run_scene(&mut scene, &state, &(0..16).map(|i| 0.02 + f64::from(i) * 0.02).collect::<Vec<_>>()),
        frame.size(),
        DESKTOP,
        "ghost-cursor-travel",
    );

    let calibration = OverlayState {
        overlay_visible: true,
        guidance_overlays: vec![GuidanceOverlay::ring_mark(tile, 8.0, None, Some("Calibration anchor"), 20.0)],
        ..OverlayState::default()
    };
    let mut scene = OverlayScene::new(display(frame), Point::new(100.0, 100.0));
    strip(
        &run_scene(&mut scene, &calibration, &(0..16).map(|i| f64::from(i) * 0.22).collect::<Vec<_>>()),
        frame.size(),
        DESKTOP,
        "calibration-box-pulse",
    );

    let speaking = OverlayState {
        overlay_visible: true,
        voice_state: VoicePhase::Responding,
        task_bubble_text: Some("Speaking".into()),
        ..OverlayState::default()
    };
    let mut scene = OverlayScene::new(display(frame), Point::new(140.0, 120.0));
    save(&run_scene(&mut scene, &speaking, &[0.0, 0.5])[1], frame.size(), Some(DESKTOP), "companion-task-bubble");
}

/// The glow as the Mac reference shows it (`docs/port/ui-reference/overlay.guide-highlight.png`,
/// a zoomed demo frame at about one pixel per point): System Settings' "Dark"
/// option, 80 by 79 points with its thumbnail and label, on a near-white card;
/// written at 1x for the side-by-side and at 2x.
fn guide_ring_reference() {
    let frame = Rect::new(0.0, 0.0, 200.0, 170.0);
    let target = Rect::new(60.0, 22.0, 80.0, 79.0);
    let thumbnail = Rect::new(target.x + 4.0, target.y + 15.0, 71.0, 45.0);
    let state = OverlayState {
        overlay_visible: true,
        control_glow_rect: Some(rect::inset(target, -6.0, -6.0)),
        control_glow_label: Some("Dark".into()),
        detected_element_location: Some(Point::new(thumbnail.mid_x(), thumbnail.mid_y() + 5.0)),
        detected_element_frame: Some(thumbnail),
        buddy_state: BuddyState::Guiding,
        ..OverlayState::default()
    };
    let mut scene = OverlayScene::new(display(frame), Point::new(5_000.0, 5_000.0));
    let settled = run_scene(&mut scene, &state, &[0.0, 4.0]);
    let mut backdrop = Canvas::new();
    let path = perry_overlay::theme::paint::Path::continuous_rounded_rect;
    backdrop.fill(path(Rect::new(-20.0, 4.0, 240.0, 200.0), 12.0), rgb(0xF6F6F6));
    backdrop.fill(path(thumbnail, 6.0), rgb(0x24308A));
    backdrop.fill(path(Rect::new(thumbnail.x, thumbnail.y, thumbnail.width, 17.0), 6.0), rgb(0x4B3FB0));
    backdrop.fill(path(Rect::new(thumbnail.x + 9.0, thumbnail.y + 9.0, 45.0, 6.0), 1.5), rgb(0x2D6BFF));
    backdrop.fill(path(Rect::new(thumbnail.x + 26.0, thumbnail.y + 24.0, 45.0, 21.0), 4.0), rgb(0x0B0E1C));
    backdrop.text(Point::new(target.mid_x() - 13.0, target.max_y() - 4.0), "Dark", 12.0, 500, white(0.45, 1.0));
    let mut list = backdrop.into_list();
    list.items.extend(settled[1].items.clone());
    let background = Some(rgb(0xFDFDFD));
    for (scale, name) in [(1.0, "guide-ring-light@ref.png"), (2.0, "guide-ring-light@2x.png")] {
        rasterize(&list, frame.width, frame.height, scale, background).save_png(out(name)).unwrap();
    }
}

fn eyes_tab() {
    let size = Size::new(262.0, 34.0);
    for (name, mood, hover) in [
        ("resting", EyeMood::Resting, false),
        ("hover", EyeMood::Resting, true),
        ("listening", EyeMood::Listening, false),
        ("working", EyeMood::Working, false),
        ("needs-you", EyeMood::NeedsYou, false),
        ("asleep", EyeMood::Asleep, false),
    ] {
        let mut model = NotchEyes::new(None, 1).with_resting_tab();
        model.set_mood(mood, 0.0);
        if hover {
            model.hover(true, 0.0);
        }
        let mut canvas = Canvas::new();
        model.draw(&mut canvas, size.width, 24.0, 2.0);
        save(&canvas.into_list(), size, Some(BACKDROP), &format!("eyes-tab-{name}"));
    }
}

fn notch_shape() {
    for (name, shape, w, h) in [("closed", NotchShape::CLOSED, 240.0, 38.0), ("open", NotchShape::OPEN, 476.0, 256.0)] {
        let mut canvas = Canvas::new();
        shape.surface(&mut canvas, Rect::new(24.0, 24.0, w, h), 40.0, true);
        save(
            &canvas.into_list(),
            Size::new(w + 48.0, h + 48.0),
            Some(white(0.85, 1.0)),
            &format!("notch-shape-{name}"),
        );
    }
}

fn main() {
    eyes();
    eye_state_strips();
    character_sheet();
    ink();
    ink_draw_remove_strip();
    guide_ring();
    guide_ring_reference();
    eyes_tab();
    notch_shape();
    println!("{}", out("").display());
}
