use std::collections::HashMap;
use std::time::Duration;

use futures::stream::{self, StreamExt as _};
use serde::Serialize;
use serde::de::DeserializeOwned;
use zbus::blocking::Connection;
use zbus::zvariant::{DynamicType, ObjectPath, OwnedObjectPath, OwnedValue, Type, Value};

use super::roles::{AtspiStates, atspi_state};
use crate::geometry::{Point, Rect};
use crate::service::{ServiceError, ServiceResult};

const CALL_TIMEOUT: Duration = Duration::from_secs(2);
const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const SEARCH_LIMIT: usize = 4000;
const POINT_SEARCH_LIMIT: usize = 400;
/// Calls sent before the first answer. Each one's [`CALL_TIMEOUT`] starts when it is sent, so a
/// large number would time out an app that is slow but alive.
const IN_FLIGHT: usize = 16;

/// An AT-SPI object: the bus name of its app and its object path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Node {
    pub(crate) bus: String,
    pub(crate) path: OwnedObjectPath,
}

impl Node {
    fn from_reference((bus, path): (String, OwnedObjectPath)) -> Option<Self> {
        (!bus.is_empty() && path.as_str() != "/org/a11y/atspi/null").then_some(Self { bus, path })
    }
}

/// A blocking client of the accessibility bus.
pub(crate) struct Atspi {
    connection: Connection,
}

fn failed(error: zbus::Error) -> ServiceError {
    ServiceError::Failed(format!("AT-SPI: {error}"))
}

