use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type as MessageType;
use zbus::zvariant::{DynamicType, ObjectPath, OwnedObjectPath, OwnedValue, Type, Value};
use zbus::{DBusError, MatchRule, Message};

use super::naming::{secret_service_attributes, secret_service_label};
use super::{SecretStore, SecretStoreError};

const DESTINATION: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const ITEM: &str = "org.freedesktop.Secret.Item";
const SESSION: &str = "org.freedesktop.Secret.Session";
const PROMPT: &str = "org.freedesktop.Secret.Prompt";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const NONE: &str = "/";
const CONTENT_TYPE: &str = "application/octet-stream";
const GENERIC_SCHEMA: &str = "org.freedesktop.Secret.Generic";

/// The freedesktop Secret Service on the session bus: GNOME Keyring, or
/// KWallet through its Secret Service bridge.
///
/// Items carry the attributes [`secret_service_attributes`] (plus
/// `xdg:schema`) and are created in the collection behind the `default`
/// alias, the login keyring. Lookups match on service and account in any
/// collection, as a Keychain query does. Saving an existing item replaces its
/// secret in place.
///
/// Readable after first unlock: the login collection is unlocked by the
/// login password at sign-in and stays unlocked for the session, which
/// matches `kSecAttrAccessibleAfterFirstUnlock`. When the collection is
/// locked, the store asks the service to unlock it, which shows the
/// desktop's password prompt; a dismissed or timed-out prompt returns
/// [`SecretStoreError::USER_CANCELED`].
///
/// Secrets travel over the session bus in the `plain` transfer algorithm. The
/// bus is private to the user, and the service stores them encrypted.
///
/// With no Secret Service on the bus, [`SecretServiceStore::connect`] returns
/// [`SecretStoreError::NOT_AVAILABLE`]. Nothing falls back to plain text; the
/// app may offer [`super::EncryptedFileSecretStore`] instead.
#[derive(Debug, Clone)]
pub struct SecretServiceStore {
    connection: Connection,
    prompt_timeout: Duration,
}

type Secret<'a> = (ObjectPath<'a>, Vec<u8>, Vec<u8>, &'a str);
type ReturnedSecret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

fn error_name_status(name: &str) -> i32 {
    match name {
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner"
        | "org.freedesktop.DBus.Error.NoServer"
        | "org.freedesktop.DBus.Error.Disconnected" => SecretStoreError::NOT_AVAILABLE,
        name if name.starts_with("org.freedesktop.DBus.Error.Spawn.") => SecretStoreError::NOT_AVAILABLE,
        "org.freedesktop.Secret.Error.IsLocked" => SecretStoreError::INTERACTION_NOT_ALLOWED,
        "org.freedesktop.DBus.Error.InvalidArgs" => SecretStoreError::PARAM,
        _ => SecretStoreError::INTERNAL,
    }
}

fn status_code(error: &zbus::Error) -> i32 {
    match error {
        zbus::Error::MethodError(name, _, _) => error_name_status(name.as_str()),
        zbus::Error::FDO(error) => error_name_status(error.name().as_str()),
        zbus::Error::InputOutput(_)
        | zbus::Error::Address(_)
        | zbus::Error::Handshake(_)
        | zbus::Error::Connection(..) => SecretStoreError::NOT_AVAILABLE,
        _ => SecretStoreError::INTERNAL,
    }
}

fn status(error: zbus::Error) -> SecretStoreError {
    SecretStoreError::new(status_code(&error))
}

fn is_none(path: &OwnedObjectPath) -> bool {
    path.as_str() == NONE
}

struct Session<'a> {
    store: &'a SecretServiceStore,
    path: OwnedObjectPath,
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let _: Result<(), _> = self.store.call(&self.path, SESSION, "Close", &());
    }
}

impl SecretServiceStore {
    /// Connects to the session bus and opens a session with the Secret
    /// Service, starting it through D-Bus activation when it is installed.
    pub fn connect() -> Result<Self, SecretStoreError> {
        Self::with_connection(Connection::session().map_err(status)?)
    }

    /// Connects to the bus at `address`, a D-Bus address such as
    /// `unix:path=/run/user/1000/bus`.
    pub fn connect_to(address: &str) -> Result<Self, SecretStoreError> {
        let connection = zbus::blocking::connection::Builder::address(address)
            .and_then(|builder| builder.build())
            .map_err(status)?;
        Self::with_connection(connection)
    }

