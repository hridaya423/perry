//! The desktop's own save dialog through `org.freedesktop.portal.FileChooser`,
//! so GNOME, KDE and Xfce each show their native chooser.

use std::collections::HashMap;
use std::time::Duration;

use zbus::zvariant::Value;

use crate::service::{ServiceError, ServiceResult};
use crate::window_capture::portal::{PORTAL, PortalInterface, field, portal_call_within};

const FILE_CHOOSER: PortalInterface = PortalInterface {
    name: "org.freedesktop.portal.FileChooser",
    label: "FileChooser portal",
    request: "the save dialog",
    declined: "the save was cancelled",
};
const CHOOSING_TIME: Duration = Duration::from_secs(30 * 60);

/// Asks where to save `current_name`. `Ok(None)` when the person cancels;
/// `Err(NotAvailable)` when the session has no portal.
pub fn save_file(title: &str, current_name: &str) -> ServiceResult<Option<String>> {
    let connection = zbus::blocking::connection::Builder::session()
        .and_then(|builder| builder.build())
        .map_err(|error| ServiceError::NotAvailable(format!("no session bus: {error}")))?;
    let owner = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(PORTAL,),
        )
        .and_then(|reply| reply.body().deserialize::<bool>())
        .unwrap_or(false);
    if !owner {
        return Err(ServiceError::NotAvailable("no desktop portal in this session".into()));
    }
    let token = format!("perry_save_{}", std::process::id());
    let options = HashMap::from([
        ("handle_token", Value::from(token.as_str())),
        ("current_name", Value::from(current_name)),
        ("modal", Value::from(true)),
    ]);
    match portal_call_within(&connection, &FILE_CHOOSER, "SaveFile", &token, &("", title, options), CHOOSING_TIME) {
        Ok(results) => Ok(field::<Vec<String>>(&results, "uris").and_then(|uris| uris.into_iter().next())),
        Err(ServiceError::Denied(_)) => Ok(None),
        Err(error) => Err(error),
    }
}
