use std::cell::Cell;
use std::sync::Arc;

use x11rb::connection::{Connection as _, RequestConnection as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    AtomEnum, ClipOrdering, ColormapAlloc, ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux,
    ImageFormat, ImageOrder, PropMode, Rectangle, StackMode, VisualClass, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;

use super::raster::{Patch, SoftwareCanvas};
use super::{DisplayList, OverlaySurface};
use crate::geometry::Rect;
use crate::service::{ServiceError, ServiceResult};
use crate::workspace::x11::{X11, x11_error};

struct Server {
    x11: X11,
    visual: u32,
    colormap: u32,
    msb_first: bool,
    notification_type: u32,
}

/// Override-redirect ARGB windows, one per display or panel, with an empty
/// input shape so every click reaches the window beneath.
pub(crate) struct X11Surfaces {
    server: Arc<Server>,
    any_monitor: bool,
}

impl X11Surfaces {
    /// `any_monitor`: XWayland names its outputs its own way, so a display
    /// ID that matches none falls back to the primary monitor.
    pub(crate) fn connect(any_monitor: bool) -> ServiceResult<Self> {
        let x11 = X11::connect()?;
        let connection = &x11.connection;
        let screen = connection
            .setup()
            .roots
            .iter()
            .find(|screen| screen.root == x11.root)
            .ok_or_else(|| ServiceError::Failed("X11: no root screen".into()))?;
        let visual = screen
            .allowed_depths
            .iter()
            .filter(|depth| depth.depth == 32)
            .flat_map(|depth| depth.visuals.iter())
            .find(|visual| visual.class == VisualClass::TRUE_COLOR)
            .map(|visual| visual.visual_id)
            .ok_or_else(|| ServiceError::NotAvailable("X11: no 32-bit ARGB visual".into()))?;
        if connection.extension_information(shape::X11_EXTENSION_NAME).map_err(x11_error)?.is_none() {
            return Err(ServiceError::NotAvailable("X11: no SHAPE extension for click-through".into()));
        }
        let colormap = connection.generate_id().map_err(x11_error)?;
        connection.create_colormap(ColormapAlloc::NONE, colormap, x11.root, visual).map_err(x11_error)?;
        let msb_first = connection.setup().image_byte_order == ImageOrder::MSB_FIRST;
        let notification_type = connection
            .intern_atom(false, b"_NET_WM_WINDOW_TYPE_NOTIFICATION")
            .map_err(x11_error)?
            .reply()
            .map_err(x11_error)?
            .atom;
        Ok(Self { server: Arc::new(Server { x11, visual, colormap, msb_first, notification_type }), any_monitor })
    }

    /// Whether a compositing manager runs; without one ARGB windows are not blended.
    pub(crate) fn composited(&self) -> bool {
        self.server.x11.has_compositor()
    }

    fn display_frame(&self, display_id: &str) -> ServiceResult<(Rect, Rect, f64)> {
        let layout = self.server.x11.layout();
        let named = layout.monitors().find(|(monitor, _)| monitor.id == display_id);
        named
            .or_else(|| if self.any_monitor { layout.monitors().next() } else { None })
            .map(|(monitor, logical)| (monitor.frame, logical, monitor.scale))
            .ok_or_else(|| ServiceError::NotAvailable(format!("no display {display_id}")))
    }

    pub(crate) fn create(&self, display_id: &str) -> ServiceResult<Box<dyn OverlaySurface>> {
        let (physical, logical, scale) = self.display_frame(display_id)?;
        Ok(Box::new(X11Surface::new(self.server.clone(), physical, logical, scale)?))
    }

    pub(crate) fn create_panel(&self, display_id: &str, frame: Rect) -> ServiceResult<Box<dyn OverlaySurface>> {
        let (physical, logical, scale) = self.display_frame(display_id)?;
        let pixels = Rect::new(
            physical.x + ((frame.x - logical.x) * scale).round(),
            physical.y + ((frame.y - logical.y) * scale).round(),
            (frame.width * scale).ceil(),
            (frame.height * scale).ceil(),
        );
        Ok(Box::new(X11Surface::new(self.server.clone(), pixels, frame, scale)?))
    }
}

struct X11Surface {
    server: Arc<Server>,
    window: u32,
    gc: u32,
    frame: Rect,
    canvas: SoftwareCanvas,
    visible: bool,
    shaped: Cell<bool>,
}

impl X11Surface {
    fn new(server: Arc<Server>, pixels: Rect, frame: Rect, scale: f64) -> ServiceResult<Self> {
        let c = &server.x11.connection;
        let (width, height) = (pixels.width.max(1.0) as u16, pixels.height.max(1.0) as u16);
        let window = c.generate_id().map_err(x11_error)?;
        c.create_window(
            32,
            window,
            server.x11.root,
            pixels.x as i16,
            pixels.y as i16,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            server.visual,
            &CreateWindowAux::new()
                .background_pixel(0)
                .border_pixel(0)
                .colormap(server.colormap)
                .override_redirect(1),
        )
        .map_err(x11_error)?
        .check()
        .map_err(x11_error)?;
        c.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, window, 0, 0, &[])
            .map_err(x11_error)?;
        let shaped = !server.x11.has_compositor();
        if shaped {
            c.shape_rectangles(shape::SO::SET, shape::SK::BOUNDING, ClipOrdering::UNSORTED, window, 0, 0, &[])
                .map_err(x11_error)?;
        }
        c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, b"Perry overlay")
            .map_err(x11_error)?;
        c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_CLASS, AtomEnum::STRING, b"perry-overlay\0Perry\0")
            .map_err(x11_error)?;
        c.change_property32(
            PropMode::REPLACE,
            window,
            server.x11.atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[server.notification_type],
        )
        .map_err(x11_error)?;
        let gc = c.generate_id().map_err(x11_error)?;
        c.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0)).map_err(x11_error)?;
        c.flush().map_err(x11_error)?;
        Ok(Self {
            server,
            window,
            gc,
            frame,
            canvas: SoftwareCanvas::new(u32::from(width), u32::from(height), scale),
            visible: false,
            shaped: Cell::new(shaped),
        })
    }

    fn put(&self, patch: Patch) -> ServiceResult<()> {
        let c = &self.server.x11.connection;
        if !self.server.x11.has_compositor() {
            let painted = painted_runs(&patch);
            c.shape_rectangles(
                shape::SO::SET,
                shape::SK::BOUNDING,
                ClipOrdering::YX_SORTED,
                self.window,
                0,
                0,
                &painted,
            )
            .map_err(x11_error)?;
            self.shaped.set(true);
        } else if self.shaped.replace(false) {
            c.shape_mask(shape::SO::SET, shape::SK::BOUNDING, self.window, 0, 0, x11rb::NONE).map_err(x11_error)?;
        }
        let mut data = patch.bgra;
        if self.server.msb_first {
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.reverse();
            }
        }
        let row = patch.at.width as usize * 4;
        let rows_per_request = ((c.maximum_request_bytes().saturating_sub(64)) / row).max(1);
        for (band, chunk) in data.chunks(row * rows_per_request).enumerate() {
            let y = patch.at.y + (band * rows_per_request) as i32;
            c.put_image(
                ImageFormat::Z_PIXMAP,
                self.window,
                self.gc,
                patch.at.width as u16,
                (chunk.len() / row) as u16,
                patch.at.x as i16,
                y as i16,
                0,
                32,
                chunk,
            )
            .map_err(x11_error)?;
        }
        c.configure_window(self.window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE)).map_err(x11_error)?;
        c.flush().map_err(x11_error)?;
        while let Ok(Some(_)) = c.poll_for_event() {}
        Ok(())
    }
}

