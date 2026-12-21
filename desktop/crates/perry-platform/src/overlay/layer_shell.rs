use std::sync::{Arc, Mutex};

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, Region};
use smithay_client_toolkit::output::{OutputHandler, OutputInfo, OutputState};
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{wl_output, wl_shm, wl_surface};
use smithay_client_toolkit::reexports::client::{Connection, EventQueue, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};

use super::raster::{Patch, SoftwareCanvas};
use super::{DisplayList, OverlaySurface};
use crate::geometry::Rect;
use crate::service::{ServiceError, ServiceResult};

fn failed(error: impl std::fmt::Display) -> ServiceError {
    ServiceError::Failed(format!("Wayland: {error}"))
}

struct State {
    registry: RegistryState,
    outputs: OutputState,
    shm: Shm,
    configured: Vec<(wl_surface::WlSurface, (u32, u32))>,
    closed: Vec<wl_surface::WlSurface>,
}

impl CompositorHandler for State {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.closed.push(layer.wl_surface().clone());
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        self.configured.push((layer.wl_surface().clone(), configure.new_size));
    }
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers! {
        OutputState
    }
}

delegate_registry!(State);
delegate_dispatch2!(State);

struct Client {
    state: State,
    queue: EventQueue<State>,
    compositor: CompositorState,
    layers: LayerShell,
}

impl Client {
    fn pump(&mut self) -> ServiceResult<()> {
        self.queue.flush().map_err(failed)?;
        if let Some(guard) = self.queue.prepare_read() {
            let _ = guard.read();
        }
        self.queue.dispatch_pending(&mut self.state).map_err(failed)?;
        Ok(())
    }
}

/// `zwlr_layer_shell_v1` surfaces on the overlay layer (KDE, wlroots
/// compositors), with an empty input region.
pub(crate) struct LayerShellSurfaces {
    client: Arc<Mutex<Client>>,
}

fn output_frame(info: &OutputInfo) -> Option<(Rect, f64)> {
    let (x, y) = info.logical_position?;
    let (width, height) = info.logical_size?;
    let mode_width = info.modes.iter().find(|mode| mode.current).map(|mode| mode.dimensions.0);
    let scale = match mode_width {
        Some(pixels) if pixels > 0 && width > 0 => f64::from(pixels) / f64::from(width),
        _ => f64::from(info.scale_factor.max(1)),
    };
    Some((Rect::new(f64::from(x), f64::from(y), f64::from(width), f64::from(height)), scale))
}

impl LayerShellSurfaces {
    /// `None` when the compositor has no layer shell (GNOME).
    pub(crate) fn connect() -> ServiceResult<Option<Self>> {
        let connection = Connection::connect_to_env().map_err(failed)?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection).map_err(failed)?;
        let handle = queue.handle();
        let Ok(layers) = LayerShell::bind(&globals, &handle) else { return Ok(None) };
        let compositor = CompositorState::bind(&globals, &handle).map_err(failed)?;
        let mut state = State {
            registry: RegistryState::new(&globals),
            outputs: OutputState::new(&globals, &handle),
            shm: Shm::bind(&globals, &handle).map_err(failed)?,
            configured: Vec::new(),
            closed: Vec::new(),
        };
        queue.roundtrip(&mut state).map_err(failed)?;
        queue.roundtrip(&mut state).map_err(failed)?;
        Ok(Some(Self { client: Arc::new(Mutex::new(Client { state, queue, compositor, layers })) }))
    }

    pub(crate) fn create(&self, display_id: &str) -> ServiceResult<Box<dyn OverlaySurface>> {
        self.surface(display_id, None)
    }

    pub(crate) fn create_panel(&self, display_id: &str, frame: Rect) -> ServiceResult<Box<dyn OverlaySurface>> {
        self.surface(display_id, Some(frame))
    }

    fn surface(&self, display_id: &str, panel: Option<Rect>) -> ServiceResult<Box<dyn OverlaySurface>> {
        let mut guard = self.client.lock().unwrap_or_else(|e| e.into_inner());
        let client = &mut *guard;
        let (output, display, scale) = client
            .state
            .outputs
            .outputs()
            .find_map(|output| {
                let info = client.state.outputs.info(&output)?;
                let named = info.name.clone().unwrap_or_else(|| info.id.to_string());
                let (frame, scale) = output_frame(&info)?;
                (named == display_id).then_some((output, frame, scale))
            })
            .ok_or_else(|| ServiceError::NotAvailable(format!("no display {display_id}")))?;
        let handle = client.queue.handle();
        let surface = client.compositor.create_surface(&handle);
        let layer =
            client.layers.create_layer_surface(&handle, surface, Layer::Overlay, Some("perry-overlay"), Some(&output));
        let frame = panel.unwrap_or(display);
        match panel {
            Some(panel) => {
                layer.set_anchor(Anchor::TOP | Anchor::LEFT);
                layer.set_size(panel.width.ceil() as u32, panel.height.ceil() as u32);
                layer.set_margin((panel.y - display.y) as i32, 0, 0, (panel.x - display.x) as i32);
            }
            None => layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT),
        }
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let empty = Region::new(&client.compositor).map_err(failed)?;
        layer.wl_surface().set_input_region(Some(empty.wl_region()));
        let buffer_scale = scale.ceil().max(1.0) as i32;
        layer.wl_surface().set_buffer_scale(buffer_scale);
        let (width, height) = (
            (frame.width.ceil() as i32 * buffer_scale) as u32,
            (frame.height.ceil() as i32 * buffer_scale) as u32,
        );
        let pool = SlotPool::new((width * height * 4) as usize, &client.state.shm).map_err(failed)?;
        drop(guard);
        Ok(Box::new(LayerSurfaceHost {
            client: self.client.clone(),
            layer,
            pool,
            frame,
            pixels: vec![0; (width * height * 4) as usize],
            canvas: SoftwareCanvas::new(width, height, f64::from(buffer_scale)),
            mapped: false,
            visible: false,
        }))
    }
}

