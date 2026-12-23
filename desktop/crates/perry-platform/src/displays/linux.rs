use std::sync::{Arc, Weak};

use smithay_client_toolkit::output::{OutputHandler, OutputInfo, OutputState};
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::wl_output;
use smithay_client_toolkit::reexports::client::{Connection as WaylandConnection, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::randr::{ConnectionExt as _, NotifyMask};
use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask};

use super::layout::DesktopLayout;
use super::{Display, DisplayEvent, Displays};
use crate::geometry::{Point, Rect};
use crate::service::{Events, ServiceError, ServiceResult};
use crate::session_monitor::Subscribers;
use crate::workspace::linux::current_session;
use crate::workspace::rules::LinuxSession;
use crate::workspace::x11::X11;

/// A Wayland output in the compositor's logical space, which is already
/// Perry's logical space; the scale is the current mode's width over the
/// logical width, so fractional scales come through. The mode is before the
/// output's rotation and the logical size after it, so a quarter turn
/// compares the mode's height.
fn wayland_display(info: &OutputInfo) -> Option<Display> {
    let (x, y) = info.logical_position?;
    let (width, height) = info.logical_size?;
    if width <= 0 || height <= 0 {
        return None;
    }
    let quarter_turn = matches!(
        info.transform,
        wl_output::Transform::_90
            | wl_output::Transform::_270
            | wl_output::Transform::Flipped90
            | wl_output::Transform::Flipped270
    );
    let mode_width = info
        .modes
        .iter()
        .find(|mode| mode.current)
        .map(|mode| if quarter_turn { mode.dimensions.1 } else { mode.dimensions.0 });
    let scale = match mode_width {
        Some(pixels) if pixels > 0 => f64::from(pixels) / f64::from(width),
        _ => f64::from(info.scale_factor.max(1)),
    };
    let frame = Rect::new(f64::from(x), f64::from(y), f64::from(width), f64::from(height));
    Some(Display {
        id: info.name.clone().unwrap_or_else(|| info.id.to_string()),
        frame,
        visible_frame: frame,
        scale,
        has_notch: false,
    })
}

struct Outputs {
    registry: RegistryState,
    outputs: OutputState,
    subscribers: Option<Weak<Subscribers<DisplayEvent>>>,
}

impl Outputs {
    fn changed(&self) {
        if let Some(subscribers) = self.subscribers.as_ref().and_then(Weak::upgrade) {
            subscribers.send(DisplayEvent::Changed);
        }
    }

    fn displays(&self) -> Vec<Display> {
        let mut displays: Vec<Display> = self
            .outputs
            .outputs()
            .filter_map(|output| self.outputs.info(&output))
            .filter_map(|info| wayland_display(&info))
            .collect();
        displays.sort_by(|a, b| {
            (a.frame.x, a.frame.y).partial_cmp(&(b.frame.x, b.frame.y)).unwrap_or(std::cmp::Ordering::Equal)
        });
        if let Some(origin) = displays.iter().position(|display| display.frame.x == 0.0 && display.frame.y == 0.0) {
            let primary = displays.remove(origin);
            displays.insert(0, primary);
        }
        displays
    }
}

impl OutputHandler for Outputs {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &WaylandConnection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.changed();
    }

    fn update_output(&mut self, _: &WaylandConnection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.changed();
    }

    fn output_destroyed(&mut self, _: &WaylandConnection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.changed();
    }
}

impl ProvidesRegistryState for Outputs {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers! {
        OutputState
    }
}

delegate_registry!(Outputs);
delegate_dispatch2!(Outputs);

fn wayland_failed(error: impl std::fmt::Display) -> ServiceError {
    ServiceError::NotAvailable(format!("Wayland: {error}"))
}

