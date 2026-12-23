use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use base64::Engine;
use futures::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;

use super::{second, wait_until};

pub type Script = Rc<dyn Fn(&Value) -> Vec<String>>;

#[derive(Debug, Clone, Default)]
pub struct Connection {
    pub headers: HashMap<String, String>,
    pub received: Vec<Value>,
    pub closed: bool,
}

impl Connection {
    pub fn types(&self) -> Vec<String> {
        self.received.iter().filter_map(|message| message["type"].as_str().map(str::to_owned)).collect()
    }

    pub fn appended_audio(&self) -> Vec<u8> {
        self.received
            .iter()
            .filter(|message| message["type"] == "input_audio_buffer.append")
            .flat_map(|message| {
                base64::engine::general_purpose::STANDARD.decode(message["audio"].as_str().unwrap_or_default()).unwrap()
            })
            .collect()
    }
}

enum Command {
    Send(String),
    Close,
}

/// A local WebSocket server that plays a scripted realtime session: it records
/// every connection's upgrade headers and messages, and answers each message
/// with the frames the script returns.
pub struct ScriptedServer {
    pub url: String,
    connections: Rc<RefCell<Vec<Connection>>>,
    commands: UnboundedSender<Command>,
}

pub struct ServerOptions {
    pub script: Script,
    pub reject: Option<(u16, String)>,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self { script: Rc::new(|_| Vec::new()), reject: None }
    }
}

impl ScriptedServer {
    #[allow(clippy::result_large_err)]
    pub async fn start(options: ServerOptions) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/realtime", listener.local_addr().unwrap());
        let connections: Rc<RefCell<Vec<Connection>>> = Rc::default();
        let (commands, mut pending) = unbounded_channel();
        let record = connections.clone();
        tokio::task::spawn_local(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let headers = Rc::new(RefCell::new(HashMap::new()));
                let captured = headers.clone();
                let reject = options.reject.clone();
                let callback = move |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
                    for (name, value) in request.headers() {
                        captured.borrow_mut().insert(name.as_str().to_owned(), value.to_str().unwrap_or("").to_owned());
                    }
                    match reject {
                        Some((status, body)) => {
                            let mut error = ErrorResponse::new(Some(body));
                            *error.status_mut() = StatusCode::from_u16(status).unwrap();
                            Err(error)
                        }
                        None => Ok(response),
                    }
                };
                let accepted = tokio_tungstenite::accept_hdr_async(stream, callback).await;
                let index = {
                    let mut connections = record.borrow_mut();
                    connections.push(Connection { headers: headers.borrow().clone(), ..Connection::default() });
                    connections.len() - 1
                };
                let Ok(mut socket) = accepted else {
                    record.borrow_mut()[index].closed = true;
                    continue;
                };
                loop {
                    tokio::select! {
                        message = socket.next() => match message {
                            Some(Ok(Message::Text(text))) => {
                                let value: Value = serde_json::from_str(text.as_str()).unwrap();
                                record.borrow_mut()[index].received.push(value.clone());
                                for reply in (options.script)(&value) {
                                    if socket.send(Message::text(reply)).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                            Some(Ok(_)) => {}
                        },
                        command = pending.recv() => match command {
                            Some(Command::Send(text)) => {
                                let _ = socket.send(Message::text(text)).await;
                            }
                            Some(Command::Close) | None => break,
                        },
                    }
                }
                record.borrow_mut()[index].closed = true;
            }
        });
        Self { url, connections, commands }
    }

    pub fn connections(&self) -> Vec<Connection> {
        self.connections.borrow().clone()
    }

    pub fn connection(&self, index: usize) -> Connection {
        self.connections.borrow()[index].clone()
    }

    pub fn send(&self, frame: impl Into<String>) {
        let _ = self.commands.send(Command::Send(frame.into()));
    }

    /// Drops the current connection without a close handshake.
    pub fn drop_connection(&self) {
        let _ = self.commands.send(Command::Close);
    }

    pub async fn wait_for(&self, condition: impl Fn(&[Connection]) -> bool) -> bool {
        let connections = self.connections.clone();
        wait_until(second(), move || condition(&connections.borrow())).await
    }

    pub async fn wait_for_message(&self, connection: usize, kind: &str) -> bool {
        let kind = kind.to_owned();
        self.wait_for(move |connections| {
            connections.get(connection).is_some_and(|connection| connection.types().contains(&kind))
        })
        .await
    }

    pub async fn wait_for_closed(&self, connection: usize, timeout: Duration) -> bool {
        let connections = self.connections.clone();
        wait_until(timeout, move || connections.borrow().get(connection).is_some_and(|connection| connection.closed)).await
    }
}