    fn with_connection(connection: Connection) -> Result<Self, SecretStoreError> {
        let store = Self { connection, prompt_timeout: Duration::from_secs(120) };
        drop(store.open_session()?);
        Ok(store)
    }

    /// How long an unlock prompt may wait for the user before it is dismissed.
    pub fn with_prompt_timeout(mut self, timeout: Duration) -> Self {
        self.prompt_timeout = timeout;
        self
    }

    fn call<B, R>(&self, path: &ObjectPath<'_>, interface: &str, method: &str, body: &B) -> Result<R, SecretStoreError>
    where
        B: Serialize + DynamicType,
        R: DeserializeOwned + Type,
    {
        let reply =
            self.connection.call_method(Some(DESTINATION), path, Some(interface), method, body).map_err(status)?;
        reply.body().deserialize().map_err(status)
    }

    fn property<T>(&self, path: &ObjectPath<'_>, interface: &str, name: &str) -> Result<T, SecretStoreError>
    where
        T: TryFrom<OwnedValue>,
    {
        let value: OwnedValue = self.call(path, PROPERTIES, "Get", &(interface, name))?;
        T::try_from(value).map_err(|_| SecretStoreError::new(SecretStoreError::DECODE))
    }

    fn service_path() -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked(SERVICE_PATH)
    }

    fn open_session(&self) -> Result<Session<'_>, SecretStoreError> {
        let (_, path): (OwnedValue, OwnedObjectPath) =
            self.call(&Self::service_path(), SERVICE, "OpenSession", &("plain", Value::from("")))?;
        Ok(Session { store: self, path })
    }

    fn prompt(&self, path: &OwnedObjectPath) -> Result<OwnedValue, SecretStoreError> {
        let rule = MatchRule::builder()
            .msg_type(MessageType::Signal)
            .path(path.as_ref())
            .and_then(|builder| builder.interface(PROMPT))
            .and_then(|builder| builder.member("Completed"))
            .map_err(status)?
            .build();
        let mut signals = MessageIterator::for_match_rule(rule, &self.connection, None).map_err(status)?;
        let () = self.call(path, PROMPT, "Prompt", &("",))?;
        let (sender, receiver) = mpsc::channel::<Option<zbus::Result<Message>>>();
        std::thread::spawn(move || {
            let _ = sender.send(signals.next());
        });
        match receiver.recv_timeout(self.prompt_timeout) {
            Ok(Some(Ok(message))) => {
                let (dismissed, result): (bool, OwnedValue) = message.body().deserialize().map_err(status)?;
                if dismissed { Err(SecretStoreError::new(SecretStoreError::USER_CANCELED)) } else { Ok(result) }
            }
            Ok(Some(Err(error))) => Err(status(error)),
            Ok(None) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(SecretStoreError::new(SecretStoreError::NOT_AVAILABLE))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _: Result<(), _> = self.call(path, PROMPT, "Dismiss", &());
                Err(SecretStoreError::new(SecretStoreError::USER_CANCELED))
            }
        }
    }

    fn unlock(&self, objects: Vec<OwnedObjectPath>) -> Result<Vec<OwnedObjectPath>, SecretStoreError> {
        let (mut unlocked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            self.call(&Self::service_path(), SERVICE, "Unlock", &(objects,))?;
        if !is_none(&prompt) {
            let result = self.prompt(&prompt)?;
            unlocked.extend(
                Vec::<OwnedObjectPath>::try_from(result)
                    .map_err(|_| SecretStoreError::new(SecretStoreError::DECODE))?,
            );
        }
        Ok(unlocked)
    }

    fn search(
        &self,
        attributes: &HashMap<&str, &str>,
    ) -> Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>), SecretStoreError> {
        self.call(&Self::service_path(), SERVICE, "SearchItems", &(attributes,))
    }

    fn unlocked_items(&self, attributes: &HashMap<&str, &str>) -> Result<Vec<OwnedObjectPath>, SecretStoreError> {
        let (mut unlocked, locked) = self.search(attributes)?;
        if !locked.is_empty() {
            let opened = self.unlock(locked)?;
            if opened.is_empty() {
                return Err(SecretStoreError::new(SecretStoreError::INTERACTION_NOT_ALLOWED));
            }
            unlocked.extend(opened);
        }
        Ok(unlocked)
    }

    fn default_collection(&self) -> Result<OwnedObjectPath, SecretStoreError> {
        let alias: OwnedObjectPath = self.call(&Self::service_path(), SERVICE, "ReadAlias", &("default",))?;
        let collection = if is_none(&alias) {
            let label = HashMap::from([("org.freedesktop.Secret.Collection.Label", Value::from("Login"))]);
            let (created, prompt): (OwnedObjectPath, OwnedObjectPath) =
                self.call(&Self::service_path(), SERVICE, "CreateCollection", &(label, "default"))?;
            if is_none(&created) {
                OwnedObjectPath::try_from(self.prompt(&prompt)?)
                    .map_err(|_| SecretStoreError::new(SecretStoreError::DECODE))?
            } else {
                created
            }
        } else {
            alias
        };
        if self.property::<bool>(&collection, COLLECTION, "Locked")?
            && self.unlock(vec![collection.clone()])?.is_empty()
        {
            return Err(SecretStoreError::new(SecretStoreError::INTERACTION_NOT_ALLOWED));
        }
        Ok(collection)
    }

    fn run_returned_prompt(&self, prompt: OwnedObjectPath) -> Result<(), SecretStoreError> {
        if !is_none(&prompt) {
            self.prompt(&prompt)?;
        }
        Ok(())
    }
}

