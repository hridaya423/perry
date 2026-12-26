use std::collections::HashMap;
use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use futures::Stream;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};

use crate::cancel;
use crate::error::BrainError;
use crate::json_value::{JsonLookup, JsonValue};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
}

impl JsonRpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    fn closed() -> Self {
        Self::new(-32098, "connection closed")
    }
}

impl fmt::Display for JsonRpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JSON-RPC {}: {}", self.code, self.message)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct JsonRpcNotification {
    pub method: String,
    pub params: JsonValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JsonRpcIncomingRequest {
    pub id: JsonValue,
    pub method: String,
    pub params: JsonValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum JsonRpcEvent {
    Notification(JsonRpcNotification),
    IncomingRequest(JsonRpcIncomingRequest),
    Closed,
}

type Writer = Box<dyn AsyncWrite + Send + Unpin>;
type Reader = Box<dyn AsyncRead + Send + Unpin>;

#[derive(Default)]
struct State {
    next_id: i64,
    pending: HashMap<String, oneshot::Sender<Result<JsonValue, BrainError>>>,
    subscribers: Vec<mpsc::UnboundedSender<JsonRpcEvent>>,
    closed: bool,
    reading: bool,
}

struct Inner {
    state: Mutex<State>,
    starts: Arc<Semaphore>,
    interrupts: Arc<Semaphore>,
    closed: watch::Sender<bool>,
    writer: Arc<tokio::sync::Mutex<Writer>>,
    reader: Mutex<Option<Reader>>,
    reader_task: Mutex<Option<cancel::TaskHandle<()>>>,
    stamps_version: bool,
}

/// `JSONRPCConnection`: newline-delimited JSON-RPC over a pair of byte streams.
#[derive(Clone)]
pub struct JsonRpcConnection {
    inner: Arc<Inner>,
}

impl fmt::Debug for JsonRpcConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JsonRpcConnection").field("closed", &self.is_closed()).finish()
    }
}

