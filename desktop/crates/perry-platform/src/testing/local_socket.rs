use std::collections::BTreeMap;
use std::sync::Mutex;

use tokio::io::DuplexStream;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::local_socket::{LocalConnection, LocalSocket};
use crate::service::{Events, ServiceError, ServiceResult};

/// Connections are in-memory duplex pipes; `connect` returns the client end.
#[derive(Debug, Default)]
pub struct MemoryLocalSocket {
    listeners: Mutex<BTreeMap<String, UnboundedSender<Box<dyn LocalConnection>>>>,
}

impl MemoryLocalSocket {
    pub fn connect(&self, name: &str) -> ServiceResult<DuplexStream> {
        let listeners = self.listeners.lock().unwrap();
        let listener =
            listeners.get(name).ok_or_else(|| ServiceError::NotAvailable(format!("nothing listens on {name}")))?;
        let (client, server) = tokio::io::duplex(64 * 1024);
        listener.send(Box::new(server)).map_err(|_| ServiceError::NotAvailable(format!("{name} closed")))?;
        Ok(client)
    }
}

impl LocalSocket for MemoryLocalSocket {
    fn listen(&self, name: &str) -> ServiceResult<Events<Box<dyn LocalConnection>>> {
        let mut listeners = self.listeners.lock().unwrap();
        if listeners.get(name).is_some_and(|sender| !sender.is_closed()) {
            return Err(ServiceError::Failed(format!("{name} is already in use")));
        }
        let (sender, receiver) = unbounded_channel();
        listeners.insert(name.into(), sender);
        Ok(receiver)
    }
}
