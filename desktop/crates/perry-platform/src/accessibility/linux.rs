use std::path::PathBuf;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask};

use super::atspi::{Atspi, Node};
use super::roles::{AtspiStates, atspi_is_editable, atspi_is_secure, atspi_state, document_path};
use super::{Accessibility, AppChange, FocusedElement, MenuItem, NearbyElement, app_changes, neighbourhood};
use crate::geometry::Point;
use crate::service::{Events, ServiceError, ServiceResult};
use crate::session_monitor::Subscribers;
use crate::workspace::linux::{atspi_identity, current_session};
use crate::workspace::rules::LinuxSession;
use crate::workspace::x11::X11;
use crate::workspace::{AppRef, ProtectedCheck, SystemWorkspace, WindowIdentity, Workspace, guard};

const MENU_ITEM_ROLES: [&str; 4] = ["menu item", "check menu item", "radio menu item", "menu"];

/// The focused element, after the protected-app check.
pub(crate) struct Focus {
    pub(crate) node: Node,
    pub(crate) app: AppRef,
    pub(crate) role: String,
    pub(crate) states: AtspiStates,
    pub(crate) interfaces: Vec<String>,
}

impl Focus {
    pub(crate) fn is_secure(&self) -> bool {
        atspi_is_secure(&self.role)
    }

    pub(crate) fn is_editable(&self) -> bool {
        atspi_is_editable(self.states, &self.interfaces)
    }
}

/// AT-SPI over the accessibility bus, on X11 and Wayland alike. On X11 a
/// window's identity adds its `WM_CLASS`, GTK application ID and desktop file
/// to the AT-SPI application name, so protected apps match however they are
/// known. Reads of a protected app are refused with [`ServiceError::Denied`],
/// and password fields are never read.
pub struct SystemAccessibility {
    atspi: Atspi,
    x11: Option<X11>,
    protected: ProtectedCheck,
    subscribers: Arc<Subscribers<AppChange>>,
    watcher: OnceLock<()>,
}

impl SystemAccessibility {
    pub fn connect(protected: ProtectedCheck) -> ServiceResult<Self> {
        let x11 = match current_session() {
            Some(LinuxSession::X11) => Some(X11::connect()?),
            _ => None,
        };
        Ok(Self {
            atspi: Atspi::connect()?,
            x11,
            protected,
            subscribers: Arc::new(Subscribers::default()),
            watcher: OnceLock::new(),
        })
    }

    pub(crate) fn atspi(&self) -> &Atspi {
        &self.atspi
    }

    pub(crate) fn x11(&self) -> Option<&X11> {
        self.x11.as_ref()
    }

    /// Every name the app behind `application` is known by, with the window title.
    fn identity(&self, application: &Node, title: &str) -> (WindowIdentity, AppRef) {
        let (atspi_identity, app) = atspi_identity(&self.atspi, application, title);
        let Some(x11) = &self.x11 else { return (atspi_identity, app) };
        let window = x11
            .stacking()
            .into_iter()
            .rev()
            .find(|window| app.process_id != 0 && x11.process_id(*window) == app.process_id);
        let Some(window) = window else { return (atspi_identity, app) };
        let (x11_identity, x11_app) = x11.identity(window);
        let ids = x11_identity.app_ids.iter().chain(&atspi_identity.app_ids).map(String::as_str);
        (WindowIdentity::with_ids(ids, title, app.process_id), x11_app)
    }

    /// The active window and its app, refused when the app is protected.
    pub(crate) fn readable_front(&self) -> ServiceResult<Option<(Node, Node, AppRef)>> {
        let Some((application, frame)) = self.atspi.active_frame() else { return Ok(None) };
        let (identity, app) = self.identity(&application, &self.atspi.name(&frame));
        guard(&identity, &self.protected)?;
        Ok(Some((application, frame, app)))
    }

    pub(crate) fn focus(&self) -> ServiceResult<Option<Focus>> {
        let Some((_, frame, app)) = self.readable_front()? else { return Ok(None) };
        let Some(node) = self.atspi.focused_in(&frame) else { return Ok(None) };
        Ok(Some(Focus {
            role: self.atspi.role_name(&node),
            states: self.atspi.states(&node),
            interfaces: self.atspi.interfaces(&node),
            node,
            app,
        }))
    }

