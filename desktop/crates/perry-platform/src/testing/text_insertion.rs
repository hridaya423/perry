use std::sync::Mutex;

use crate::service::{ServiceError, ServiceResult};
use crate::text_insertion::{InsertionMethod, TextInsertion};
use crate::workspace::AppRef;

#[derive(Debug)]
pub struct RecordingTextInsertion {
    pub method: InsertionMethod,
    pub inserted: Mutex<Vec<(String, Option<AppRef>)>>,
    /// When set, every insertion fails with this error and types nothing.
    pub refusal: Mutex<Option<ServiceError>>,
}

impl Default for RecordingTextInsertion {
    fn default() -> Self {
        Self { method: InsertionMethod::Accessibility, inserted: Mutex::default(), refusal: Mutex::default() }
    }
}

impl TextInsertion for RecordingTextInsertion {
    fn insert(&self, text: &str, target: Option<&AppRef>) -> ServiceResult<InsertionMethod> {
        if let Some(refusal) = self.refusal.lock().unwrap().clone() {
            return Err(refusal);
        }
        self.inserted.lock().unwrap().push((text.into(), target.cloned()));
        Ok(self.method)
    }
}
