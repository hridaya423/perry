//! The `org.freedesktop.portal.ScreenCast` handshake Wayland needs before any
//! pixels: one dialog the first time, then a restore token
//! (`persist_mode` 2) that skips it while the person keeps the grant.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Duration;

use zbus::MatchRule;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type as MessageType;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::geometry::Rect;
use crate::service::{ServiceError, ServiceResult};

pub(crate) const PORTAL: &str = "org.freedesktop.portal.Desktop";
pub(crate) const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SCREEN_CAST: &str = "org.freedesktop.portal.ScreenCast";
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(120);

/// `SourceType` monitor, `CursorMode` hidden, `persist_mode` until revoked.
pub const MONITOR_SOURCE: u32 = 1;
pub const CURSOR_HIDDEN: u32 = 1;
pub const PERSIST_UNTIL_REVOKED: u32 = 2;

/// The path of the `Request` object a portal call with `token` creates, which
/// must be watched before the call so its `Response` is never missed.
pub fn request_path(unique_name: &str, token: &str) -> String {
    let sender = unique_name.trim_start_matches(':').replace('.', "_");
    format!("/org/freedesktop/portal/desktop/request/{sender}/{token}")
}

/// `SelectSources` options: one monitor, no cursor, kept until revoked, and the
/// previous grant's token when there is one.
pub fn select_sources_options<'a>(token: &'a str, restore_token: Option<&'a str>) -> HashMap<&'static str, Value<'a>> {
    let mut options = HashMap::from([
        ("handle_token", Value::from(token)),
        ("types", Value::from(MONITOR_SOURCE)),
        ("multiple", Value::from(false)),
        ("cursor_mode", Value::from(CURSOR_HIDDEN)),
        ("persist_mode", Value::from(PERSIST_UNTIL_REVOKED)),
    ]);
    if let Some(restore_token) = restore_token.filter(|token| !token.is_empty()) {
        options.insert("restore_token", Value::from(restore_token));
    }
    options
}

/// A granted stream: its PipeWire node and where its monitor sits, in logical points.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub node_id: u32,
    pub area: Option<Rect>,
}

/// What `Start` granted.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    pub session: String,
    pub streams: Vec<Stream>,
    /// Pass back next time to skip the dialog.
    pub restore_token: Option<String>,
}

/// The pixel rectangle of `window` inside a stream image of `image_width` by
/// `image_height` pixels that shows `area`; `None` when they do not overlap.
pub fn crop(window: Rect, area: Rect, image_width: u32, image_height: u32) -> Option<(u32, u32, u32, u32)> {
    if area.width <= 0.0 || area.height <= 0.0 {
        return None;
    }
    let scale_x = f64::from(image_width) / area.width;
    let scale_y = f64::from(image_height) / area.height;
    let left = (window.min_x().max(area.min_x()) - area.min_x()) * scale_x;
    let top = (window.min_y().max(area.min_y()) - area.min_y()) * scale_y;
    let right = (window.max_x().min(area.max_x()) - area.min_x()) * scale_x;
    let bottom = (window.max_y().min(area.max_y()) - area.min_y()) * scale_y;
    if right <= left || bottom <= top {
        return None;
    }
    let (x, y) = (left.floor() as u32, top.floor() as u32);
    let width = (right.ceil() as u32).min(image_width).saturating_sub(x);
    let height = (bottom.ceil() as u32).min(image_height).saturating_sub(y);
    (width > 0 && height > 0).then_some((x, y, width, height))
}

/// A portal interface and the words its errors use.
pub(crate) struct PortalInterface {
    pub(crate) name: &'static str,
    pub(crate) label: &'static str,
    pub(crate) request: &'static str,
    pub(crate) declined: &'static str,
}

const SCREEN_CAST_PORTAL: PortalInterface = PortalInterface {
    name: SCREEN_CAST,
    label: "ScreenCast portal",
    request: "the screen sharing request",
    declined: "screen sharing was declined",
};

pub(crate) fn portal_failed(interface: &PortalInterface, error: zbus::Error) -> ServiceError {
    ServiceError::Failed(format!(
        "Your desktop couldn’t complete {}. ({}: {error})",
        interface.request, interface.label
    ))
}

fn unanswered(interface: &PortalInterface) -> ServiceError {
    ServiceError::Denied(format!(
        "Nobody answered {}. Try again and choose an option in your desktop’s dialog.",
        interface.request
    ))
}

/// What a `Response` code means: 0 granted, 1 the person said no, anything else the desktop gave up.
fn answered(interface: &PortalInterface, code: u32) -> ServiceResult<()> {
    match code {
        0 => Ok(()),
        1 => Err(ServiceError::Denied(interface.declined.into())),
        _ => Err(ServiceError::Failed(format!(
            "Your desktop closed {} before it finished. Try again.",
            interface.request
        ))),
    }
}