fn wayland_outputs(
    subscribers: Option<Weak<Subscribers<DisplayEvent>>>,
) -> ServiceResult<(Outputs, smithay_client_toolkit::reexports::client::EventQueue<Outputs>)> {
    let connection = WaylandConnection::connect_to_env().map_err(wayland_failed)?;
    let (globals, mut queue) = registry_queue_init::<Outputs>(&connection).map_err(wayland_failed)?;
    let handle = queue.handle();
    let mut outputs = Outputs {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &handle),
        subscribers: None,
    };
    queue.roundtrip(&mut outputs).map_err(wayland_failed)?;
    queue.roundtrip(&mut outputs).map_err(wayland_failed)?;
    outputs.subscribers = subscribers;
    Ok((outputs, queue))
}

fn watch_wayland(subscribers: Weak<Subscribers<DisplayEvent>>) {
    let Ok((mut outputs, mut queue)) = wayland_outputs(Some(subscribers.clone())) else { return };
    while subscribers.strong_count() > 0 && queue.blocking_dispatch(&mut outputs).is_ok() {}
}

fn x11_change_watch() -> ServiceResult<X11> {
    let x11 = X11::connect()?;
    let selected = x11
        .connection
        .randr_select_input(x11.root, NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE | NotifyMask::OUTPUT_CHANGE)
        .is_ok()
        && x11
            .connection
            .change_window_attributes(
                x11.root,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )
            .is_ok()
        && x11.connection.flush().is_ok();
    if !selected {
        return Err(ServiceError::Failed("cannot watch the X11 root window for display changes".into()));
    }
    Ok(x11)
}

fn watch_x11(x11: X11, subscribers: Weak<Subscribers<DisplayEvent>>) {
    while let Ok(event) = x11.connection.wait_for_event() {
        let Some(subscribers) = subscribers.upgrade() else { return };
        let changed = match event {
            Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => true,
            Event::PropertyNotify(change) => {
                change.atom == x11.atoms._NET_WORKAREA || change.atom == x11.atoms.RESOURCE_MANAGER
            }
            _ => false,
        };
        if changed {
            subscribers.send(DisplayEvent::Changed);
        }
    }
}

enum Backend {
    X11(Box<X11>),
    Wayland,
}

/// X11: RandR monitors with the work area from `_NET_WORKAREA` and one scale
/// from `Xft.dpi`, laid out by [`DesktopLayout`]. Wayland: `wl_output` with
/// `xdg_output` logical geometry, where the work area is not published, so the
/// visible frame is the whole output.
pub struct SystemDisplays {
    backend: Backend,
    subscribers: Arc<Subscribers<DisplayEvent>>,
}

impl SystemDisplays {
    pub fn start() -> ServiceResult<Self> {
        let session =
            current_session().ok_or_else(|| ServiceError::NotAvailable("no X11 or Wayland display".into()))?;
        let subscribers = Arc::new(Subscribers::default());
        let watched = Arc::downgrade(&subscribers);
        let (backend, watch) = match session {
            LinuxSession::X11 => (Backend::X11(Box::new(X11::connect()?)), Some(x11_change_watch()?)),
            LinuxSession::Wayland => {
                wayland_outputs(None)?;
                (Backend::Wayland, None)
            }
        };
        let spawned = std::thread::Builder::new().name("perry-displays".into()).spawn(move || match watch {
            Some(x11) => watch_x11(x11, watched),
            None => watch_wayland(watched),
        });
        spawned.map_err(|error| ServiceError::Failed(error.to_string()))?;
        Ok(Self { backend, subscribers })
    }

    /// The X11 layout from physical pixels to points; `None` on Wayland, where the compositor gives points.
    pub fn layout(&self) -> Option<DesktopLayout> {
        match &self.backend {
            Backend::X11(x11) => Some(x11.layout()),
            Backend::Wayland => None,
        }
    }
}

impl Displays for SystemDisplays {
    fn list(&self) -> Vec<Display> {
        match &self.backend {
            Backend::X11(x11) => x11.layout().displays(),
            Backend::Wayland => wayland_outputs(None).map(|(outputs, _)| outputs.displays()).unwrap_or_default(),
        }
    }

    fn screen_at(&self, point: Point) -> Option<Display> {
        self.list().into_iter().find(|display| display.frame.contains(point))
    }

    fn events(&self) -> Events<DisplayEvent> {
        self.subscribers.subscribe()
    }
}
