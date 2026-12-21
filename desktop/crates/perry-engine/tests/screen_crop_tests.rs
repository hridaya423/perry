use perry_brain::geometry::{CgRect, CgSize};
use perry_engine::agent::tools::screen::ScreenCrop;
use perry_platform::image_codec::{Image, ImageCodec, RustImageCodec};

fn fixture_png(width: u32, height: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let red = x < width / 2 && y >= height / 2;
            rgba.extend_from_slice(if red { &[255, 0, 0, 255] } else { &[0, 0, 255, 255] });
        }
    }
    RustImageCodec.encode_png(&Image { width, height, rgba }).unwrap()
}

#[test]
fn test_crop_scales_window_points_to_capture_pixels() {
    let png = fixture_png(400, 200);
    let cropped =
        ScreenCrop::jpeg(&RustImageCodec, &png, CgRect::new(0.0, 0.0, 100.0, 50.0), CgSize::new(200.0, 100.0))
            .expect("a crop");
    let image = RustImageCodec.decode(&cropped).expect("a JPEG");
    assert_eq!((image.width, image.height), (200, 100));
}

#[test]
fn test_crop_without_window_size_falls_back_to_raw_pixels() {
    let png = fixture_png(400, 200);
    let cropped = ScreenCrop::jpeg(&RustImageCodec, &png, CgRect::new(10.0, 10.0, 50.0, 40.0), CgSize::default())
        .expect("a crop");
    let image = RustImageCodec.decode(&cropped).expect("a JPEG");
    assert_eq!((image.width, image.height), (50, 40));
}

#[test]
fn test_degenerate_and_outside_crops_return_nil() {
    let png = fixture_png(100, 100);
    let window = CgSize::new(100.0, 100.0);
    assert!(ScreenCrop::jpeg(&RustImageCodec, &png, CgRect::new(0.0, 0.0, 0.0, 10.0), window).is_none());
    assert!(ScreenCrop::jpeg(&RustImageCodec, b"not an image", CgRect::new(0.0, 0.0, 10.0, 10.0), window).is_none());
    assert!(ScreenCrop::jpeg(&RustImageCodec, &png, CgRect::new(200.0, 200.0, 10.0, 10.0), window).is_none());
}
