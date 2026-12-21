//! Image decode, crop, resize and encode, in place of ImageIO and Core Image.

use std::io::Cursor;

/// Decoded pixels, 8-bit RGBA, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub trait ImageCodec: Send + Sync {
    /// `CGImageSourceCreateImageAtIndex(_, 0, nil)`: the first frame of any supported format.
    fn decode(&self, data: &[u8]) -> Option<Image>;
    /// `CGImage.cropping(to:)`: the part of the rectangle inside the image; `None` when empty.
    fn crop(&self, image: &Image, x: u32, y: u32, width: u32, height: u32) -> Option<Image>;
    /// A Lanczos resample to exactly `width` by `height`.
    fn resize(&self, image: &Image, width: u32, height: u32) -> Image;
    /// JPEG at `quality` from 0 to 1, alpha dropped.
    fn encode_jpeg(&self, image: &Image, quality: f32) -> Option<Vec<u8>>;
    fn encode_png(&self, image: &Image) -> Option<Vec<u8>>;
}

/// The `image` crate: the same code on Windows and Linux.
#[derive(Debug, Default, Clone, Copy)]
pub struct RustImageCodec;

fn buffer(image: &Image) -> Option<image::RgbaImage> {
    image::RgbaImage::from_raw(image.width, image.height, image.rgba.clone())
}

fn from_buffer(buffer: image::RgbaImage) -> Image {
    Image { width: buffer.width(), height: buffer.height(), rgba: buffer.into_raw() }
}

impl ImageCodec for RustImageCodec {
    fn decode(&self, data: &[u8]) -> Option<Image> {
        let decoded = image::ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?.decode().ok()?;
        Some(from_buffer(decoded.to_rgba8()))
    }

    fn crop(&self, image: &Image, x: u32, y: u32, width: u32, height: u32) -> Option<Image> {
        let right = x.saturating_add(width).min(image.width);
        let bottom = y.saturating_add(height).min(image.height);
        if x >= right || y >= bottom {
            return None;
        }
        let source = buffer(image)?;
        Some(from_buffer(image::imageops::crop_imm(&source, x, y, right - x, bottom - y).to_image()))
    }

    fn resize(&self, image: &Image, width: u32, height: u32) -> Image {
        match buffer(image) {
            Some(source) if source.width() == width && source.height() == height => from_buffer(source),
            Some(source) => from_buffer(image::imageops::resize(
                &source,
                width.max(1),
                height.max(1),
                image::imageops::FilterType::Lanczos3,
            )),
            None => image.clone(),
        }
    }

    fn encode_jpeg(&self, image: &Image, quality: f32) -> Option<Vec<u8>> {
        let rgb = image::DynamicImage::ImageRgba8(buffer(image)?).to_rgb8();
        let mut out = Vec::new();
        let quality = (quality.clamp(0.0, 1.0) * 100.0).round().max(1.0) as u8;
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode_image(&rgb).ok()?;
        Some(out)
    }

    fn encode_png(&self, image: &Image) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        buffer(image)?.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
        Some(out)
    }
}

#[cfg(feature = "testing")]
pub mod testing {
    use super::{Image, ImageCodec};

    /// The stub that cannot read anything, for the unreadable-screenshot paths.
    #[derive(Debug, Default, Clone, Copy)]
    pub struct UnreadableImageCodec;

    impl ImageCodec for UnreadableImageCodec {
        fn decode(&self, _data: &[u8]) -> Option<Image> {
            None
        }
        fn crop(&self, _image: &Image, _x: u32, _y: u32, _width: u32, _height: u32) -> Option<Image> {
            None
        }
        fn resize(&self, image: &Image, _width: u32, _height: u32) -> Image {
            image.clone()
        }
        fn encode_jpeg(&self, _image: &Image, _quality: f32) -> Option<Vec<u8>> {
            None
        }
        fn encode_png(&self, _image: &Image) -> Option<Vec<u8>> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(width: u32, height: u32) -> Image {
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let on = (x + y) % 2 == 0;
                rgba.extend_from_slice(&[if on { 255 } else { 0 }, 128, 40, 255]);
            }
        }
        Image { width, height, rgba }
    }

    #[test]
    fn png_round_trips_exactly() {
        let codec = RustImageCodec;
        let image = checker(7, 5);
        let png = codec.encode_png(&image).unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_eq!(codec.decode(&png).unwrap(), image);
    }

    #[test]
    fn jpeg_decodes_to_the_same_size() {
        let codec = RustImageCodec;
        let jpeg = codec.encode_jpeg(&checker(16, 9), 0.9).unwrap();
        assert!(jpeg.starts_with(&[0xFF, 0xD8]));
        let decoded = codec.decode(&jpeg).unwrap();
        assert_eq!((decoded.width, decoded.height), (16, 9));
    }

    #[test]
    fn crop_clips_to_the_image_and_resize_hits_the_target() {
        let codec = RustImageCodec;
        let image = checker(10, 10);
        let cropped = codec.crop(&image, 8, 8, 5, 5).unwrap();
        assert_eq!((cropped.width, cropped.height), (2, 2));
        assert!(codec.crop(&image, 10, 0, 2, 2).is_none());
        let resized = codec.resize(&image, 4, 3);
        assert_eq!((resized.width, resized.height, resized.rgba.len()), (4, 3, 48));
        assert!(codec.decode(b"not an image").is_none());
    }
}