impl SecretStore for SecretServiceStore {
    fn save(&self, service: &str, account: &str, secret: &[u8]) -> Result<(), SecretStoreError> {
        let session = self.open_session()?;
        let attributes: HashMap<&str, &str> = secret_service_attributes(service, account).into_iter().collect();
        let items = self.unlocked_items(&attributes)?;
        let value: Secret<'_> = (session.path.as_ref(), Vec::new(), secret.to_vec(), CONTENT_TYPE);
        if items.is_empty() {
            let collection = self.default_collection()?;
            let mut stored = attributes.clone();
            stored.insert("xdg:schema", GENERIC_SCHEMA);
            let properties = HashMap::from([
                ("org.freedesktop.Secret.Item.Label", Value::from(secret_service_label(service, account))),
                ("org.freedesktop.Secret.Item.Attributes", Value::from(stored)),
            ]);
            let (_, prompt): (OwnedObjectPath, OwnedObjectPath) =
                self.call(&collection, COLLECTION, "CreateItem", &(properties, value, true))?;
            return self.run_returned_prompt(prompt);
        }
        for item in items {
            let () = self.call(&item, ITEM, "SetSecret", &(value.clone(),))?;
        }
        Ok(())
    }

    fn read(&self, service: &str, account: &str) -> Result<Option<Vec<u8>>, SecretStoreError> {
        let session = self.open_session()?;
        let attributes: HashMap<&str, &str> = secret_service_attributes(service, account).into_iter().collect();
        let Some(item) = self.unlocked_items(&attributes)?.into_iter().next() else { return Ok(None) };
        let (_, _, value, _): ReturnedSecret = self.call(&item, ITEM, "GetSecret", &(session.path.as_ref(),))?;
        Ok(Some(value))
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretStoreError> {
        let attributes: HashMap<&str, &str> = secret_service_attributes(service, account).into_iter().collect();
        for item in self.unlocked_items(&attributes)? {
            let prompt: OwnedObjectPath = self.call(&item, ITEM, "Delete", &())?;
            self.run_returned_prompt(prompt)?;
        }
        Ok(())
    }

    fn accounts(&self, service: &str) -> Result<Vec<String>, SecretStoreError> {
        let attributes = HashMap::from([("service", service)]);
        self.unlocked_items(&attributes)?
            .iter()
            .map(|item| {
                let attributes: HashMap<String, String> = self.property(item, ITEM, "Attributes")?;
                Ok(attributes.get("account").cloned().unwrap_or_default())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_service_maps_to_not_available() {
        let error = zbus::Error::InputOutput(std::sync::Arc::new(std::io::Error::from(std::io::ErrorKind::NotFound)));
        assert_eq!(status_code(&error), SecretStoreError::NOT_AVAILABLE);
        assert_eq!(status_code(&zbus::Error::Address("nope".into())), SecretStoreError::NOT_AVAILABLE);
        let unknown = zbus::fdo::Error::ServiceUnknown("org.freedesktop.secrets".into());
        assert_eq!(status_code(&zbus::Error::FDO(Box::new(unknown))), SecretStoreError::NOT_AVAILABLE);
        assert_eq!(
            error_name_status("org.freedesktop.Secret.Error.IsLocked"),
            SecretStoreError::INTERACTION_NOT_ALLOWED
        );
    }
}
