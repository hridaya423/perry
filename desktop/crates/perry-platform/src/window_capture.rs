//! Window screenshots, in place of ScreenCaptureKit.
//!
//! Every implementation refuses a protected app's window
//! (`perry_core::protected_apps`) and Perry's own windows, and captures one
//! window's own pixels, so Perry's overlays drawn above it never appear.

use futures::future::BoxFuture;

use crate::service::{ServiceError, ServiceResult};

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(target_os = "linux")]
pub mod portal;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(target_os = "linux")]
pub use linux::SystemWindowCapture;
#[cfg(windows)]
pub use windows::SystemWindowCapture;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedImage {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA, 8 bits per channel.
    pub rgba: Vec<u8>,
}

pub trait WindowCapture: Send + Sync {
    fn can_capture(&self) -> bool;
    fn capture(&self, window_id: u64) -> BoxFuture<'_, ServiceResult<CapturedImage>>;
}

pub const OWN_WINDOW: &str = "Perry does not capture its own windows";

/// Refuses a window of this process.
pub fn refuse_own(process_id: u32) -> ServiceResult<()> {
    if process_id == std::process::id() {
        return Err(ServiceError::Denied(OWN_WINDOW.into()));
    }
    Ok(())
}

/// The top-left `width` by `height` pixels of a BGRA (or BGRX) image whose rows are
/// `row_pitch` bytes apart, as opaque RGBA when `opaque`.
pub fn bgra_to_rgba(source: &[u8], row_pitch: usize, width: u32, height: u32, opaque: bool) -> Option<CapturedImage> {
    let (width_px, height_px) = (width as usize, height as usize);
    if width == 0
        || height == 0
        || row_pitch < width_px * 4
        || source.len() < row_pitch * height_px.saturating_sub(1) + width_px * 4
    {
        return None;
    }
    let mut rgba = Vec::with_capacity(width_px * height_px * 4);
    for row in 0..height_px {
        for pixel in source[row * row_pitch..row * row_pitch + width_px * 4].as_chunks::<4>().0 {
            rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], if opaque { 255 } else { pixel[3] }]);
        }
    }
    Some(CapturedImage { width, height, rgba })
}
