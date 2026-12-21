use super::layer_shell::LayerShellSurfaces;
use super::x11::X11Surfaces;
use super::{OverlayBackend, OverlaySurface, OverlaySurfaces};
use crate::geometry::Rect;
use crate::service::{ServiceError, ServiceResult};
use crate::workspace::linux::current_session;
use crate::workspace::rules::LinuxSession;

enum Backend {
    X11(X11Surfaces, OverlayBackend),
    LayerShell(LayerShellSurfaces),
}

/// X11: override-redirect ARGB windows. Wayland with a layer shell (KDE,
/// wlroots): overlay-layer surfaces. Wayland without one (GNOME): the limited
/// mode of plan decision 4(a), X11 windows through XWayland.
pub struct SystemOverlaySurfaces {
    backend: Backend,
}

impl SystemOverlaySurfaces {
    pub fn start() -> ServiceResult<Self> {
        let backend = match current_session() {
            Some(LinuxSession::X11) => Backend::X11(X11Surfaces::connect(false)?, OverlayBackend::X11),
            Some(LinuxSession::Wayland) => match LayerShellSurfaces::connect()? {
                Some(surfaces) => Backend::LayerShell(surfaces),
                None if std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) => {
                    Backend::X11(X11Surfaces::connect(true)?, OverlayBackend::XWayland)
                }
                None => {
                    return Err(ServiceError::NotAvailable(
                        "Perry can’t draw over your screen on this Wayland desktop: it has no layer shell and XWayland \
                         isn’t running. Turn on XWayland or sign in to an X11 (Xorg) session."
                            .into(),
                    ));
                }
            },
            None => {
                return Err(ServiceError::NotAvailable(
                    "Perry found no graphical desktop to draw on. Start Perry from inside your desktop session.".into(),
                ));
            }
        };
        Ok(Self { backend })
    }

    pub fn backend(&self) -> OverlayBackend {
        match &self.backend {
            Backend::X11(_, kind) => *kind,
            Backend::LayerShell(_) => OverlayBackend::LayerShell,
        }
    }

    /// False on X11 without a compositing manager, where transparent pixels draw black.
    pub fn composited(&self) -> bool {
        match &self.backend {
            Backend::X11(surfaces, _) => surfaces.composited(),
            Backend::LayerShell(_) => true,
        }
    }
}

impl OverlaySurfaces for SystemOverlaySurfaces {
    fn create(&self, display_id: &str) -> ServiceResult<Box<dyn OverlaySurface>> {
        match &self.backend {
            Backend::X11(surfaces, _) => surfaces.create(display_id),
            Backend::LayerShell(surfaces) => surfaces.create(display_id),
        }
    }

    fn create_panel(&self, display_id: &str, frame: Rect) -> ServiceResult<Box<dyn OverlaySurface>> {
        match &self.backend {
            Backend::X11(surfaces, _) => surfaces.create_panel(display_id, frame),
            Backend::LayerShell(surfaces) => surfaces.create_panel(display_id, frame),
        }
    }
}
