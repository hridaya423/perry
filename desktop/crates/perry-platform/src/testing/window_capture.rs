use std::collections::BTreeMap;
use std::sync::Mutex;

use futures::future::BoxFuture;

use crate::service::{ServiceError, ServiceResult};
use crate::window_capture::{CapturedImage, WindowCapture};

#[derive(Debug, Default)]
pub struct FixedWindowCapture {
    pub allowed: bool,
    pub images: BTreeMap<u64, CapturedImage>,
    pub requests: Mutex<Vec<u64>>,
}

impl WindowCapture for FixedWindowCapture {
    fn can_capture(&self) -> bool {
        self.allowed
    }

    fn capture(&self, window_id: u64) -> BoxFuture<'_, ServiceResult<CapturedImage>> {
        self.requests.lock().unwrap().push(window_id);
        let result = if !self.allowed {
            Err(ServiceError::Denied("screen capture is not allowed".into()))
        } else {
            self.images.get(&window_id).cloned().ok_or_else(|| ServiceError::Failed(format!("no window {window_id}")))
        };
        Box::pin(async move { result })
    }
}
