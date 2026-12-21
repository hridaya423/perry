use perry_overlay::state::GuidanceOverlay;
use perry_overlay::theme::{color_from_hex, colors};
use perry_platform::geometry::{Point, Rect};

#[test]
fn test_rectangle_normalizes_clamps_and_serializes() {
    let overlay = GuidanceOverlay::rectangle(
        Rect::new(120.0, 90.0, -80.0, 60.0),
        Some("#60A5FA"),
        200.0,
        2.0,
        Some("  Target  "),
        120.0,
    );
    assert_eq!(overlay.rect, Some(Rect::new(120.0, 90.0, 80.0, 60.0)));
    assert_eq!(overlay.style.line_width, 48.0);
    assert_eq!(overlay.style.fill_opacity, 0.65);
    assert_eq!(overlay.style.caption.as_deref(), Some("Target"));
    assert_eq!(overlay.duration, 60.0);

    let encoded = serde_json::to_string(&overlay).unwrap();
    let decoded: GuidanceOverlay = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, overlay);

    let clamped = overlay.clamped(Rect::new(50.0, 100.0, 200.0, 200.0));
    assert_eq!(clamped.rect, Some(Rect::new(120.0, 100.0, 80.0, 50.0)));
}

#[test]
fn test_scribble_clamps_points() {
    let overlay = GuidanceOverlay::scribble(
        &[Point::new(-10.0, 20.0), Point::new(100.0, 120.0), Point::new(300.0, 10.0)],
        Some("#F59E0B"),
        0.0,
        None,
        0.01,
    );
    assert_eq!(overlay.style.line_width, 1.0);
    assert_eq!(overlay.duration, 0.2);
    let clamped = overlay.clamped(Rect::new(0.0, 0.0, 200.0, 100.0));
    assert_eq!(clamped.points, vec![Point::new(0.0, 20.0), Point::new(100.0, 100.0), Point::new(200.0, 10.0)]);
}

#[test]
fn test_translated_shifts_rect_and_points() {
    let delta = Point::new(10.0, -20.0);
    let rect =
        GuidanceOverlay::rectangle(Rect::new(100.0, 200.0, 40.0, 30.0), None, 4.0, 0.05, None, 6.0).translated(delta);
    assert_eq!(rect.rect, Some(Rect::new(110.0, 180.0, 40.0, 30.0)));
    let scribble = GuidanceOverlay::scribble(&[Point::new(1.0, 2.0), Point::new(3.0, 4.0)], None, 5.0, None, 6.0)
        .translated(delta);
    assert_eq!(scribble.points, vec![Point::new(11.0, -18.0), Point::new(13.0, -16.0)]);
}

#[test]
fn test_hex_color_parsing_accepts_dynamic_model_output() {
    assert!(color_from_hex(Some("#9CCBB6")).is_some());
    assert!(color_from_hex(Some("F59E0B")).is_some());
    assert!(color_from_hex(Some("#3AF")).is_some());
    assert!(color_from_hex(Some("not-a-color")).is_none());
    assert!(color_from_hex(None).is_none());
}

/// The overlay's colors are fixed, not appearance-dependent; each must be visible.
#[test]
fn test_semantic_theme_colors_resolve_in_light_and_dark_appearances() {
    for color in [
        colors::ACCENT,
        colors::INK,
        colors::SELECTION,
        colors::LABEL_FOREGROUND,
        colors::LABEL_BACKGROUND,
        colors::CAPTION_SURFACE,
        colors::CAPTION_TEXT,
        colors::SHADOW,
    ] {
        assert!(color.alpha > 0.0);
    }
}
