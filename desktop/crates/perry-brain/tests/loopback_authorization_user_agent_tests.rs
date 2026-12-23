mod common;

use std::sync::Arc;
use std::time::Duration;

use common::mcp_world::query;
use futures::FutureExt;
use perry_brain::cancel;
use perry_brain::error::BrainError;
use perry_brain::mcp::authorization::{McpAuthError, McpAuthorizationUserAgent};
use perry_brain::mcp::loopback_user_agent::LoopbackMcpAuthorizationUserAgent;
use url::Url;

fn authorize_url() -> Url {
    Url::parse("https://as.example/authorize").unwrap()
}

#[tokio::test]
async fn test_binds_to_loopback_and_returns_the_callback_ignoring_stray_requests() {
    let agent = LoopbackMcpAuthorizationUserAgent::new(
        Arc::new(|url: Url| {
            async move {
                let redirect = query(&url).get("redirect_uri").cloned().unwrap();
                tokio::spawn(async move {
                    let client = reqwest::Client::builder().no_proxy().build().unwrap();
                    let _ = client.get(redirect.replace("/callback", "/favicon.ico")).send().await;
                    let _ = client.get(format!("{redirect}?code=abc&state=xyz&iss=i")).send().await;
                });
                true
            }
            .boxed()
        }),
        Duration::from_secs(10),
    );

    let received = agent
        .authorize(Box::new(|redirect: Url| {
            async move {
                assert_eq!(redirect.host_str(), Some("127.0.0.1"));
                assert_eq!(redirect.path(), "/callback");
                assert!(redirect.port().is_some());
                let mut parts = authorize_url();
                parts.query_pairs_mut().append_pair("redirect_uri", redirect.as_str());
                Ok(parts)
            }
            .boxed()
        }))
        .await
        .unwrap();

    assert_eq!(received.path(), "/callback");
    assert_eq!(
        query(&received),
        [("code", "abc"), ("state", "xyz"), ("iss", "i")]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect()
    );
}

#[tokio::test]
async fn test_reports_when_no_browser_could_be_opened() {
    let agent = LoopbackMcpAuthorizationUserAgent::new(Arc::new(|_| async { false }.boxed()), Duration::from_secs(10));
    match agent.authorize(Box::new(|_| async { Ok(authorize_url()) }.boxed())).await {
        Ok(url) => panic!("expected failure, got {url}"),
        Err(error) => assert_eq!(error, BrainError::McpAuth(McpAuthError::BrowserUnavailable)),
    }
}

#[tokio::test]
async fn test_cancelling_while_waiting_for_the_browser_surfaces_cancellation() {
    let (opened_tx, mut opened_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let agent = Arc::new(LoopbackMcpAuthorizationUserAgent::new(
        Arc::new(move |_| {
            let _ = opened_tx.send(());
            async { true }.boxed()
        }),
        Duration::from_secs(30),
    ));
    let task = {
        let agent = agent.clone();
        cancel::spawn(async move { agent.authorize(Box::new(|_| async { Ok(authorize_url()) }.boxed())).await })
    };
    opened_rx.recv().await;
    task.cancel();
    match task.join().await {
        Some(Ok(url)) => panic!("expected cancellation, got {url}"),
        Some(Err(error)) => assert!(error.is_cancelled(), "got {error:?}"),
        None => panic!("task did not finish"),
    }
}

#[tokio::test]
async fn test_gives_up_when_nobody_comes_back() {
    let agent =
        LoopbackMcpAuthorizationUserAgent::new(Arc::new(|_| async { true }.boxed()), Duration::from_millis(200));
    match agent.authorize(Box::new(|_| async { Ok(authorize_url()) }.boxed())).await {
        Ok(url) => panic!("expected failure, got {url}"),
        Err(error) => assert_eq!(error, BrainError::McpAuth(McpAuthError::TimedOut)),
    }
}
