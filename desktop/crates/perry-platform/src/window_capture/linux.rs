use std::time::Duration;

use futures::channel::oneshot;
use futures::future::BoxFuture;
use x11rb::connection::Connection as _;
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, MapState};

use super::{CapturedImage, WindowCapture, bgra_to_rgba, portal, refuse_own};
use crate::accessibility::atspi::Atspi;
use crate::service::{ServiceError, ServiceResult};
use crate::workspace::linux::{atspi_identity, current_session};
use crate::workspace::rules::{LinuxSession, atspi_window_id};
use crate::workspace::x11::{X11, x11_error};
use crate::workspace::{ProtectedCheck, guard};

const REDRAW_WAIT: Duration = Duration::from_millis(200);

/// What a person reads when Wayland gives Perry no way to picture a window.
pub const WAYLAND_NATIVE_WINDOW: &str = "Perry can’t take a picture of this window. On Wayland it can only \
    picture apps that run through XWayland; to include every app, sign in to an X11 (Xorg) session.";

const SHARED_TITLE: &str = "Two windows of this app have the same title, so Perry can’t tell which one to picture.";
const NO_DESKTOP: &str = "Perry found no graphical desktop, so it can’t take pictures of windows.";

fn no_window(window_id: u64) -> ServiceError {
    ServiceError::Failed(format!("no window {window_id}"))
}

fn capture_x11(window_id: u64, protected: &ProtectedCheck) -> ServiceResult<CapturedImage> {
    let x11 = X11::connect()?;
    let window = u32::try_from(window_id).map_err(|_| no_window(window_id))?;
    if !x11.stacking().contains(&window) {
        return Err(no_window(window_id));
    }
    capture_window(&x11, window, protected)
}

/// The one X window, out of `windows` as (window, process, title), that belongs to
/// `process_id` and is titled `title`. Anything less certain is refused, so Perry
/// never pictures a window other than the one asked for.
fn xwayland_window(
    windows: impl IntoIterator<Item = (u32, u32, String)>,
    process_id: u32,
    title: &str,
) -> ServiceResult<u32> {
    let mut matches = windows
        .into_iter()
        .filter(|(_, process, name)| process_id != 0 && *process == process_id && name == title)
        .map(|(window, _, _)| window);
    match (matches.next(), matches.next()) {
        (Some(window), None) => Ok(window),
        (None, _) => Err(ServiceError::NotAvailable(WAYLAND_NATIVE_WINDOW.into())),
        _ => Err(ServiceError::Failed(SHARED_TITLE.into())),
    }
}

/// A Wayland window is named by its AT-SPI frame. It is refused or accepted by
/// that identity first, then found among XWayland's windows and checked again
/// by its X identity.
fn capture_xwayland(window_id: u64, protected: &ProtectedCheck) -> ServiceResult<CapturedImage> {
    let atspi = Atspi::connect()?;
    let (application, frame) = atspi
        .applications()
        .into_iter()
        .find_map(|application| {
            let frame = atspi
                .frames(&application)
                .into_iter()
                .find(|frame| atspi_window_id(&frame.bus, frame.path.as_str()) == window_id)?;
            Some((application, frame))
        })
        .ok_or_else(|| no_window(window_id))?;
    let title = atspi.name(&frame);
    let (identity, _) = atspi_identity(&atspi, &application, &title);
    refuse_own(identity.process_id)?;
    guard(&identity, protected)?;
    let x11 = X11::connect().map_err(|_| ServiceError::NotAvailable(WAYLAND_NATIVE_WINDOW.into()))?;
    let windows = x11.stacking().into_iter().map(|window| (window, x11.process_id(window), x11.title(window)));
    let window = xwayland_window(windows, identity.process_id, &title)?;
    capture_window(&x11, window, protected)
}

fn capture_window(x11: &X11, window: u32, protected: &ProtectedCheck) -> ServiceResult<CapturedImage> {
    let (identity, _) = x11.identity(window);
    refuse_own(identity.process_id)?;
    guard(&identity, protected)?;
    let top = x11.top_level(window);
    let attributes = x11.connection.get_window_attributes(top).map_err(x11_error)?.reply().map_err(x11_error)?;
    if attributes.map_state != MapState::VIEWABLE {
        return Err(ServiceError::Failed("the window is not shown".into()));
    }
    x11.connection.composite_query_version(0, 4).map_err(x11_error)?.reply().map_err(x11_error)?;
    let redirected_here = !x11.has_compositor();
    if redirected_here {
        x11.connection.composite_redirect_window(top, Redirect::AUTOMATIC).map_err(x11_error)?;
        x11.connection.flush().map_err(x11_error)?;
        std::thread::sleep(REDRAW_WAIT);
    }
    let image = (|| {
        let pixmap = x11.connection.generate_id().map_err(x11_error)?;
        x11.connection.composite_name_window_pixmap(top, pixmap).map_err(x11_error)?;
        let geometry = x11.connection.get_geometry(pixmap).map_err(x11_error)?.reply().map_err(x11_error);
        let reply = geometry.and_then(|geometry| {
            x11.connection
                .get_image(ImageFormat::Z_PIXMAP, pixmap, 0, 0, geometry.width, geometry.height, u32::MAX)
                .map_err(x11_error)?
                .reply()
                .map_err(x11_error)
                .map(|reply| (geometry.width, geometry.height, reply))
        });
        let _ = x11.connection.free_pixmap(pixmap);
        let (width, height, reply) = reply?;
        bgra_to_rgba(&reply.data, usize::from(width) * 4, u32::from(width), u32::from(height), reply.depth != 32)
            .ok_or_else(|| ServiceError::Failed("the window image had an unexpected format".into()))
    })();
    if redirected_here {
        let _ = x11.connection.composite_unredirect_window(top, Redirect::AUTOMATIC);
    }
    let _ = x11.connection.flush();
    image
}