/// Without a compositing manager an ARGB window's transparent pixels draw black,
/// so the window is cut down to the pixels it paints; faint shadow edges fall outside.
fn painted_runs(patch: &Patch) -> Vec<Rectangle> {
    const SHOWN_ALPHA: u8 = 96;
    let width = patch.at.width as usize;
    let mut runs = Vec::new();
    for (row, pixels) in patch.bgra.chunks(width * 4).enumerate() {
        let mut start = None;
        for column in 0..=width {
            let shown = column < width && pixels[column * 4 + 3] >= SHOWN_ALPHA;
            match (shown, start) {
                (true, None) => start = Some(column),
                (false, Some(from)) => {
                    runs.push(Rectangle {
                        x: (patch.at.x + from as i32) as i16,
                        y: (patch.at.y + row as i32) as i16,
                        width: (column - from) as u16,
                        height: 1,
                    });
                    start = None;
                }
                _ => {}
            }
        }
    }
    runs
}

impl OverlaySurface for X11Surface {
    fn frame(&self) -> Rect {
        self.frame
    }

    fn submit(&mut self, list: DisplayList) -> ServiceResult<()> {
        let patch = self.canvas.render(&list);
        match patch {
            Some(patch) if self.visible => self.put(patch),
            _ => Ok(()),
        }
    }

    fn set_visible(&mut self, visible: bool) {
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        let c = &self.server.x11.connection;
        if visible {
            let _ = c.map_window(self.window);
            let repaint = self.canvas.repaint();
            match repaint {
                Some(patch) => {
                    let _ = self.put(patch);
                }
                None => {
                    let _ = c.flush();
                }
            }
        } else {
            let _ = c.unmap_window(self.window);
            let _ = c.flush();
        }
    }

    fn exclude_from_capture(&mut self, exclude: bool) -> ServiceResult<()> {
        if exclude {
            Err(ServiceError::NotAvailable("X11 cannot keep a window out of screen captures".into()))
        } else {
            Ok(())
        }
    }
}

impl Drop for X11Surface {
    fn drop(&mut self) {
        let c = &self.server.x11.connection;
        let _ = c.free_gc(self.gc);
        let _ = c.destroy_window(self.window);
        let _ = c.flush();
    }
}
