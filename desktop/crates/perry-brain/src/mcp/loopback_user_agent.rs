use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::future::BoxFuture;
use perry_platform::loopback::{LoopbackListener, TcpLoopbackListener};
use url::Url;

use super::authorization::{AuthorizationUrlMaker, McpAuthError, McpAuthorizationUserAgent};
use crate::cancel;
use crate::error::BrainError;

pub type BrowserOpener = Arc<dyn Fn(Url) -> BoxFuture<'static, bool> + Send + Sync>;

const PAGE: &str = "<!doctype html><meta charset=utf-8><title>Perry</title><body style=\"font:16px -apple-system;margin:4em auto;max-width:28em\"><p>You can close this tab and return to Perry.</p>";

fn reply(status: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut data = head.into_bytes();
    data.extend_from_slice(body);
    data
}

/// `LoopbackMCPAuthorizationUserAgent`: opens the browser and waits for its redirect on 127.0.0.1.
pub struct LoopbackMcpAuthorizationUserAgent {
    open: BrowserOpener,
    timeout: Duration,
    listener: Arc<dyn LoopbackListener>,
}

impl LoopbackMcpAuthorizationUserAgent {
    pub fn new(open: BrowserOpener, timeout: Duration) -> Self {
        Self::with_listener(open, timeout, Arc::new(TcpLoopbackListener))
    }

    pub fn with_listener(open: BrowserOpener, timeout: Duration, listener: Arc<dyn LoopbackListener>) -> Self {
        Self { open, timeout, listener }
    }
}

#[async_trait]
impl McpAuthorizationUserAgent for LoopbackMcpAuthorizationUserAgent {
    async fn authorize(&self, make_authorization_url: AuthorizationUrlMaker) -> Result<Url, BrainError> {
        let mut binding = self.listener.bind().map_err(|_| BrainError::McpAuth(McpAuthError::BrowserUnavailable))?;
        let port = binding.port;
        let redirect = Url::parse(&format!("http://127.0.0.1:{port}/callback"))
            .map_err(|_| BrainError::McpAuth(McpAuthError::BrowserUnavailable))?;
        let authorization_url = make_authorization_url(redirect).await?;
        if !(self.open)(authorization_url).await {
            return Err(BrainError::McpAuth(McpAuthError::BrowserUnavailable));
        }
        let callback = async {
            while let Some(request) = binding.requests.recv().await {
                let parts: Vec<&str> = request.request_line.split(' ').filter(|part| !part.is_empty()).collect();
                let target = (parts.len() >= 2 && parts[0] == "GET")
                    .then(|| Url::parse(&format!("http://127.0.0.1:{port}{}", parts[1])).ok())
                    .flatten()
                    .filter(|target| target.path() == "/callback");
                match target {
                    Some(target) => {
                        request.respond(reply("200 OK", PAGE.as_bytes()));
                        return Ok(target);
                    }
                    None => request.respond(reply("404 Not Found", b"")),
                }
            }
            cancel::check()?;
            Err(BrainError::McpAuth(McpAuthError::TimedOut))
        };
        tokio::select! {
            outcome = callback => outcome,
            _ = tokio::time::sleep(self.timeout) => Err(BrainError::McpAuth(McpAuthError::TimedOut)),
            _ = cancel::cancelled() => Err(BrainError::Cancelled),
        }
    }
}
