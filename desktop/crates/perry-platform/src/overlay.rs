//! A click-through, always-on-top drawing surface per display, in place of
//! the `NSPanel` overlay host.

use crate::geometry::{Point, Rect};
use crate::service::ServiceResult;

pub mod font;
#[cfg(target_os = "linux")]
mod layer_shell;
#[cfg(target_os = "linux")]
mod linux;
pub mod raster;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
pub use linux::SystemOverlaySurfaces;
#[cfg(windows)]
pub use windows::SystemOverlaySurfaces;

/// How the overlay reaches the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayBackend {
    /// Override-redirect ARGB windows with an empty input shape.
    X11,
    /// `zwlr_layer_shell_v1` overlay-layer surfaces (KDE, wlroots compositors).
    LayerShell,
    /// Wayland without a layer shell (GNOME): X11 windows through XWayland,
    /// the limited mode of plan section 8 decision 4(a). They may sit under
    /// full-screen Wayland windows and land on the primary monitor only when
    /// XWayland's output names differ from the compositor's.
    XWayland,
    /// Layered click-through windows with `WDA_EXCLUDEFROMCAPTURE`.
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathVerb {
    MoveTo(Point),
    LineTo(Point),
    QuadTo(Point, Point),
    CubicTo(Point, Point, Point),
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineCap {
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DisplayItem {
    Fill { path: Vec<PathVerb>, color: Rgba },
    Stroke { path: Vec<PathVerb>, color: Rgba, width: f64, cap: LineCap },
    Text { origin: Point, text: String, size: f64, weight: u16, color: Rgba },
    Shadow { path: Vec<PathVerb>, color: Rgba, blur: f64, offset: Point },
}

/// What one surface shows, in its display's logical points.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DisplayList {
    pub items: Vec<DisplayItem>,
}

pub trait OverlaySurface: Send {
    fn frame(&self) -> Rect;
    fn submit(&mut self, list: DisplayList) -> ServiceResult<()>;
    fn set_visible(&mut self, visible: bool);
    /// Keep the surface out of screenshots and screen recordings.
    fn exclude_from_capture(&mut self, exclude: bool) -> ServiceResult<()>;
}

pub trait OverlaySurfaces: Send + Sync {
    /// A surface covering the whole display, hidden until `set_visible(true)`.
    fn create(&self, display_id: &str) -> ServiceResult<Box<dyn OverlaySurface>>;
    /// A surface covering only `frame` (global points) on the display, for
    /// small always-on pieces such as the resting eyes, so a redraw touches
    /// only that rectangle. Its display list is in `frame`'s local points.
    fn create_panel(&self, display_id: &str, frame: Rect) -> ServiceResult<Box<dyn OverlaySurface>>;
}
