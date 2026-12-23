use perry_overlay::ink_stroke::ink_color;

fn patch(r: u8, g: u8, b: u8) -> Vec<u8> {
    (0..24 * 24).flat_map(|_| [r, g, b, 255]).collect()
}

#[test]
fn test_luminance_extremes() {
    assert!((ink_color::luminance(&patch(0, 0, 0)).unwrap_or(-1.0) - 0.0).abs() < 0.001);
    assert!((ink_color::luminance(&patch(255, 255, 255)).unwrap_or(-1.0) - 1.0).abs() < 0.001);
}

#[test]
fn test_dark_gets_mint_light_gets_teal() {
    assert_eq!(ink_color::hex(0.1), ink_color::on_dark_hex());
    assert_eq!(ink_color::hex(0.9), ink_color::ON_LIGHT_HEX);
    assert_eq!(ink_color::hex(ink_color::THRESHOLD), ink_color::ON_LIGHT_HEX);
    assert_eq!(ink_color::on_dark_hex(), "9CCBB6");
}

#[test]
fn test_empty_patch_returns_nil() {
    assert!(ink_color::luminance(&[]).is_none());
    assert!(ink_color::luminance(&[0, 0, 0]).is_none());
}
