//! `App/Talk/InkAccentSampler.swift`: ink that reads against what is under it.

use perry_brain::geometry::{CgPoint, CgRect};
use perry_overlay::ink_stroke::ink_color;
use perry_platform::image_codec::ImageCodec;

/// The ink colour for a mark at `element_center` (screen points), from the
/// 24-pixel patch of the window screenshot under it; `None` when the image
/// cannot be read or the patch falls outside it.
pub fn accent_hex(
    codec: &dyn ImageCodec,
    image_jpeg: &[u8],
    element_center: CgPoint,
    window_bounds: CgRect,
) -> Option<String> {
    if window_bounds.width() <= 0.0 || window_bounds.height() <= 0.0 {
        return None;
    }
    let image = codec.decode(image_jpeg)?;
    let scale_x = f64::from(image.width) / window_bounds.width();
    let scale_y = f64::from(image.height) / window_bounds.height();
    let patch = CgRect::new(
        (element_center.x - window_bounds.min_x()) * scale_x - 12.0,
        (element_center.y - window_bounds.min_y()) * scale_y - 12.0,
        24.0,
        24.0,
    )
    .integral();
    let left = patch.min_x().max(0.0);
    let top = patch.min_y().max(0.0);
    let right = patch.max_x().min(f64::from(image.width));
    let bottom = patch.max_y().min(f64::from(image.height));
    if right - left < 4.0 || bottom - top < 4.0 {
        return None;
    }
    let crop = codec.crop(&image, left as u32, top as u32, (right - left) as u32, (bottom - top) as u32)?;
    let pixels = codec.resize(&crop, 4, 4);
    ink_color::luminance(&pixels.rgba).map(ink_color::hex)
}
