//! OAuth sign-in through the system browser, in place of `ASWebAuthenticationSession`.

use futures::future::BoxFuture;

use crate::service::ServiceResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthCallback {
    /// A loopback redirect on this port (RFC 8252).
    Loopback {
        port: u16,
    },
    Scheme(String),
}

pub trait AuthSession: Send + Sync {
    /// Opens `url` and returns the full callback URL once the provider redirects.
    fn authorize(&self, url: &str, callback: AuthCallback) -> BoxFuture<'_, ServiceResult<String>>;
}