impl Atspi {
    /// Finds the accessibility bus through the session bus and turns accessibility on, as screen readers do,
    /// so toolkits that wait for it (Qt) start answering.
    pub(crate) fn connect() -> ServiceResult<Self> {
        let session = zbus::blocking::connection::Builder::session()
            .and_then(|builder| builder.method_timeout(CALL_TIMEOUT).build())
            .map_err(|error| ServiceError::NotAvailable(format!("no session bus: {error}")))?;
        let address: String = session
            .call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &())
            .and_then(|reply| reply.body().deserialize())
            .map_err(|error| ServiceError::NotAvailable(format!("no accessibility bus: {error}")))?;
        let _ = session.call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &("org.a11y.Status", "IsEnabled", Value::from(true)),
        );
        let connection = zbus::blocking::connection::Builder::address(address.as_str())
            .and_then(|builder| builder.method_timeout(CALL_TIMEOUT).build())
            .map_err(|error| ServiceError::NotAvailable(format!("the accessibility bus refused Perry: {error}")))?;
        Ok(Self { connection })
    }

    async fn send<B, R>(&self, node: &Node, interface: &str, method: &str, body: &B) -> ServiceResult<R>
    where
        B: Serialize + DynamicType,
        R: DeserializeOwned + Type,
    {
        self.connection
            .inner()
            .call_method(Some(node.bus.as_str()), node.path.as_str(), Some(interface), method, body)
            .await
            .and_then(|reply| reply.body().deserialize())
            .map_err(failed)
    }

    fn call<B, R>(&self, node: &Node, interface: &str, method: &str, body: &B) -> ServiceResult<R>
    where
        B: Serialize + DynamicType,
        R: DeserializeOwned + Type,
    {
        zbus::block_on(self.send(node, interface, method, body))
    }

    /// Runs `read` for every item with [`IN_FLIGHT`] at a time, answers in the items' order.
    fn concurrently<'a, T, F: Future>(&self, items: &'a [T], read: impl FnMut(&'a T) -> F) -> Vec<F::Output> {
        zbus::block_on(stream::iter(items).map(read).buffered(IN_FLIGHT).collect())
    }

    fn property(&self, node: &Node, interface: &str, name: &str) -> ServiceResult<OwnedValue> {
        self.call(node, "org.freedesktop.DBus.Properties", "Get", &(interface, name))
    }

    fn root() -> Node {
        Node { bus: REGISTRY.into(), path: ObjectPath::from_static_str_unchecked(ROOT).into() }
    }

    pub(crate) fn applications(&self) -> Vec<Node> {
        self.children(&Self::root())
    }

    pub(crate) fn children(&self, node: &Node) -> Vec<Node> {
        zbus::block_on(self.read_children(node))
    }

    async fn read_children(&self, node: &Node) -> Vec<Node> {
        self.send::<_, Vec<(String, OwnedObjectPath)>>(node, ACCESSIBLE, "GetChildren", &())
            .await
            .map(|children| children.into_iter().filter_map(Node::from_reference).collect())
            .unwrap_or_default()
    }

    pub(crate) fn parent(&self, node: &Node) -> Option<Node> {
        let value = self.property(node, ACCESSIBLE, "Parent").ok()?;
        Value::from(value).downcast::<(String, OwnedObjectPath)>().ok().and_then(Node::from_reference)
    }

    pub(crate) fn name(&self, node: &Node) -> String {
        zbus::block_on(self.read_name(node))
    }

    async fn read_name(&self, node: &Node) -> String {
        self.send::<_, OwnedValue>(node, "org.freedesktop.DBus.Properties", "Get", &(ACCESSIBLE, "Name"))
            .await
            .ok()
            .and_then(|value| String::try_from(value).ok())
            .unwrap_or_default()
    }

    pub(crate) fn role_name(&self, node: &Node) -> String {
        zbus::block_on(self.read_role_name(node))
    }

    async fn read_role_name(&self, node: &Node) -> String {
        self.send(node, ACCESSIBLE, "GetRoleName", &()).await.unwrap_or_default()
    }

    pub(crate) fn states(&self, node: &Node) -> AtspiStates {
        self.call::<_, Vec<u32>>(node, ACCESSIBLE, "GetState", &())
            .map(|words| AtspiStates::from_words(&words))
            .unwrap_or_default()
    }

    pub(crate) fn interfaces(&self, node: &Node) -> Vec<String> {
        self.call(node, ACCESSIBLE, "GetInterfaces", &()).unwrap_or_default()
    }

    /// The element's rectangle in screen pixels (`ATSPI_COORD_TYPE_SCREEN`).
    pub(crate) fn extents(&self, node: &Node) -> Option<Rect> {
        zbus::block_on(self.read_extents(node))
    }

    async fn read_extents(&self, node: &Node) -> Option<Rect> {
        let (x, y, width, height) =
            self.send::<_, (i32, i32, i32, i32)>(node, "org.a11y.atspi.Component", "GetExtents", &(0u32)).await.ok()?;
        (width > 0 && height > 0).then(|| Rect::new(f64::from(x), f64::from(y), f64::from(width), f64::from(height)))
    }

    /// The rectangle, role name and name of each node that has a rectangle, in order.
    pub(crate) fn describe(&self, nodes: &[Node]) -> Vec<(Rect, String, String)> {
        let described = self.concurrently(nodes, |node| async move {
            let extents = self.read_extents(node).await?;
            Some((extents, self.read_role_name(node).await, self.read_name(node).await))
        });
        described.into_iter().flatten().collect()
    }

    /// The process behind an app's bus name.
    pub(crate) fn process_id(&self, node: &Node) -> u32 {
        self.connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetConnectionUnixProcessID",
                &(node.bus.as_str()),
            )
            .and_then(|reply| reply.body().deserialize::<u32>())
            .unwrap_or(0)
    }

    pub(crate) fn text(&self, node: &Node) -> ServiceResult<String> {
        let count = self
            .property(node, "org.a11y.atspi.Text", "CharacterCount")
            .and_then(|value| i32::try_from(value).map_err(|error| ServiceError::Failed(error.to_string())))?;
        self.call(node, "org.a11y.atspi.Text", "GetText", &(0i32, count))
    }

    pub(crate) fn character_count(&self, node: &Node) -> Option<i32> {
        self.property(node, "org.a11y.atspi.Text", "CharacterCount").ok().and_then(|value| i32::try_from(value).ok())
    }

    pub(crate) fn caret(&self, node: &Node) -> Option<i32> {
        self.property(node, "org.a11y.atspi.Text", "CaretOffset").ok().and_then(|value| i32::try_from(value).ok())
    }

    pub(crate) fn set_caret(&self, node: &Node, offset: i32) -> bool {
        self.call::<_, bool>(node, "org.a11y.atspi.Text", "SetCaretOffset", &(offset)).unwrap_or(false)
    }

    pub(crate) fn insert_text(&self, node: &Node, position: i32, text: &str) -> bool {
        let length = text.chars().count() as i32;
        self.call::<_, bool>(node, "org.a11y.atspi.EditableText", "InsertText", &(position, text, length))
            .unwrap_or(false)
    }

    pub(crate) fn set_text_contents(&self, node: &Node, text: &str) -> bool {
        self.call::<_, bool>(node, "org.a11y.atspi.EditableText", "SetTextContents", &(text)).unwrap_or(false)
    }

    pub(crate) fn document_url(&self, node: &Node) -> Option<String> {
        ["DocURL", "URI"].into_iter().find_map(|name| {
            self.call::<_, String>(node, "org.a11y.atspi.Document", "GetAttributeValue", &(name))
                .ok()
                .filter(|value| !value.is_empty())
        })
    }

    /// The app's top-level windows: its children with a frame or window role.
    pub(crate) fn frames(&self, application: &Node) -> Vec<Node> {
        self.children(application)
            .into_iter()
            .filter(|child| {
                matches!(self.role_name(child).as_str(), "frame" | "window" | "dialog" | "file chooser" | "alert")
            })
            .collect()
    }

    /// The window the person is using, and its app.
    pub(crate) fn active_frame(&self) -> Option<(Node, Node)> {
        self.applications().into_iter().find_map(|application| {
            self.frames(&application)
                .into_iter()
                .find(|frame| self.states(frame).contains(atspi_state::ACTIVE))
                .map(|frame| (application, frame))
        })
    }

    /// The focused element under `frame`: the Collection interface's answer when the toolkit has one,
    /// else a walk of the showing part of the tree.
    pub(crate) fn focused_in(&self, frame: &Node) -> Option<Node> {
        let rule = (
            vec![1i32 << atspi_state::FOCUSED, 0i32],
            1i32,
            HashMap::<String, String>::new(),
            1i32,
            Vec::<i32>::new(),
            1i32,
            Vec::<String>::new(),
            1i32,
            false,
        );
        let matched = self
            .call::<_, Vec<(String, OwnedObjectPath)>>(
                frame,
                "org.a11y.atspi.Collection",
                "GetMatches",
                &(rule, 0u32, 1i32, true),
            )
            .ok()
            .and_then(|found| found.into_iter().find_map(Node::from_reference));
        if matched.is_some() {
            return matched;
        }
        let mut stack = vec![frame.clone()];
        let mut visited = 0;
        while let Some(node) = stack.pop() {
            visited += 1;
            if visited > SEARCH_LIMIT {
                return None;
            }
            let states = self.states(&node);
            if states.contains(atspi_state::FOCUSED) {
                return Some(node);
            }
            if node == *frame || states.contains(atspi_state::SHOWING) {
                stack.extend(self.children(&node).into_iter().rev());
            }
        }
        None
    }

    /// The deepest element under `(x, y)` in screen pixels, from `from` down through each
    /// `Component.GetAccessibleAtPoint` answer.
    pub(crate) fn accessible_at_point(&self, from: &Node, x: i32, y: i32) -> Node {
        let mut node = from.clone();
        for _ in 0..64 {
            let child = self
                .call::<_, (String, OwnedObjectPath)>(
                    &node,
                    "org.a11y.atspi.Component",
                    "GetAccessibleAtPoint",
                    &(x, y, 0u32),
                )
                .ok()
                .and_then(Node::from_reference);
            match child.filter(|child| *child != node).or_else(|| self.smallest_descendant_at(&node, x, y)) {
                Some(child) => node = child,
                None => break,
            }
        }
        node
    }

    /// GTK 3 containers such as a notebook with hidden tabs answer `GetAccessibleAtPoint` only for
    /// children whose extents hold the point, and their page tabs have no extents of their own.
    fn smallest_descendant_at(&self, from: &Node, x: i32, y: i32) -> Option<Node> {
        let point = Point::new(f64::from(x), f64::from(y));
        let mut best: Option<(f64, Node)> = None;
        let mut visited = 0;
        let mut stack = self.probe(&self.children(from), point, POINT_SEARCH_LIMIT);
        while let Some((node, extents, children)) = stack.pop() {
            visited += 1;
            if visited > POINT_SEARCH_LIMIT {
                break;
            }
            if let Some(extents) = extents.filter(|extents| extents.contains(point)) {
                let area = extents.width * extents.height;
                if best.as_ref().is_none_or(|(smallest, _)| area < *smallest) {
                    best = Some((area, node));
                }
            }
            stack.extend(self.probe(&children, point, POINT_SEARCH_LIMIT - visited));
        }
        best.map(|(_, node)| node)
    }

    /// What the search at `point` needs of the last `budget` of `nodes`, which are all it can still visit.
    fn probe(&self, nodes: &[Node], point: Point, budget: usize) -> Vec<(Node, Option<Rect>, Vec<Node>)> {
        self.concurrently(&nodes[nodes.len().saturating_sub(budget)..], |node| async move {
            let extents = self.read_extents(node).await;
            let children = if extents.is_none_or(|extents| extents.contains(point)) {
                self.read_children(node).await
            } else {
                Vec::new()
            };
            (node.clone(), extents, children)
        })
    }

    pub(crate) fn descendants_with_role(&self, from: &Node, role: &str, limit: usize) -> Vec<Node> {
        let mut found = Vec::new();
        let mut stack = vec![from.clone()];
        let mut visited = 0;
        while let Some(node) = stack.pop() {
            visited += 1;
            if visited > limit {
                break;
            }
            if self.role_name(&node) == role {
                found.push(node);
                continue;
            }
            stack.extend(self.children(&node).into_iter().rev());
        }
        found
    }
}