    fn menu_items(&self, menu: &Node) -> Vec<MenuItem> {
        self.atspi
            .children(menu)
            .into_iter()
            .filter(|child| MENU_ITEM_ROLES.contains(&self.atspi.role_name(child).as_str()))
            .map(|child| self.atspi.name(&child))
            .filter(|title| !title.is_empty())
            .map(|title| MenuItem { title, children: Vec::new() })
            .collect()
    }
}

fn watch_x11(subscribers: Weak<Subscribers<AppChange>>) {
    let Ok(x11) = X11::connect() else { return };
    let Ok(workspace) = SystemWorkspace::connect() else { return };
    let mask = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
    if x11.connection.change_window_attributes(x11.root, &mask).is_err() || x11.connection.flush().is_err() {
        return;
    }
    let mut known = workspace.running_apps();
    let mut front = workspace.frontmost().map(|app| app.process_id);
    while let Ok(event) = x11.connection.wait_for_event() {
        let Some(subscribers) = subscribers.upgrade() else { return };
        let Event::PropertyNotify(change) = event else { continue };
        if change.atom == x11.atoms._NET_ACTIVE_WINDOW {
            if let Some(app) = workspace.frontmost()
                && front != Some(app.process_id)
            {
                front = Some(app.process_id);
                subscribers.send(AppChange::Activated(app));
            }
        } else if change.atom == x11.atoms._NET_CLIENT_LIST {
            let now = workspace.running_apps();
            for change in app_changes(&known, &now) {
                subscribers.send(change);
            }
            known = now;
        }
    }
}

fn watch_atspi(subscribers: Weak<Subscribers<AppChange>>) {
    let Ok(workspace) = SystemWorkspace::connect() else { return };
    let mut known = workspace.running_apps();
    let mut front = workspace.frontmost().map(|app| app.process_id);
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let Some(subscribers) = subscribers.upgrade() else { return };
        if let Some(app) = workspace.frontmost()
            && front != Some(app.process_id)
        {
            front = Some(app.process_id);
            subscribers.send(AppChange::Activated(app));
        }
        let now = workspace.running_apps();
        for change in app_changes(&known, &now) {
            subscribers.send(change);
        }
        known = now;
    }
}

impl Accessibility for SystemAccessibility {
    fn focused_element(&self) -> ServiceResult<Option<FocusedElement>> {
        let Some(focus) = self.focus()? else { return Ok(None) };
        let frame = self.atspi.extents(&focus.node).map(|frame| match &self.x11 {
            Some(x11) => x11.layout().to_logical_rect(frame),
            None => frame,
        });
        let label = self.atspi.name(&focus.node);
        Ok(Some(FocusedElement {
            is_editable: focus.is_editable(),
            is_secure: focus.is_secure(),
            app: focus.app,
            role: focus.role,
            label: Some(label).filter(|label| !label.is_empty()),
            frame,
        }))
    }

    fn focused_value(&self) -> ServiceResult<Option<String>> {
        let Some(focus) = self.focus()? else { return Ok(None) };
        if focus.is_secure() {
            return Err(ServiceError::Denied("Perry does not read password fields".into()));
        }
        Ok(self.atspi.text(&focus.node).ok())
    }

    fn set_focused_value(&self, value: &str) -> ServiceResult<()> {
        let focus = self.focus()?.ok_or_else(|| ServiceError::NotAvailable("nothing has focus".into()))?;
        if focus.is_secure() {
            return Err(ServiceError::Denied("Perry does not type into password fields".into()));
        }
        if !focus.is_editable() || !self.atspi.set_text_contents(&focus.node, value) {
            return Err(ServiceError::Failed("this field did not take the text".into()));
        }
        Ok(())
    }

