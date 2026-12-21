use std::sync::Mutex;

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::service::ServiceResult;
use crate::single_instance::{Instance, SingleInstance};

/// The first `acquire` becomes primary; later ones forward their arguments to it.
#[derive(Debug, Default)]
pub struct MemorySingleInstance {
    primary: Mutex<Option<UnboundedSender<Vec<String>>>>,
}

impl SingleInstance for MemorySingleInstance {
    fn acquire(&self, arguments: Vec<String>) -> ServiceResult<Instance> {
        let mut primary = self.primary.lock().unwrap();
        if let Some(sender) = primary.as_ref().filter(|sender| !sender.is_closed()) {
            let _ = sender.send(arguments);
            return Ok(Instance::Forwarded);
        }
        let (sender, receiver) = unbounded_channel();
        *primary = Some(sender);
        Ok(Instance::Primary(receiver))
    }
}
