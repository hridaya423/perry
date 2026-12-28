use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use perry_platform::auth_session::{AuthCallback, AuthSession};
use perry_platform::service::{ServiceError, ServiceResult};
use perry_platform::url_opener::UrlOpener;
use tokio::sync::oneshot;

const RETURNED: &str = "<!doctype html><meta charset=utf-8><title>Perry</title><p style=\"font:16px system-ui;margin:40px\">You’re signed in. You can close this tab and go back to Perry.</p>";

type Waiting = Vec<(String, oneshot::Sender<String>)>;

/// Sign-in in the person's own browser: opens the page with the URL opener and returns the
/// callback that comes back through Perry's URL scheme or a loopback redirect.
#[derive(Clone)]
pub struct SystemAuthSession {
    urls: Arc<dyn UrlOpener>,
    waiting: Arc<Mutex<Waiting>>,
}

impl SystemAuthSession {
    pub fn new(urls: Arc<dyn UrlOpener>) -> Self {
        Self { urls, waiting: Arc::default() }
    }

    /// Hands `link` to the sign-in waiting for its scheme; false when none is.
    pub fn deliver(&self, link: &str) -> bool {
        let Some((scheme, _)) = link.split_once(':') else { return false };
        let mut waiting = self.waiting.lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(index) = waiting.iter().position(|(expected, _)| expected.eq_ignore_ascii_case(scheme)) else { return false };
        let (_, reply) = waiting.remove(index);
        reply.send(link.to_owned()).is_ok()
    }
}

fn loopback(listener: TcpListener, port: u16, reply: &oneshot::Sender<ServiceResult<String>>) -> ServiceResult<String> {
    listener.set_nonblocking(true).map_err(|error| ServiceError::Failed(error.to_string()))?;
    loop {
        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if reply.is_closed() {
                    return Err(ServiceError::Denied("the sign-in was cancelled".into()));
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
                continue;
            }
            Err(error) => return Err(ServiceError::Failed(error.to_string())),
        };
        let _ = stream.set_nonblocking(false);
        let mut line = String::new();
        if BufReader::new(&stream).read_line(&mut line).is_err() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some("GET"), Some(target)) = (parts.next(), parts.next()) else { continue };
        if !target.starts_with('/') || target.starts_with("/favicon") {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            continue;
        }
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{RETURNED}",
            RETURNED.len()
        );
        let _ = stream.write_all(response.as_bytes());
        return Ok(format!("http://127.0.0.1:{port}{target}"));
    }
}

impl AuthSession for SystemAuthSession {
    fn authorize(&self, url: &str, callback: AuthCallback) -> BoxFuture<'_, ServiceResult<String>> {
        let url = url.to_owned();
        Box::pin(async move {
            match callback {
                AuthCallback::Loopback { port } => {
                    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|error| ServiceError::Failed(error.to_string()))?;
                    let port = listener.local_addr().map_err(|error| ServiceError::Failed(error.to_string()))?.port();
                    self.urls.open(&url)?;
                    let (reply, answer) = oneshot::channel();
                    std::thread::spawn(move || {
                        let result = loopback(listener, port, &reply);
                        let _ = reply.send(result);
                    });
                    answer.await.map_err(|_| ServiceError::Failed("the sign-in listener stopped".into()))?
                }
                AuthCallback::Scheme(scheme) => {
                    let (reply, answer) = oneshot::channel();
                    self.waiting.lock().unwrap_or_else(|poison| poison.into_inner()).push((scheme, reply));
                    self.urls.open(&url)?;
                    answer.await.map_err(|_| ServiceError::Denied("the sign-in was replaced".into()))
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use perry_platform::url_opener::SettingsTarget;
    use std::io::Read;

    #[derive(Default)]
    struct Opened(Mutex<Vec<String>>);

    impl UrlOpener for Opened {
        fn open(&self, url: &str) -> ServiceResult<()> {
            self.0.lock().unwrap().push(url.to_owned());
            Ok(())
        }

        fn open_settings(&self, _target: SettingsTarget) -> ServiceResult<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_scheme_sign_in_opens_the_page_and_returns_the_link_that_comes_back() {
        let opened = Arc::new(Opened::default());
        let session = SystemAuthSession::new(opened.clone());
        let waiting = session.clone();
        let sign_in = tokio::spawn(async move { waiting.authorize("https://example.com/auth", AuthCallback::Scheme("dev.perry.perry".into())).await });
        while session.waiting.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
        assert!(!session.deliver("other:/x"));
        assert!(session.deliver("DEV.PERRY.PERRY:/oauth/callback?code=7"));
        assert_eq!(sign_in.await.unwrap().unwrap(), "DEV.PERRY.PERRY:/oauth/callback?code=7");
        assert_eq!(*opened.0.lock().unwrap(), ["https://example.com/auth"]);
    }

    #[tokio::test]
    async fn a_loopback_sign_in_answers_the_browser_and_returns_the_redirect() {
        let probe = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let opened = Arc::new(Opened::default());
        let session = SystemAuthSession::new(opened.clone());
        let sign_in = tokio::spawn(async move { session.authorize("https://example.com/auth", AuthCallback::Loopback { port }).await });
        let browser = std::thread::spawn(move || {
            while opened.0.lock().unwrap().is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.write_all(b"GET /callback?code=42&state=s HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
            let mut page = String::new();
            stream.read_to_string(&mut page).unwrap();
            page
        });
        assert_eq!(sign_in.await.unwrap().unwrap(), format!("http://127.0.0.1:{port}/callback?code=42&state=s"));
        assert!(browser.join().unwrap().contains("You’re signed in"));
    }
}