    fn focused_document_path(&self) -> ServiceResult<Option<PathBuf>> {
        let Some(focus) = self.focus()? else { return Ok(None) };
        let mut node = Some(focus.node);
        for _ in 0..32 {
            let Some(current) = node else { break };
            if let Some(path) = self.atspi.document_url(&current).as_deref().and_then(document_path) {
                return Ok(Some(path));
            }
            node = self.atspi.parent(&current);
        }
        Ok(None)
    }

    fn app_menu(&self, app: &AppRef) -> ServiceResult<Vec<MenuItem>> {
        let application = self
            .atspi
            .applications()
            .into_iter()
            .find(|application| self.atspi.process_id(application) == app.process_id)
            .ok_or_else(|| ServiceError::NotAvailable(format!("{} is not on the accessibility bus", app.name)))?;
        let frames = self.atspi.frames(&application);
        let frame = frames
            .iter()
            .find(|frame| self.atspi.states(frame).contains(atspi_state::ACTIVE))
            .or(frames.first())
            .cloned()
            .ok_or_else(|| ServiceError::NotAvailable(format!("{} has no window", app.name)))?;
        let (identity, _) = self.identity(&application, &self.atspi.name(&frame));
        guard(&identity, &self.protected)?;
        let Some(bar) = self.atspi.descendants_with_role(&frame, "menu bar", 600).into_iter().next() else {
            return Ok(Vec::new());
        };
        Ok(self
            .atspi
            .children(&bar)
            .into_iter()
            .filter_map(|menu| {
                let title = self.atspi.name(&menu);
                if title.is_empty() {
                    return None;
                }
                let states = self.atspi.states(&menu);
                let open = states.contains(atspi_state::SELECTED) || states.contains(atspi_state::EXPANDED);
                Some(MenuItem { children: if open { self.menu_items(&menu) } else { Vec::new() }, title })
            })
            .collect())
    }

    fn elements_at(&self, app: &AppRef, point: Point) -> ServiceResult<Vec<NearbyElement>> {
        let application = self
            .atspi
            .applications()
            .into_iter()
            .find(|application| self.atspi.process_id(application) == app.process_id)
            .ok_or_else(|| ServiceError::NotAvailable(format!("{} is not on the accessibility bus", app.name)))?;
        let Some(x11) = &self.x11 else {
            return Err(ServiceError::NotAvailable(
                "Wayland gives windows no position on the desktop, so Perry cannot find what is at a point".into(),
            ));
        };
        let physical = x11.layout().to_physical_point(point);
        let frame = self
            .atspi
            .frames(&application)
            .into_iter()
            .find(|frame| self.atspi.extents(frame).is_some_and(|extents| extents.contains(physical)))
            .ok_or_else(|| ServiceError::NotAvailable(format!("{} has no window at that point", app.name)))?;
        let (identity, _) = self.identity(&application, &self.atspi.name(&frame));
        guard(&identity, &self.protected)?;
        let hit = self.atspi.accessible_at_point(&frame, physical.x.round() as i32, physical.y.round() as i32);
        let parent = self.atspi.parent(&hit);
        let parent_is_application = parent.as_ref().is_none_or(|parent| self.atspi.role_name(parent) == "application");
        let order = neighbourhood(hit, parent, parent_is_application, |node| self.atspi.children(node));
        Ok(order
            .into_iter()
            .filter_map(|node| {
                let frame = self.atspi.extents(&node)?;
                let role = self.atspi.role_name(&node);
                let label = self.atspi.name(&node);
                Some(NearbyElement {
                    is_secure: atspi_is_secure(&role),
                    role,
                    label: Some(label).filter(|label| !label.is_empty()),
                    frame: match &self.x11 {
                        Some(x11) => x11.layout().to_logical_rect(frame),
                        None => frame,
                    },
                })
            })
            .collect())
    }

    fn app_change_events(&self) -> Events<AppChange> {
        let receiver = self.subscribers.subscribe();
        self.watcher.get_or_init(|| {
            let subscribers = Arc::downgrade(&self.subscribers);
            let x11 = self.x11.is_some();
            let _ = std::thread::Builder::new()
                .name("perry-app-changes".into())
                .spawn(move || if x11 { watch_x11(subscribers) } else { watch_atspi(subscribers) });
        });
        receiver
    }
}