struct LayerSurfaceHost {
    client: Arc<Mutex<Client>>,
    layer: LayerSurface,
    pool: SlotPool,
    frame: Rect,
    pixels: Vec<u8>,
    canvas: SoftwareCanvas,
    mapped: bool,
    visible: bool,
}

impl LayerSurfaceHost {
    fn store(&mut self, patch: &Patch) {
        let row = patch.at.width as usize * 4;
        let width = self.canvas.width as usize;
        for (i, source) in patch.bgra.chunks_exact(row).enumerate() {
            let start = ((patch.at.y as usize + i) * width + patch.at.x as usize) * 4;
            self.pixels[start..start + row].copy_from_slice(source);
        }
    }

    fn map(&mut self, client: &mut Client) -> ServiceResult<()> {
        if self.mapped {
            return Ok(());
        }
        self.layer.commit();
        let surface = self.layer.wl_surface().clone();
        client.state.configured.retain(|(s, _)| *s != surface);
        while !client.state.configured.iter().any(|(s, _)| *s == surface) {
            if client.state.closed.contains(&surface) {
                return Err(ServiceError::Failed("Wayland: the compositor closed the overlay surface".into()));
            }
            client.queue.roundtrip(&mut client.state).map_err(failed)?;
        }
        self.mapped = true;
        Ok(())
    }

    fn present(&mut self, patch: Option<Patch>) -> ServiceResult<()> {
        let client = self.client.clone();
        let mut guard = client.lock().unwrap_or_else(|e| e.into_inner());
        self.map(&mut guard)?;
        if let Some(patch) = &patch {
            self.store(patch);
        }
        let (w, h) = (self.canvas.width as i32, self.canvas.height as i32);
        let (buffer, canvas) =
            self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888).map_err(failed)?;
        canvas[..self.pixels.len()].copy_from_slice(&self.pixels);
        let surface = self.layer.wl_surface();
        match &patch {
            Some(p) => surface.damage_buffer(p.at.x, p.at.y, p.at.width as i32, p.at.height as i32),
            None => surface.damage_buffer(0, 0, w, h),
        }
        buffer.attach_to(surface).map_err(failed)?;
        self.layer.commit();
        guard.pump()
    }
}

impl OverlaySurface for LayerSurfaceHost {
    fn frame(&self) -> Rect {
        self.frame
    }

    fn submit(&mut self, list: DisplayList) -> ServiceResult<()> {
        match self.canvas.render(&list) {
            Some(patch) if self.visible => self.present(Some(patch)),
            Some(patch) => {
                self.store(&patch);
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn set_visible(&mut self, visible: bool) {
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        if visible {
            let _ = self.present(None);
        } else {
            let client = self.client.clone();
            let mut guard = client.lock().unwrap_or_else(|e| e.into_inner());
            self.layer.wl_surface().attach(None, 0, 0);
            self.layer.commit();
            self.mapped = false;
            let _ = guard.pump();
        }
    }

    fn exclude_from_capture(&mut self, exclude: bool) -> ServiceResult<()> {
        if exclude {
            Err(ServiceError::NotAvailable("Wayland cannot keep a surface out of screen captures".into()))
        } else {
            Ok(())
        }
    }
}