/// X11: the window's own pixels through XComposite, covered or not; with no
/// compositing manager running, the window is redirected for the capture and
/// put back after. Wayland: the same, for windows of apps that run through
/// XWayland. A native Wayland window is `NotAvailable`: the portals hand out
/// whole monitors, and Wayland tells no app where a window sits on them, so
/// nothing could keep other windows, protected ones included, out of the picture.
pub struct SystemWindowCapture {
    protected: ProtectedCheck,
    session: Option<LinuxSession>,
    x_display: bool,
}

impl SystemWindowCapture {
    pub fn new(protected: ProtectedCheck) -> Self {
        let x_display = std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty());
        Self { protected, session: current_session(), x_display }
    }

    /// Asks the ScreenCast portal for one monitor, showing its dialog unless
    /// `restore_token` from an earlier grant is still valid. Keep the returned
    /// token for next time. [`WindowCapture::capture`] does not use the grant.
    pub fn request_screencast(&self, restore_token: Option<&str>) -> ServiceResult<portal::Grant> {
        portal::start(restore_token)
    }
}

impl WindowCapture for SystemWindowCapture {
    /// On Wayland, true when XWayland offers a display; each capture still
    /// answers for its own window.
    fn can_capture(&self) -> bool {
        match self.session {
            Some(LinuxSession::X11) => true,
            Some(LinuxSession::Wayland) => self.x_display,
            None => false,
        }
    }

    fn capture(&self, window_id: u64) -> BoxFuture<'_, ServiceResult<CapturedImage>> {
        let take = match self.session {
            Some(LinuxSession::X11) => capture_x11,
            Some(LinuxSession::Wayland) if self.x_display => capture_xwayland,
            Some(LinuxSession::Wayland) => {
                return Box::pin(async { Err(ServiceError::NotAvailable(WAYLAND_NATIVE_WINDOW.into())) });
            }
            None => return Box::pin(async { Err(ServiceError::NotAvailable(NO_DESKTOP.into())) }),
        };
        let (reply, answer) = oneshot::channel();
        let protected = self.protected.clone();
        let spawned = std::thread::Builder::new().name("perry-window-capture".into()).spawn(move || {
            let _ = reply.send(take(window_id, &protected));
        });
        Box::pin(async move {
            spawned.map_err(|error| ServiceError::Failed(error.to_string()))?;
            answer.await.map_err(|_| ServiceError::Failed("the capture thread ended".into()))?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows() -> Vec<(u32, u32, String)> {
        [(1, 40, "Notes"), (2, 40, "Draft"), (3, 41, "Notes"), (4, 42, "Twin"), (5, 42, "Twin"), (6, 0, "Anon")]
            .into_iter()
            .map(|(window, process, title)| (window, process, title.to_owned()))
            .collect()
    }

    #[test]
    fn a_wayland_window_is_the_one_x_window_with_its_process_and_title() {
        assert_eq!(xwayland_window(windows(), 40, "Notes"), Ok(1));
        assert_eq!(xwayland_window(windows(), 41, "Notes"), Ok(3));
    }

    #[test]
    fn a_window_xwayland_does_not_have_is_a_native_one() {
        let native = Err(ServiceError::NotAvailable(WAYLAND_NATIVE_WINDOW.into()));
        for (process, title) in [(40, "Notes — edited"), (43, "Notes"), (0, "Anon")] {
            assert_eq!(xwayland_window(windows(), process, title), native, "{process} {title}");
        }
        assert_eq!(xwayland_window(Vec::new(), 40, "Notes"), native);
    }

    #[test]
    fn two_windows_with_one_title_are_not_guessed_between() {
        assert_eq!(xwayland_window(windows(), 42, "Twin"), Err(ServiceError::Failed(SHARED_TITLE.into())));
    }
}