pub(crate) fn field<T>(results: &HashMap<String, OwnedValue>, key: &str) -> Option<T>
where
    T: TryFrom<Value<'static>>,
    <T as TryFrom<Value<'static>>>::Error: Into<zbus::zvariant::Error>,
{
    Value::from(results.get(key)?.try_clone().ok()?).downcast().ok()
}

/// Calls `method` and waits for its `Request`'s `Response`, watching the
/// request path before the call so the answer is never missed.
pub(crate) fn portal_call(
    connection: &Connection,
    interface: &PortalInterface,
    method: &str,
    token: &str,
    body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
) -> ServiceResult<HashMap<String, OwnedValue>> {
    portal_call_within(connection, interface, method, token, body, RESPONSE_TIMEOUT)
}

pub(crate) fn portal_call_within(
    connection: &Connection,
    interface: &PortalInterface,
    method: &str,
    token: &str,
    body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
    timeout: Duration,
) -> ServiceResult<HashMap<String, OwnedValue>> {
    let failed = |error: zbus::Error| portal_failed(interface, error);
    let unique = connection.unique_name().map(|name| name.to_string()).unwrap_or_default();
    let path = request_path(&unique, token);
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .path(path.as_str())
        .and_then(|builder| builder.interface("org.freedesktop.portal.Request"))
        .and_then(|builder| builder.member("Response"))
        .map_err(failed)?
        .build();
    let mut responses = MessageIterator::for_match_rule(rule, connection, None).map_err(failed)?;
    let _: OwnedObjectPath = connection
        .call_method(Some(PORTAL), PORTAL_PATH, Some(interface.name), method, body)
        .and_then(|reply| reply.body().deserialize())
        .map_err(failed)?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(responses.next());
    });
    let message = match receiver.recv_timeout(timeout) {
        Ok(Some(Ok(message))) => message,
        Ok(Some(Err(error))) => return Err(failed(error)),
        _ => return Err(unanswered(interface)),
    };
    let (code, results): (u32, HashMap<String, OwnedValue>) = message.body().deserialize().map_err(failed)?;
    answered(interface, code).map(|()| results)
}

/// Runs `CreateSession`, `SelectSources` and `Start`. The portal shows its
/// dialog unless `restore_token` is still valid.
pub fn start(restore_token: Option<&str>) -> ServiceResult<Grant> {
    let connection = zbus::blocking::connection::Builder::session()
        .and_then(|builder| builder.build())
        .map_err(|error| ServiceError::NotAvailable(format!("Perry couldn’t reach your desktop session. ({error})")))?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let session_token = format!("perry_session_{id}");
    let created = portal_call(
        &connection,
        &SCREEN_CAST_PORTAL,
        "CreateSession",
        &format!("perry_create_{id}"),
        &(HashMap::from([
            ("handle_token", Value::from(format!("perry_create_{id}"))),
            ("session_handle_token", Value::from(session_token)),
        ]),),
    )?;
    let session = field::<String>(&created, "session_handle")
        .ok_or_else(|| ServiceError::Failed("Your desktop didn’t start screen sharing. Try again.".into()))?;
    let session_path =
        OwnedObjectPath::try_from(session.as_str()).map_err(|error| ServiceError::Failed(error.to_string()))?;
    let select_token = format!("perry_select_{id}");
    portal_call(
        &connection,
        &SCREEN_CAST_PORTAL,
        "SelectSources",
        &select_token,
        &(&session_path, select_sources_options(&select_token, restore_token)),
    )?;
    let start_token = format!("perry_start_{id}");
    let started = portal_call(
        &connection,
        &SCREEN_CAST_PORTAL,
        "Start",
        &start_token,
        &(&session_path, "", HashMap::from([("handle_token", Value::from(start_token.as_str()))])),
    )?;
    let streams = field::<Vec<(u32, HashMap<String, OwnedValue>)>>(&started, "streams")
        .unwrap_or_default()
        .into_iter()
        .map(|(node_id, properties)| {
            let position = field::<(i32, i32)>(&properties, "position");
            let size = field::<(i32, i32)>(&properties, "size");
            let area = position.zip(size).map(|((x, y), (width, height))| {
                Rect::new(f64::from(x), f64::from(y), f64::from(width), f64::from(height))
            });
            Stream { node_id, area }
        })
        .collect();
    let restore_token = field::<String>(&started, "restore_token");
    Ok(Grant { session, streams, restore_token })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_response_code_reads_as_a_sentence_a_person_can_act_on() {
        assert_eq!(answered(&SCREEN_CAST_PORTAL, 0), Ok(()));
        assert_eq!(answered(&SCREEN_CAST_PORTAL, 1), Err(ServiceError::Denied("screen sharing was declined".into())));
        assert_eq!(
            answered(&SCREEN_CAST_PORTAL, 2),
            Err(ServiceError::Failed(
                "Your desktop closed the screen sharing request before it finished. Try again.".into()
            ))
        );
        assert_eq!(
            unanswered(&SCREEN_CAST_PORTAL),
            ServiceError::Denied(
                "Nobody answered the screen sharing request. Try again and choose an option in your desktop’s dialog."
                    .into()
            )
        );
    }
}
