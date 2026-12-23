use std::sync::Mutex;

use futures::future::BoxFuture;

use crate::auth_session::{AuthCallback, AuthSession};
use crate::service::{ServiceError, ServiceResult};

/// Answers each authorization with the next scripted callback URL.
#[derive(Debug, Default)]
pub struct ScriptedAuthSession {
    pub callbacks: Mutex<Vec<ServiceResult<String>>>,
    pub requests: Mutex<Vec<(String, AuthCallback)>>,
}

impl AuthSession for ScriptedAuthSession {
    fn authorize(&self, url: &str, callback: AuthCallback) -> BoxFuture<'_, ServiceResult<String>> {
        self.requests.lock().unwrap().push((url.into(), callback));
        let next = {
            let mut callbacks = self.callbacks.lock().unwrap();
            if callbacks.is_empty() {
                Err(ServiceError::Failed("the sign-in window was closed".into()))
            } else {
                callbacks.remove(0)
            }
        };
        Box::pin(async move { next })
    }
}