impl PartialEq for JsonRpcConnection {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

/// Events as they arrive; ends when the connection closes.
pub struct EventReceiver(mpsc::UnboundedReceiver<JsonRpcEvent>);

impl Stream for EventReceiver {
    type Item = JsonRpcEvent;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<JsonRpcEvent>> {
        self.0.poll_recv(cx)
    }
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl JsonRpcConnection {
    pub fn new(
        read: impl AsyncRead + Send + Unpin + 'static,
        write: impl AsyncWrite + Send + Unpin + 'static,
        stamps_version: bool,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State::default()),
                starts: Arc::new(Semaphore::new(32)),
                interrupts: Arc::new(Semaphore::new(32)),
                closed: watch::Sender::new(false),
                writer: Arc::new(tokio::sync::Mutex::new(Box::new(write))),
                reader: Mutex::new(Some(Box::new(read))),
                reader_task: Mutex::new(None),
                stamps_version,
            }),
        }
    }

    pub(super) fn start_slot(&self) -> Option<OwnedSemaphorePermit> {
        self.inner.starts.clone().try_acquire_owned().ok()
    }

    pub(super) fn interrupt_slot(&self) -> Option<OwnedSemaphorePermit> {
        self.inner.interrupts.clone().try_acquire_owned().ok()
    }

    pub fn is_closed(&self) -> bool {
        lock(&self.inner.state).closed
    }

    /// A new subscriber; finished at once when the connection is already closed.
    pub fn events(&self) -> EventReceiver {
        let (sender, receiver) = mpsc::unbounded_channel();
        let mut state = lock(&self.inner.state);
        if !state.closed {
            state.subscribers.push(sender);
        }
        EventReceiver(receiver)
    }

    pub fn start(&self) {
        {
            let mut state = lock(&self.inner.state);
            if state.reading {
                return;
            }
            state.reading = true;
        }
        let Some(mut reader) = self.inner.reader.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() else {
            return;
        };
        let weak = Arc::downgrade(&self.inner);
        let task = cancel::spawn(async move {
            let mut buffered = Vec::new();
            let mut chunk = vec![0u8; 8192];
            loop {
                let count = match reader.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(count) => count,
                };
                buffered.extend_from_slice(&chunk[..count]);
                while let Some(newline) = buffered.iter().position(|&byte| byte == b'\n') {
                    let line: Vec<u8> = buffered.drain(..=newline).collect();
                    let Some(inner) = weak.upgrade() else { return };
                    JsonRpcConnection { inner }.dispatch(&line[..line.len() - 1]);
                }
            }
            if let Some(inner) = weak.upgrade() {
                JsonRpcConnection { inner }.finish_closed();
            }
        });
        *self.inner.reader_task.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(task);
    }

    fn broadcast(&self, event: JsonRpcEvent) {
        let mut state = lock(&self.inner.state);
        state.subscribers.retain(|subscriber| subscriber.send(event.clone()).is_ok());
    }

    fn dispatch(&self, line: &[u8]) {
        let start = line.iter().position(|&byte| byte != b'\r' && byte != b' ').unwrap_or(line.len());
        let trimmed = &line[start..];
        if trimmed.is_empty() {
            return;
        }
        let Ok(JsonValue::Object(object)) = JsonValue::parse(trimmed) else { return };
        let method = object.get("method").str().map(str::to_owned);
        let id = object.get("id").cloned();
        let params = object.get("params").cloned().unwrap_or(JsonValue::Null);
        match (method, id) {
            (Some(method), Some(id)) => {
                self.broadcast(JsonRpcEvent::IncomingRequest(JsonRpcIncomingRequest { id, method, params }))
            }
            (Some(method), None) => self.broadcast(JsonRpcEvent::Notification(JsonRpcNotification { method, params })),
            (None, Some(id)) => self.resolve_pending(&id, object.get("result").cloned(), object.get("error").cloned()),
            (None, None) => {}
        }
    }

    fn resolve_pending(&self, id: &JsonValue, result: Option<JsonValue>, error: Option<JsonValue>) {
        let Some(sender) = lock(&self.inner.state).pending.remove(&Self::id_key(id)) else { return };
        let outcome = match error {
            Some(error) => Err(BrainError::JsonRpc(JsonRpcError::new(
                error.at("code").num().unwrap_or(-32000.0) as i64,
                error.at("message").str().unwrap_or("request failed"),
            ))),
            None => Ok(result.unwrap_or(JsonValue::Null)),
        };
        let _ = sender.send(outcome);
    }

    fn id_key(id: &JsonValue) -> String {
        match id {
            JsonValue::String(text) => format!("s:{text}"),
            JsonValue::Number(number) if number.round() == *number && number.abs() < 9.0e15 => {
                format!("n:{}", *number as i64)
            }
            JsonValue::Number(number) => format!("n:{}", perry_core::json::swift_double(*number)),
            other => format!("x:{other:?}"),
        }
    }

    pub async fn request(&self, method: &str, params: JsonValue) -> Result<JsonValue, BrainError> {
        let reply = self.send_request(method, params).await?;
        tokio::select! {
            outcome = reply => outcome,
            _ = cancel::cancelled() => Err(BrainError::Cancelled),
        }
    }

    pub(super) async fn send_request(
        &self,
        method: &str,
        params: JsonValue,
    ) -> Result<impl Future<Output = Result<JsonValue, BrainError>> + Send + use<>, BrainError> {
        let (id, receiver) = {
            let mut state = lock(&self.inner.state);
            if state.closed {
                return Err(BrainError::JsonRpc(JsonRpcError::closed()));
            }
            if state.pending.len() >= 128 {
                return Err(BrainError::other("Too many pending JSON-RPC requests"));
            }
            state.next_id += 1;
            let id = state.next_id;
            if cancel::is_cancelled() {
                return Err(BrainError::Cancelled);
            }
            let (sender, receiver) = oneshot::channel();
            state.pending.insert(format!("n:{id}"), sender);
            (id, receiver)
        };
        struct Pending(Arc<Inner>, String);
        impl Drop for Pending {
            fn drop(&mut self) {
                lock(&self.0.state).pending.remove(&self.1);
            }
        }
        let pending = Pending(self.inner.clone(), format!("n:{id}"));
        let message = JsonValue::object([
            ("id", JsonValue::Number(id as f64)),
            ("method", JsonValue::string(method)),
            ("params", params),
        ]);
        // Write failure closes the connection and resolves every outstanding reply.
        drop(self.begin_write(message).await?);
        Ok(async move {
            let _guard = pending;
            receiver.await.unwrap_or_else(|_| Err(BrainError::JsonRpc(JsonRpcError::closed())))
        })
    }

    pub async fn notify(&self, method: &str, params: JsonValue) -> Result<(), BrainError> {
        self.write(JsonValue::object([("method", JsonValue::string(method)), ("params", params)])).await
    }

    pub async fn respond(&self, id: JsonValue, result: JsonValue) -> Result<(), BrainError> {
        self.write(JsonValue::object([("id", id), ("result", result)])).await
    }

    pub async fn respond_error(&self, id: JsonValue, code: i64, message: &str) -> Result<(), BrainError> {
        self.write(JsonValue::object([
            ("id", id),
            (
                "error",
                JsonValue::object([("code", JsonValue::Number(code as f64)), ("message", JsonValue::string(message))]),
            ),
        ]))
        .await
    }

    async fn write(&self, message: JsonValue) -> Result<(), BrainError> {
        self.begin_write(message).await?.await.map_err(std::io::Error::other)??;
        Ok(())
    }

    async fn begin_write(
        &self,
        message: JsonValue,
    ) -> Result<tokio::task::JoinHandle<std::io::Result<()>>, BrainError> {
        let message = match message {
            JsonValue::Object(mut fields) if self.inner.stamps_version => {
                fields.insert("jsonrpc".into(), JsonValue::string("2.0"));
                JsonValue::Object(fields)
            }
            other => other,
        };
        let mut data = message.data();
        data.push(b'\n');
        let mut writer = self.inner.writer.clone().lock_owned().await;
        cancel::check()?;
        if self.is_closed() {
            return Err(BrainError::JsonRpc(JsonRpcError::closed()));
        }
        // Once admitted, the entire frame owns the writer even if its caller stops.
        let connection = self.clone();
        let mut closed = self.inner.closed.subscribe();
        Ok(tokio::spawn(async move {
            let result = tokio::select! {
                _ = closed.wait_for(|closed| *closed) => return Err(std::io::ErrorKind::BrokenPipe.into()),
                result = async {
                    writer.write_all(&data).await?;
                    writer.flush().await
                } => result,
            };
            if result.is_err() {
                connection.close();
            }
            result
        }))
    }

    fn finish_closed(&self) {
        let (pending, subscribers) = {
            let mut state = lock(&self.inner.state);
            if state.closed {
                return;
            }
            state.closed = true;
            (std::mem::take(&mut state.pending), std::mem::take(&mut state.subscribers))
        };
        self.inner.closed.send_replace(true);
        for (_, sender) in pending {
            let _ = sender.send(Err(BrainError::JsonRpc(JsonRpcError::closed())));
        }
        for subscriber in subscribers {
            let _ = subscriber.send(JsonRpcEvent::Closed);
        }
    }

    pub fn close(&self) {
        if let Some(task) = self.inner.reader_task.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() {
            task.cancel();
        }
        self.finish_closed();
    }
}
