use std::sync::Mutex;

use crate::deep_links::DeepLinks;
use crate::service::{Events, ServiceResult};
use crate::testing::events::EventSource;

#[derive(Debug, Default)]
pub struct MemoryDeepLinks {
    pub schemes: Mutex<Vec<String>>,
    source: EventSource<String>,
}

impl MemoryDeepLinks {
    pub fn open(&self, url: &str) {
        self.source.send(url.into());
    }
}

impl DeepLinks for MemoryDeepLinks {
    fn register(&self, scheme: &str) -> ServiceResult<()> {
        self.schemes.lock().unwrap().push(scheme.into());
        Ok(())
    }

    fn incoming(&self) -> Events<String> {
        self.source.subscribe()
    }
}
