use perry_brain::geometry::{CgPoint, CgRect};
use perry_engine::talk::ink_accent::accent_hex;
use perry_overlay::ink_stroke::ink_color;
use perry_platform::image_codec::{Image, ImageCodec, RustImageCodec};

fn make_jpeg(gray: u8, size: u32) -> Vec<u8> {
    let rgba = (0..size * size).flat_map(|_| [gray, gray, gray, 255]).collect();
    RustImageCodec.encode_jpeg(&Image { width: size, height: size, rgba }, 0.9).unwrap()
}

#[test]
fn test_mint_on_dark_teal_on_light() {
    let bounds = CgRect::new(500.0, 300.0, 100.0, 100.0);
    let center = CgPoint::new(550.0, 350.0);
    assert_eq!(accent_hex(&RustImageCodec, &make_jpeg(20, 64), center, bounds), Some(ink_color::on_dark_hex()));
    assert_eq!(
        accent_hex(&RustImageCodec, &make_jpeg(235, 64), center, bounds),
        Some(ink_color::ON_LIGHT_HEX.to_owned())
    );
}

#[test]
fn test_nil_on_bad_inputs() {
    let bounds = CgRect::new(0.0, 0.0, 100.0, 100.0);
    assert_eq!(accent_hex(&RustImageCodec, &[], CgPoint::ZERO, bounds), None);
    assert_eq!(accent_hex(&RustImageCodec, &make_jpeg(128, 64), CgPoint::ZERO, CgRect::default()), None);
}
