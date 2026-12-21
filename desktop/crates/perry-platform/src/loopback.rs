//! A loopback HTTP listener for OAuth redirects, in place of Network's `NWListener`.

use std::io;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

/// One request that reached the listener: its request line, and a way to answer it.
#[derive(Debug)]
pub struct LoopbackRequest {
    /// The first line, without the trailing CRLF, decoded as lossy UTF-8.
    pub request_line: String,
    reply: Option<oneshot::Sender<Vec<u8>>>,
}

impl LoopbackRequest {
    pub fn new(request_line: impl Into<String>, reply: oneshot::Sender<Vec<u8>>) -> Self {
        Self { request_line: request_line.into(), reply: Some(reply) }
    }

    /// Writes `response` as the whole reply, then closes the connection.
    pub fn respond(mut self, response: Vec<u8>) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(response);
        }
    }
}

/// A bound listener. Dropping it stops accepting connections.
pub struct LoopbackBinding {
    pub port: u16,
    pub requests: mpsc::UnboundedReceiver<LoopbackRequest>,
    stop: Option<oneshot::Sender<()>>,
}

impl LoopbackBinding {
    pub fn new(port: u16, requests: mpsc::UnboundedReceiver<LoopbackRequest>, stop: oneshot::Sender<()>) -> Self {
        Self { port, requests, stop: Some(stop) }
    }
}

impl Drop for LoopbackBinding {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

pub trait LoopbackListener: Send + Sync {
    /// Binds 127.0.0.1 on a free port. Must be called inside a Tokio runtime.
    fn bind(&self) -> io::Result<LoopbackBinding>;
}

/// A TCP listener on 127.0.0.1 through Tokio, on every operating system.
#[derive(Debug, Default, Clone, Copy)]
pub struct TcpLoopbackListener;

const REQUEST_LINE_LIMIT: usize = 4096;

async fn serve(mut stream: tokio::net::TcpStream, requests: mpsc::UnboundedSender<LoopbackRequest>) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let line = loop {
        if let Some(end) = buffer.windows(2).position(|pair| pair == b"\r\n") {
            break String::from_utf8_lossy(&buffer[..end]).into_owned();
        }
        if buffer.len() >= REQUEST_LINE_LIMIT {
            return;
        }
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(count) => buffer.extend_from_slice(&chunk[..count]),
        }
    };
    let (reply, answer) = oneshot::channel();
    if requests.send(LoopbackRequest::new(line, reply)).is_err() {
        return;
    }
    if let Ok(response) = answer.await {
        let _ = stream.write_all(&response).await;
        let _ = stream.shutdown().await;
    }
}

impl LoopbackListener for TcpLoopbackListener {
    fn bind(&self) -> io::Result<LoopbackBinding> {
        let std_listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        std_listener.set_nonblocking(true)?;
        let port = std_listener.local_addr()?.port();
        let listener = tokio::net::TcpListener::from_std(std_listener)?;
        let (sender, requests) = mpsc::unbounded_channel();
        let (stop, mut stopped) = oneshot::channel();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stopped => return,
                    accepted = listener.accept() => match accepted {
                        Ok((stream, _)) => { tokio::spawn(serve(stream, sender.clone())); }
                        Err(_) => return,
                    },
                }
            }
        });
        Ok(LoopbackBinding::new(port, requests, stop))
    }
}

#[cfg(feature = "testing")]
pub mod testing {
    use std::io;
    use std::sync::Mutex;

    use tokio::sync::{mpsc, oneshot};

    use super::{LoopbackBinding, LoopbackListener, LoopbackRequest};

    /// A listener whose requests come from the test, with no socket.
    #[derive(Default)]
    pub struct MemoryLoopbackListener {
        sender: Mutex<Option<mpsc::UnboundedSender<LoopbackRequest>>>,
        port: u16,
        fails: bool,
    }

    impl MemoryLoopbackListener {
        pub fn new(port: u16) -> Self {
            Self { port, ..Default::default() }
        }

        pub fn failing() -> Self {
            Self { fails: true, ..Default::default() }
        }

        /// Delivers a request line and returns the bytes the receiver answered with.
        pub async fn request(&self, request_line: &str) -> Option<Vec<u8>> {
            let sender = self.sender.lock().unwrap().clone()?;
            let (reply, answer) = oneshot::channel();
            sender.send(LoopbackRequest::new(request_line, reply)).ok()?;
            answer.await.ok()
        }

        pub fn is_bound(&self) -> bool {
            self.sender.lock().unwrap().as_ref().is_some_and(|sender| !sender.is_closed())
        }
    }

    impl LoopbackListener for MemoryLoopbackListener {
        fn bind(&self) -> io::Result<LoopbackBinding> {
            if self.fails {
                return Err(io::Error::new(io::ErrorKind::AddrNotAvailable, "no loopback"));
            }
            let (sender, requests) = mpsc::unbounded_channel();
            *self.sender.lock().unwrap() = Some(sender);
            let (stop, _) = oneshot::channel();
            Ok(LoopbackBinding::new(self.port, requests, stop))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn answers_a_real_tcp_request_with_the_reply_bytes() {
        let mut binding = TcpLoopbackListener.bind().unwrap();
        let port = binding.port;
        let client = tokio::spawn(async move {
            let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            stream.write_all(b"GET /callback?code=1 HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
            let mut out = Vec::new();
            stream.read_to_end(&mut out).await.unwrap();
            out
        });
        let request = binding.requests.recv().await.unwrap();
        assert_eq!(request.request_line, "GET /callback?code=1 HTTP/1.1");
        request.respond(b"HTTP/1.1 200 OK\r\n\r\nhi".to_vec());
        assert_eq!(client.await.unwrap(), b"HTTP/1.1 200 OK\r\n\r\nhi");
    }
}
